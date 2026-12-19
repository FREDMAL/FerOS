//! **Vídeo sem placa de vídeo** para o player: H.264 em MP4, VP8/VP9 em WebM e AV1 em WebM ou MP4.
//!
//! * **H.264** (MP4): monta cada amostra (NALs com prefixo de tamanho) em Annex-B, com SPS/PPS na frente dos
//!   quadros-chave, e decodifica com a crate `rusty_h264-decoder` (Baseline/Main/High, CAVLC e CABAC, BSD-2-Clause).
//!   Os B-frames saem fora de ordem: uma fila de reordenação pelo tempo de exibição do contêiner os põe em ordem.
//! * **VP8** (WebM): `vendor/vp8-decoder` (RFC 6386, bit a bit igual aos vetores do projeto WebM), sem `std`.
//! * **VP9** (WebM): `vendor/rusty-vp9` (bit a bit igual aos 315 vetores de conformidade da libvpx), sem `std`;
//!   superquadros (alt-ref escondido + quadro mostrado) são separados pelo próprio decodificador.
//! * **AV1** (WebM `V_AV1` ou MP4 `av01`): `vendor/filmcraft-av1` (especificação AV1 1.0.0, bit a bit igual à
//!   libdav1d), adaptado para rodar sem `std` e num só fio.
//! * **HEVC** (C27.6: MP4 `hvc1`/`hev1` ou Matroska): `third_party/filmcraft-hevc` (Main e Main 10), idem. É a reserva: no
//!   Surface Go quem decodifica HEVC é a GPU; o software não acompanha 1080p.
//!
//! Em todos: quadros em **ordem de exibição** com o tempo em segundos, seek pelo quadro-chave anterior (decodificador
//! novo, descarta até o alvo) e conversão YUV 4:2:0 (BT.601, faixa limitada) para RGB já no tamanho da tela.
use crate::amostras::Amostras;
use crate::mkv;
use crate::mp4;
use crate::Source;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
pub use rusty_h264_common::YuvFrame;
/// C3.122: teto FIXO de quadros reaproveitados guardados pelo `VideoStream` (VP8/VP9/AV1; o H.264 tem o pool do próprio
/// decodificador). Somados aos dois que a GUI segura (o próximo e o último mostrado), o player nunca acumula quadros:
/// a memória do vídeo é a dos quadros de referência do codec + no máximo `FRAME_POOL_MAX + 2` quadros.
pub const FRAME_POOL_MAX: usize = 3;

/// C3.124: quadros JÁ DECODIFICADOS esperando a vez de aparecer (teto fixo). A decodificação adianta quadros quando há
/// folga; a exibição só escolhe, entre os prontos, o do instante atual. Assim a interface compõe o que está pronto e um
/// quadro pesado (ou uma pausa da decodificação enquanto o dedo arrasta, ver `fer_core::pacer`) não para o vídeo
/// na hora: há até `READY_MAX` quadros (~100 ms a 30 q/s) de folga.
pub const READY_MAX: usize = 3;

pub struct ReadyQueue<F> { q: alloc::collections::VecDeque<(f64, F)> }

impl<F> Default for ReadyQueue<F> { fn default() -> Self { ReadyQueue { q: alloc::collections::VecDeque::new() } } }

impl<F> ReadyQueue<F> {
    pub fn new() -> Self { Self::default() }
    pub fn len(&self) -> usize { self.q.len() }
    pub fn is_empty(&self) -> bool { self.q.is_empty() }
    /// Cabe mais um quadro adiantado?
    pub fn wants_more(&self) -> bool { self.q.len() < READY_MAX }
    /// Guarda um quadro decodificado, em ordem de tempo (`pts` em s).
    pub fn push(&mut self, pts: f64, f: F) {
        let i = self.q.iter().position(|(p, _)| *p > pts).unwrap_or(self.q.len());
        self.q.insert(i, (pts, f));
    }
    /// O quadro a mostrar no instante `t`: o mais novo com `pts <= t`. Os mais velhos que ele (atrasados) vão para `drop`
    /// (o decodificador os reaproveita). `None` se nenhum quadro pronto já chegou na hora.
    pub fn take_due(&mut self, t: f64, mut drop: impl FnMut(F)) -> Option<(f64, F)> {
        let mut show: Option<(f64, F)> = None;
        while self.q.front().is_some_and(|(p, _)| *p <= t + 0.001) {
            let next = self.q.pop_front().unwrap();
            if let Some((_, old)) = show.replace(next) { drop(old); }
        }
        show
    }
    /// Esvazia (pular para outro instante, saltar para um quadro-chave).
    pub fn clear(&mut self, mut drop: impl FnMut(F)) { while let Some((_, f)) = self.q.pop_front() { drop(f); } }
}
use rusty_h264_decoder::Decoder as H264;

/// Quadros guardados para reordenar (B-frames do H.264): suficiente para os perfis Main/High comuns. VP8/VP9/AV1 já
/// saem em ordem de exibição.
const REORDER: usize = 4;
/// C3.107: sem teto de resolução (antes 1080p, e 720p no AV1). O único limite é de sanidade — dimensões de um arquivo
/// estragado — bem acima de 8K (7680×4320). Se a RAM aguenta, quem decide é [`mem_estimate`] na GUI.
pub const MAX_SIDE: u32 = 16384;
pub const MAX_PIXELS: u64 = MAX_SIDE as u64 * MAX_SIDE as u64;

/// Memória (bytes) que o decodificador deve pedir para este vídeo: quadros de referência + os de trabalho + a saída.
/// AV1 guarda as amostras em 16 bits (o dobro). A GUI compara com o heap livre antes de abrir.
pub fn mem_estimate(m: &VideoMeta) -> u64 {
    let px = m.width as u64 * m.height as u64;
    let (bytes_per_px_x2, frames) = match m.codec { "AV1" => (6, 12), "VP9" => (3, 12), "VP8" => (3, 6), "HEVC" => (6, 9), _ => (3, 12) };
    px * bytes_per_px_x2 / 2 * frames + 8 * 1024 * 1024
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoMeta { pub width: u32, pub height: u32, pub secs: f32, pub fps: f32, pub has_audio: bool, /// "H.264", "VP8", "VP9", "AV1" ou "HEVC".
    pub codec: &'static str, /// "MP4" ou "WebM".
    pub container: &'static str }

enum Codec {
    H264 { dec: H264, sps: Vec<Vec<u8>>, pps: Vec<Vec<u8>>, nal_len: usize, au: Vec<u8> },
    Vp8(Box<vp8_decoder::Decoder>),
    Vp9(Box<rusty_vp9::Vp9Decoder>),
    Av1(Box<filmcraft_av1::Decoder>),
    Hevc(Box<filmcraft_hevc::Decoder>),
    /// C27.6: H.264 que o decodificador rápido não faz (10 bits, 4:2:2, 4:4:4, entrelaçado).
    H264Alto(Box<oxideav_h264::Decodificador>),
}

/// O que reabrir o decodificador precisa (seek).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { H264, Vp8, Vp9, Av1, Hevc, H264Alto }

#[derive(Clone, Copy)]
enum Salto { /// Para o quadro na tela em `want`; `bool` = entrega já o quadro-chave.
    Para(i64, bool),
    /// Direto ao quadro-chave deste tempo.
    Chave(i64) }

pub struct VideoStream {
    codec: Codec,
    kind: Kind,
    /// AV1: OBUs de configuração (cabeçalho de sequência) do `av1C`/`CodecPrivate`, dados a cada decodificador novo.
    av1_config: Vec<u8>,
    /// C27.6: a lista de amostras (num filme grande em MKV ela cresce conforme o vídeo anda) e o salto que espera a
    /// próxima leitura para saber onde cair.
    am: Amostras,
    salto: Option<Salto>,
    /// HEVC: os últimos quadros já saíram do decodificador (fim do arquivo).
    esvaziado: bool,
    /// Unidades de `pts` por segundo e o `pts` do começo (lista de edição do MP4).
    timescale: u64,
    start: i64,
    next: usize,
    /// (tempo de exibição, quadro) esperando a vez.
    queue: Vec<(i64, YuvFrame)>,
    /// Descarta quadros antes disto (seek fino), na escala da faixa.
    skip_before: i64,
    raw: Vec<u8>,
    /// Planos de quadros já mostrados, para reaproveitar (VP8/VP9/AV1 entregam planos emprestados que copiamos).
    pool: Vec<YuvFrame>,
    /// Modo rápido ligado (sobrevive ao seek, que recria o decodificador).
    fast: bool,
    /// C3.108: quadros que ninguém usa de referência e cujo tempo já passou disto (na escala da faixa) nem são
    /// decodificados: o relógio já os deixou para trás e nenhum outro quadro depende deles.
    late_before: i64,
    /// Quadros pulados sem decodificar (atraso ou seek) e saltos até o próximo quadro-chave, desde a abertura.
    pub skipped: u32,
    pub jumps: u32,
    pub errors: u32,
    pub meta: VideoMeta,
    /// C27.7: uma amostra se perdeu (ilegível ou com erro): as seguintes não são decodificadas até o próximo quadro-chave,
    /// onde o decodificador recomeça limpo; quadros com tempo antes de `perda_ate` (os B de um GOP aberto, que ainda
    /// olhavam para a imagem perdida) não aparecem. Antes, tudo isso era decodificado sobre uma imagem que não existia:
    /// o borrão verde até o próximo quadro-chave.
    espera_chave: bool,
    perda_ate: i64,
    pub perdas: u32,
    pub escondidos: u32,
    pub recomecos: u32,
}

fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}

fn new_codec(kind: Kind, h: Option<(&[Vec<u8>], &[Vec<u8>], usize)>) -> Codec {
    match kind {
        Kind::H264 => { let (sps, pps, nl) = h.unwrap_or((&[], &[], 4)); Codec::H264 { dec: H264::new(), sps: sps.to_vec(), pps: pps.to_vec(), nal_len: nl, au: Vec::new() } }
        Kind::Vp8 => { let mut d = vp8_decoder::Decoder::new(); d.set_max_pixels(MAX_PIXELS); Codec::Vp8(Box::new(d)) }
        Kind::Vp9 => Codec::Vp9(Box::new(rusty_vp9::Vp9Decoder::new())),
        Kind::Av1 => {
            // um fio só (o Fer não tem fios no app); sem granulação de filme: é ruído sintético caro e só estética
            let mut d = filmcraft_av1::Decoder::with_threads(1);
            d.apply_film_grain = false;
            Codec::Av1(Box::new(d))
        }
        // sem um `avcC` de verdade não há o que abrir: o decodificador fica sem parâmetros e só devolve erro
        Kind::H264Alto => Codec::H264Alto(Box::new(h.and_then(|(s, p, n)| oxideav_h264::Decodificador::novo(&mp4::monta_avcc(s, p, n)).ok()).unwrap_or_default())),
        Kind::Hevc => Codec::Hevc(Box::new(filmcraft_hevc::Decoder::new())),
    }
}

/// AV1: o decodificador precisa do cabeçalho de sequência antes do 1º quadro (o MP4/WebM o guarda no `av1C`).
fn av1_prime(c: &mut Codec, config: &[u8]) {
    if let Codec::Av1(d) = c { if !config.is_empty() { let _ = d.decode(config); } }
    if let Codec::H264Alto(d) = c { if let Ok(n) = oxideav_h264::Decodificador::novo(config) { **d = n; } }
    if let Codec::Hevc(d) = c { let _ = d.configure_hvcc(config); } // o `hvcC`: VPS/SPS/PPS e o tamanho do prefixo
}

/// Abre o vídeo de um MP4 (H.264, AV1) ou WebM/Matroska (VP8, VP9, AV1). `None` se não houver faixa de vídeo que eu
/// decodifique (o motivo, para a tela, sai de [`open_why`]).
pub fn open(s: &mut dyn Source) -> Option<(VideoMeta, VideoStream)> { open_why(s).ok() }

/// Como [`open`], mas diz por que não abriu.
pub fn open_why(s: &mut dyn Source) -> Result<(VideoMeta, VideoStream), String> {
    const NOT: &str = "formato de vídeo que eu não decodifico (os que tocam: MP4 ou MKV com H.264, HEVC ou AV1, WebM com VP8, VP9 ou AV1)";
    if let Some(m) = mkv::probe(s) { return open_mkv(s, m).ok_or_else(|| NOT.into()).and_then(size_ok); }
    let track = mp4::open_video(s).ok_or_else(|| String::from(NOT))?;
    let hevc = !track.hevc.is_empty();
    if !hevc && !track.is_av1 && (track.sps.is_empty() || track.pps.is_empty() || !(1..=4).contains(&track.nal_len)) { return Err(NOT.into()); }
    if hevc { hevc_ok(&track.hevc)?; }
    let secs = track.duration as f32 / track.timescale.max(1) as f32;
    let (kind, name) = if hevc { (Kind::Hevc, "HEVC") } else if track.is_av1 { (Kind::Av1, "AV1") } else if h264_alto(&track.sps) { (Kind::H264Alto, "H.264") } else { (Kind::H264, "H.264") };
    let meta = VideoMeta { width: track.width, height: track.height, secs, fps: fps(track.samples.len(), secs), has_audio: track.has_audio, codec: name, container: "MP4" };
    let alto = (kind == Kind::H264Alto).then(|| mp4::monta_avcc(&track.sps, &track.pps, track.nal_len));
    let codec = new_codec(kind, Some((&track.sps, &track.pps, track.nal_len)));
    let mut st = VideoStream::new(codec, kind, Amostras::fixas(track.samples), track.timescale.max(1) as u64, track.start, meta);
    st.av1_config = if hevc { track.hevc } else if let Some(a) = alto { a } else { track.av1 };
    size_ok((meta, st)).map(|(m, mut st)| { av1_prime(&mut st.codec, &st.av1_config); (m, st) })
}

/// C27.6: este H.264 precisa do decodificador completo? Perfis de mais de 8 bits ou cor acima de 4:2:0, ou imagem
/// entrelaçada (campos). O rápido (Baseline, Main e High de 8 bits, quadros inteiros) continua com todo o resto.
pub fn h264_alto(sps: &[Vec<u8>]) -> bool {
    let Some(s) = sps.first() else { return false };
    let limpo: Vec<u8> = { // tira os bytes de escape 00 00 03
        let mut v = Vec::with_capacity(s.len());
        for (i, &b) in s.iter().enumerate() { if b == 3 && i >= 2 && s[i - 1] == 0 && s[i - 2] == 0 { continue; } v.push(b); }
        v
    };
    let mut at = 0usize;
    let mut bit = |n: u32| -> Option<u32> { let mut v = 0; for _ in 0..n { v = (v << 1) | (*limpo.get(4 + at / 8)? as u32 >> (7 - at % 8)) & 1; at += 1; } Some(v) };
    fn ue(bit: &mut dyn FnMut(u32) -> Option<u32>) -> Option<u32> { let mut z = 0; while bit(1)? == 0 { z += 1; if z > 31 { return None; } } Some(((1u64 << z) - 1) as u32 + if z > 0 { bit(z)? } else { 0 }) }
    let perfil = limpo.get(1).copied().unwrap_or(0);
    (|| -> Option<bool> {
        ue(&mut bit)?;
        if matches!(perfil, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
            let croma = ue(&mut bit)?;
            if croma == 3 { bit(1)?; }
            let (y, c) = (ue(&mut bit)?, ue(&mut bit)?);
            if croma != 1 || y > 0 || c > 0 { return Some(true); }
            bit(1)?;
            if bit(1)? == 1 {
                for i in 0..8 {
                    if bit(1)? == 0 { continue; }
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 { let k = ue(&mut bit)? as i32; let d = if k & 1 == 1 { (k + 1) / 2 } else { -(k / 2) }; next = (last + d + 256) % 256; }
                        if next != 0 { last = next; }
                    }
                }
            }
        }
        ue(&mut bit)?; // frame_num
        match ue(&mut bit)? {
            0 => { ue(&mut bit)?; }
            1 => { bit(1)?; ue(&mut bit)?; ue(&mut bit)?; for _ in 0..ue(&mut bit)? { ue(&mut bit)?; } }
            _ => {}
        }
        ue(&mut bit)?; bit(1)?; // referências, lacunas
        ue(&mut bit)?; ue(&mut bit)?; // tamanho
        Some(bit(1)? == 0) // frame_mbs_only_flag
    })().unwrap_or(false)
}

/// C27.6: o HEVC por software é o dos perfis Main e Main 10 (4:2:0, até 12 bits): diz logo o que não dá.
fn hevc_ok(hvcc: &[u8]) -> Result<(), String> {
    let (perfil, croma) = (hvcc.get(1).map_or(0, |b| b & 31), hvcc.get(16).map_or(1, |b| b & 3));
    if croma != 1 || perfil > 3 { return Err(alloc::format!("HEVC de um perfil que o Fer não decodifica ({}; os que tocam: Main e Main 10)", match croma { 2 => "cor 4:2:2", 3 => "cor 4:4:4", 0 => "sem cor", _ => "extensões" })); }
    Ok(())
}

/// Recusa só dimensões impossíveis (arquivo estragado): qualquer resolução real passa.
fn size_ok(v: (VideoMeta, VideoStream)) -> Result<(VideoMeta, VideoStream), String> {
    match too_big(&v.0) { Some(why) => Err(why), None => Ok(v) }
}
fn too_big(m: &VideoMeta) -> Option<String> {
    (m.width == 0 || m.height == 0 || m.width > MAX_SIDE || m.height > MAX_SIDE)
        .then(|| alloc::format!("vídeo {} com tamanho inválido ({}×{}): o arquivo parece estragado", m.codec, m.width, m.height))
}

fn fps(n: usize, secs: f32) -> f32 { if secs > 0.0 { n as f32 / secs } else { 0.0 } }

fn open_mkv(s: &mut dyn Source, m: mkv::Mkv) -> Option<(VideoMeta, VideoStream)> {
    let t = m.video()?.clone();
    let (mut sps, mut pps, mut nal_len) = (Vec::new(), Vec::new(), 4);
    let (kind, name) = match t.codec.as_str() {
        "V_VP8" => (Kind::Vp8, "VP8"),
        "V_VP9" => (Kind::Vp9, "VP9"),
        "V_AV1" => (Kind::Av1, "AV1"),
        // C27.6: filmes em MKV: o CodecPrivate é o mesmo `avcC`/`hvcC` do MP4
        "V_MPEG4/ISO/AVC" => { (sps, pps, nal_len) = mp4::avcc(&t.private)?; (if h264_alto(&sps) { Kind::H264Alto } else { Kind::H264 }, "H.264") }
        "V_MPEGH/ISO/HEVC" if t.private.len() >= 23 && hevc_ok(&t.private).is_ok() => (Kind::Hevc, "HEVC"),
        _ => return None,
    };
    let am = Amostras::do_mkv(s, &t)?;
    let per = if t.default_duration > 0 { t.default_duration as i64 } else if am.v.len() > 1 {
        // o intervalo entre os tempos vizinhos (os quadros B vêm fora de ordem: em ordem de tempo)
        let (a, z) = (am.v.iter().map(|x| x.pts).min().unwrap_or(0), am.v.iter().map(|x| x.pts).max().unwrap_or(0));
        (z - a) / (am.v.len() as i64 - 1)
    } else { 40_000_000 };
    let (start, fim) = am.limites(per);
    let secs = ((fim - start) as f64 / 1e9) as f32;
    let n = if am.inteira() { am.v.len() } else { ((fim - start) / per.max(1)) as usize };
    let has_audio = m.audio().is_some_and(|a| crate::mka::toca(&a.codec));
    let container = if matches!(kind, Kind::H264 | Kind::H264Alto | Kind::Hevc) { "MKV" } else { "WebM" };
    let meta = VideoMeta { width: t.width, height: t.height, secs, fps: fps(n, secs), has_audio, codec: name, container };
    let mut st = VideoStream::new(new_codec(kind, Some((&sps, &pps, nal_len))), kind, am, 1_000_000_000, start, meta);
    // V_AV1: CodecPrivate = av1C (4 bytes + configOBUs)
    if kind == Kind::Av1 && t.private.len() > 4 && t.private[0] & 0x80 != 0 { st.av1_config = t.private[4..].to_vec(); }
    if matches!(kind, Kind::Hevc | Kind::H264Alto) { st.av1_config = t.private.clone(); }
    av1_prime(&mut st.codec, &st.av1_config);
    Some((meta, st))
}

/// Copia um quadro com planos de passo (`stride`) qualquer para um `YuvFrame` 4:2:0 compacto (reaproveitando `f`).
/// `hi` = amostras de 16 bits (10/12 bits, `depth`), `ssx`/`ssy` = subamostragem da crominância (4:2:2 e 4:4:4 viram
/// 4:2:0 pegando uma amostra a cada duas).
#[allow(clippy::too_many_arguments)]
fn pack(f: &mut YuvFrame, w: usize, h: usize, planes: [&[u8]; 3], strides: [usize; 3], ssx: u32, ssy: u32, hi: Option<u32>) {
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    f.width = w;
    f.height = h;
    let px = |p: &[u8], st: usize, x: usize, y: usize| -> u8 {
        match hi {
            None => *p.get(y * st + x).unwrap_or(&128),
            Some(d) => { let o = y * st + 2 * x; let v = u16::from_le_bytes([*p.get(o).unwrap_or(&0), *p.get(o + 1).unwrap_or(&0)]); (v >> (d - 8)).min(255) as u8 }
        }
    };
    f.y.clear();
    if hi.is_none() {
        for y in 0..h { f.y.extend_from_slice(planes[0].get(y * strides[0]..y * strides[0] + w).unwrap_or(&[])); }
        f.y.resize(w * h, 16);
    } else {
        for y in 0..h { for x in 0..w { f.y.push(px(planes[0], strides[0], x, y)); } }
    }
    for (k, out) in [&mut f.u, &mut f.v].into_iter().enumerate() {
        out.clear();
        let (p, st) = (planes[k + 1], strides[k + 1]);
        if hi.is_none() && ssx == 1 && ssy == 1 {
            for y in 0..ch { out.extend_from_slice(p.get(y * st..y * st + cw).unwrap_or(&[])); }
            out.resize(cw * ch, 128);
        } else {
            for y in 0..ch {
                let sy = if ssy == 1 { y } else { 2 * y };
                for x in 0..cw { out.push(px(p, st, if ssx == 1 { x } else { 2 * x }, sy)); }
            }
        }
    }
}

/// Quadro AV1 (amostras `u16` de 8, 10 ou 12 bits, crominância 4:2:0/4:2:2/4:4:4 ou monocromático) → `YuvFrame` 4:2:0.
fn pack_av1(f: &mut YuvFrame, p: &filmcraft_av1::Picture) {
    let (w, h) = (p.width as usize, p.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let sh = p.bit_depth.saturating_sub(8) as u32;
    f.width = w;
    f.height = h;
    f.y.clear();
    f.y.extend(p.planes[0].iter().take(w * h).map(|&v| (v >> sh).min(255) as u8));
    f.y.resize(w * h, 16);
    let (pw, ssx, ssy) = (p.plane_width(1) as usize, p.subsampling_x, p.subsampling_y);
    for (k, out) in [&mut f.u, &mut f.v].into_iter().enumerate() {
        out.clear();
        let src = &p.planes[k + 1];
        if p.mono_chrome || src.is_empty() { out.resize(cw * ch, 128); continue; }
        for y in 0..ch {
            let sy = if ssy == 1 { y } else { 2 * y };
            for x in 0..cw {
                let sx = if ssx == 1 { x } else { 2 * x };
                out.push((src.get(sy * pw + sx).copied().unwrap_or(128 << sh) >> sh).min(255) as u8);
            }
        }
    }
}

/// C27.6: quadro do decodificador H.264 completo (8 a 12 bits, 4:2:0, 4:2:2 ou 4:4:4, ou só cinza) → `YuvFrame`.
fn pack_alto(f: &mut YuvFrame, q: &oxideav_h264::Quadro) {
    let pl = |i: usize| q.planos.get(i).map_or(&[][..], |p| &p.data[..]);
    let st = |i: usize| q.planos.get(i).map_or(0, |p| p.stride);
    pack(f, q.largura as usize, q.altura as usize, [pl(0), pl(1), pl(2)], [st(0), st(1), st(2)], q.sub.0, q.sub.1, (q.bits > 8).then_some(q.bits));
    if q.planos.len() < 3 { f.u.fill(128); f.v.fill(128); }
}

/// C27.6: quadro HEVC (8 a 12 bits, 4:2:0) → `YuvFrame` de 8 bits.
fn pack_hevc(f: &mut YuvFrame, p: &filmcraft_hevc::Picture) {
    let (w, h) = (p.width as usize, p.height as usize);
    (f.width, f.height) = (w, h);
    let sh = p.bit_depth.saturating_sub(8);
    for (src, out, n, cinza) in [(&p.y, &mut f.y, w * h, 16), (&p.u, &mut f.u, w.div_ceil(2) * h.div_ceil(2), 128), (&p.v, &mut f.v, w.div_ceil(2) * h.div_ceil(2), 128)] {
        out.clear();
        match src {
            filmcraft_hevc::Plane::U8(v) => out.extend_from_slice(&v[..n.min(v.len())]),
            filmcraft_hevc::Plane::U16(v) => out.extend(v.iter().take(n).map(|&x| (x >> sh).min(255) as u8)),
        }
        out.resize(n, cinza);
    }
}

impl VideoStream {
    fn new(codec: Codec, kind: Kind, am: Amostras, timescale: u64, start: i64, meta: VideoMeta) -> VideoStream {
        VideoStream { codec, kind, fast: false, late_before: i64::MIN, skipped: 0, jumps: 0, av1_config: Vec::new(), am, salto: None, esvaziado: false, timescale, start, next: 0, queue: Vec::new(), skip_before: i64::MIN, raw: Vec::new(), pool: Vec::new(), errors: 0, meta, espera_chave: false, perda_ate: i64::MIN, perdas: 0, escondidos: 0, recomecos: 0 }
    }
    fn secs_of(&self, pts: i64) -> f64 { (pts - self.start) as f64 / self.timescale.max(1) as f64 }
    fn blank(&mut self) -> YuvFrame { self.pool.pop().unwrap_or(YuvFrame { width: 0, height: 0, y: Vec::new(), u: Vec::new(), v: Vec::new() }) }

    /// Decodifica a amostra `i`; os quadros que saem vão para a fila com o tempo de exibição.
    fn decode(&mut self, s: &mut dyn Source, i: usize) {
        let smp = self.am.v[i];
        // C27.7: depois de uma perda, só um quadro-chave recomeça (e com um decodificador limpo, sem as referências velhas)
        if self.espera_chave {
            if !smp.key { self.escondidos += 1; return; }
            self.novo_decodificador();
            self.espera_chave = false;
            self.perda_ate = smp.pts;
            self.recomecos += 1;
        }
        // C27.5: uma leitura que falha é pedida de novo (um pendrive que demorou): perder a amostra estraga todas as que se
        // apoiam nela, até o próximo quadro-chave
        if !(0..3).any(|_| self.am.le(s, i, &mut self.raw)) { self.errors += 1; self.perdeu(); return; }
        let antes = self.queue.len();
        let mut out = self.blank();
        let ok = match &mut self.codec {
            Codec::H264 { dec, sps, pps, nal_len, au } => {
                au.clear();
                if smp.key { for p in sps.iter().chain(pps.iter()) { au.extend_from_slice(&[0, 0, 0, 1]); au.extend_from_slice(p); } }
                let nl = *nal_len;
                let mut o = 0usize;
                while o + nl <= self.raw.len() {
                    let mut l = 0usize;
                    for k in 0..nl { l = (l << 8) | self.raw[o + k] as usize; }
                    o += nl;
                    if l == 0 || o + l > self.raw.len() { break; }
                    au.extend_from_slice(&[0, 0, 0, 1]);
                    au.extend_from_slice(&self.raw[o..o + l]);
                    o += l;
                }
                self.pool.push(out);
                match dec.decode(au) {
                    Ok(Some(f)) => { self.queue.push((smp.pts, f)); true }
                    Ok(None) => true,
                    Err(_) => false,
                }
            }
            Codec::Vp8(d) => match d.decode(&self.raw) {
                Ok(Some(p)) => {
                    pack(&mut out, p.width as usize, p.height as usize, [p.y, p.u, p.v], [p.y_stride, p.uv_stride, p.uv_stride], 1, 1, None);
                    self.queue.push((smp.pts, out));
                    true
                }
                Ok(None) => { self.pool.push(out); true } // quadro invisível (só atualiza referências)
                Err(_) => { self.pool.push(out); false }
            },
            Codec::Vp9(d) => {
                let _ = d.push(&self.raw, Some(smp.pts));
                let mut ok = true;
                let mut got = false;
                // um superquadro tem até 8 quadros; `Again` vem tanto de "fila vazia" quanto de "quadro escondido
                // (alt-ref) decodificado", então insiste até 8 vezes para esvaziar a fila
                for _ in 0..9 {
                    match d.next_frame() {
                        Ok(fr) => {
                            if got { continue; } // um quadro mostrado por pacote (camadas espaciais: o de cima)
                            let hi = (fr.bit_depth > 8).then_some(fr.bit_depth);
                            let st = [fr.strides[0], *fr.strides.get(1).unwrap_or(&0), *fr.strides.get(2).unwrap_or(&0)];
                            let pl = [&fr.planes[0][..], fr.planes.get(1).map_or(&[][..], |v| &v[..]), fr.planes.get(2).map_or(&[][..], |v| &v[..])];
                            pack(&mut out, fr.width as usize, fr.height as usize, pl, st, fr.subsampling_x, fr.subsampling_y, hi);
                            got = true;
                        }
                        Err(rusty_vp9::Error::Again) => {}
                        Err(rusty_vp9::Error::Eof) => break,
                        Err(_) => { ok = false; break; }
                    }
                }
                if got { self.queue.push((smp.pts, out)); } else { self.pool.push(out); }
                ok
            }
            Codec::Av1(d) => match d.decode_pts(&self.raw, smp.pts) {
                Ok(pics) => {
                    // uma unidade temporal mostra no máximo um quadro (camadas espaciais: o de cima, o último)
                    if let Some(p) = pics.last() {
                        pack_av1(&mut out, p);
                        self.queue.push((p.pts, out));
                    } else { self.pool.push(out); }
                    true
                }
                Err(_) => { self.pool.push(out); false }
            },
            // os quadros saem já em ordem de exibição, com o tempo da amostra de cada um
            Codec::Hevc(d) => {
                self.pool.push(out);
                match d.decode(&self.raw, smp.pts) {
                    Ok(pics) => { self.solta_hevc(pics); true }
                    Err(_) => false,
                }
            }
            Codec::H264Alto(d) => {
                self.pool.push(out);
                match d.decodifica(&self.raw, smp.pts) { Ok(q) => { self.solta_alto(q); true } Err(_) => false }
            }
        };
        if !ok { self.errors += 1; self.perdeu(); }
        // C27.7: os que saíram agora com tempo antes do quadro-chave do recomeço dependiam da imagem perdida
        if self.perda_ate != i64::MIN {
            let mut k = antes;
            while k < self.queue.len() {
                if self.queue[k].0 < self.perda_ate { let (_, f) = self.queue.swap_remove(k); self.recycle(f); self.escondidos += 1; } else { k += 1; }
            }
        }
    }
    /// C27.7: a amostra atual não veio ou não decodificou.
    fn perdeu(&mut self) { self.espera_chave = true; self.perdas += 1; }
    /// Decodificador novo, com os parâmetros do contêiner (o modo rápido e a configuração do AV1 continuam).
    fn novo_decodificador(&mut self) {
        let h = match &self.codec { Codec::H264 { sps, pps, nal_len, .. } => Some((sps.clone(), pps.clone(), *nal_len)), _ => None };
        self.codec = new_codec(self.kind, h.as_ref().map(|(a, b, n)| (&a[..], &b[..], *n)));
        av1_prime(&mut self.codec, &self.av1_config);
        if self.fast { self.set_fast(true); }
    }
    fn solta_alto(&mut self, qs: Vec<oxideav_h264::Quadro>) {
        for q in qs { let mut f = self.blank(); pack_alto(&mut f, &q); self.queue.push((q.pts, f)); }
    }
    fn solta_hevc(&mut self, pics: Vec<filmcraft_hevc::Picture>) {
        for p in pics { let mut f = self.blank(); pack_hevc(&mut f, &p); self.queue.push((p.pts, f)); }
    }
    /// C27.6: a amostra `next` existe? Faz o salto que estava esperando, carrega o índice à frente e, no fim do arquivo,
    /// tira do decodificador os quadros que ele segurava para pôr em ordem.
    fn tem_proxima(&mut self, s: &mut dyn Source) -> bool {
        if let Some(a) = self.salto.take() {
            let alvo = match a { Salto::Para(t, _) | Salto::Chave(t) => t };
            self.am.traz(s, alvo);
            match a { Salto::Para(t, chave) => { self.mira(t); if chave { self.skip_before = self.am.v.get(self.next).map_or(self.skip_before, |x| x.pts); } } Salto::Chave(t) => { self.mira(t); self.skip_before = self.am.v.get(self.next).map_or(t, |x| x.pts); } }
        }
        self.am.garante(s, self.next);
        if !self.am.acabou(self.next) { return true; }
        if !self.esvaziado {
            self.esvaziado = true;
            if let Codec::Hevc(d) = &mut self.codec { let p = d.flush(); self.solta_hevc(p); }
            if let Codec::H264Alto(d) = &mut self.codec { let q = d.esvazia(); self.solta_alto(q); }
        }
        false
    }

    /// Decodifica até ter um quadro para entregar. Devolve (segundos, quadro) em ordem de exibição; `None` no fim.
    pub fn next_frame(&mut self, s: &mut dyn Source) -> Option<(f64, YuvFrame)> {
        let depth = if self.kind == Kind::H264 { REORDER } else { 0 };
        loop {
            let at_end = !self.tem_proxima(s);
            if self.queue.len() > depth || (at_end && !self.queue.is_empty()) {
                let k = self.queue.iter().enumerate().min_by_key(|(_, q)| q.0).map(|(k, _)| k)?;
                let (pts, f) = self.queue.swap_remove(k);
                if pts < self.skip_before { self.recycle(f); continue; }
                return Some((self.secs_of(pts), f));
            }
            if at_end { return None; }
            let i = self.next;
            self.next += 1;
            // já passou do relógio (ou fica antes do alvo de um seek) e nenhum quadro depende dele: nem decodifica
            let pts = self.am.v[i].pts;
            if (pts < self.late_before || pts < self.skip_before) && self.disposable(s, i) { self.skipped += 1; continue; }
            self.decode(s, i);
        }
    }

    /// C3.114: processa no máximo uma amostra por chamada. A GUI pode devolver o controle
    /// ao laço entre amostras, em vez de decodificar vários quadros de referência em um único ciclo.
    /// `now_ms` mede somente a chamada ao codec; leitura/demux fica fora dessa medição.
    /// Retorna (quadro pronto, ms dentro do codec, fim do fluxo).
    pub fn next_frame_step(
        &mut self,
        s: &mut dyn Source,
        mut now_ms: impl FnMut() -> u64,
    ) -> (Option<(f64, YuvFrame)>, u64, bool) {
        let depth = if self.kind == Kind::H264 { REORDER } else { 0 };
        let take_ready = |this: &mut Self, mais: bool| -> Option<(f64, YuvFrame)> {
            loop {
                if this.queue.len() <= depth && mais { return None; }
                let k = this.queue.iter().enumerate().min_by_key(|(_, q)| q.0).map(|(k, _)| k)?;
                let (pts, frame) = this.queue.swap_remove(k);
                if pts < this.skip_before {
                    this.recycle(frame);
                    continue;
                }
                return Some((this.secs_of(pts), frame));
            }
        };

        let mais = self.tem_proxima(s);
        if let Some(frame) = take_ready(self, mais) {
            return (Some(frame), 0, !mais && self.queue.is_empty());
        }
        if !mais {
            return (None, 0, self.queue.is_empty());
        }

        let i = self.next;
        self.next += 1;
        let pts = self.am.v[i].pts;
        if (pts < self.late_before || pts < self.skip_before) && self.disposable(s, i) {
            self.skipped += 1;
            return (None, 0, false);
        }
        let t0 = now_ms();
        self.decode(s, i);
        let decode_ms = now_ms().saturating_sub(t0);
        let mais = self.tem_proxima(s);
        let frame = take_ready(self, mais);
        let finished = !mais && self.queue.is_empty() && frame.is_none();
        (frame, decode_ms, finished)
    }

    /// C3.108: o relógio do player está em `secs`; quadros descartáveis com tempo anterior não são mais decodificados.
    pub fn set_late(&mut self, secs: f64) {
        self.late_before = self.start + (secs.max(0.0) * self.timescale as f64) as i64;
    }

    /// A amostra `i` pode ser pulada sem estragar as seguintes? H.264: todas as fatias com `nal_ref_idc == 0` (o
    /// decodificador não a guarda como referência, e a contagem de `frame_num`/POC só anda com referências). Só lê
    /// os cabeçalhos dos NALs. Os outros codecs: não (VP8/VP9/AV1 têm o modo rápido e o salto ao quadro-chave).
    fn disposable(&mut self, s: &mut dyn Source, i: usize) -> bool {
        let smp = self.am.v[i];
        // C27.6: no HEVC, as fatias de tipo par até 14 são "não-referência da subcamada": com uma subcamada só, de ninguém
        let hevc = self.kind == Kind::Hevc;
        let nl = match &self.codec {
            Codec::H264 { nal_len, .. } => *nal_len,
            Codec::H264Alto(_) => (self.av1_config.get(4).map_or(3, |b| b & 3)) as usize + 1,
            Codec::Hevc(_) if self.av1_config.get(21).is_some_and(|b| (b >> 3) & 7 <= 1) => (self.av1_config[21] & 3) as usize + 1,
            _ => return false,
        };
        if !self.am.prefixo.is_empty() { return false; }
        if smp.key || nl == 0 || nl > 4 { return false; }
        let (mut o, end, mut slice) = (smp.off, smp.off + smp.len as u64, false);
        let mut h = [0u8; 5];
        while o + nl as u64 + 1 <= end {
            if rd(s, o, &mut h[..nl + 1]) < nl + 1 { return false; }
            let l = h[..nl].iter().fold(0u64, |a, &b| (a << 8) | b as u64);
            let (kind, ref_idc) = (h[nl] & 0x1f, (h[nl] >> 5) & 3);
            if l == 0 { return false; }
            if hevc {
                let t = (h[nl] >> 1) & 63;
                if t < 32 { if t > 14 || t & 1 != 0 { return false; } slice = true; }
                o += nl as u64 + l;
                continue;
            }
            match kind {
                1 => { if ref_idc != 0 { return false; } slice = true; }
                5 => return false,
                _ => {}
            }
            o += nl as u64 + l;
        }
        slice
    }

    /// C3.108: muito atrasado (o decodificador não acompanha): pula direto para o último quadro-chave que já devia
    /// estar na tela em `secs` — como os players fazem ao "perder" um pedaço do grupo de quadros. Devolve `true` se
    /// pulou (só para frente: se não há quadro-chave adiante até `secs`, não faz nada).
    pub fn catch_up(&mut self, secs: f64) -> bool {
        let want = self.start + (secs.max(0.0) * self.timescale as f64) as i64;
        // C27.6: no filme com o índice aos poucos, o quadro-chave pode estar além do trecho carregado: usa o índice de saltos
        if !self.am.inteira() {
            let agora = self.am.v.get(self.next).map_or(i64::MAX, |x| x.pts);
            let Some(k) = self.am.salto_entre(agora, want) else { return false };
            self.recomeca();
            self.skip_before = k;
            self.salto = Some(Salto::Chave(k));
            self.jumps += 1;
            return true;
        }
        // amostras em ordem de decodificação: o tempo cresce (fora a pequena troca dos B-frames), então para 1 s depois
        let stop = want + self.timescale as i64;
        let Some(k) = (self.next..self.am.v.len()).take_while(|&i| self.am.v[i].pts <= stop)
            .filter(|&i| self.am.v[i].key && self.am.v[i].pts <= want).last() else { return false };
        self.recomeca();
        // quadros mostrados antes do quadro-chave (B-frames abertos) ficariam sem referência: só a partir dele
        self.skip_before = self.am.v[k].pts;
        self.next = k;
        self.jumps += 1;
        true
    }

    /// Vai para `secs`: recomeça no quadro-chave anterior (decodificador novo) e descarta os quadros antes do alvo.
    pub fn seek(&mut self, secs: f32) {
        // cai no quadro que está na tela no instante pedido (o último com tempo <= alvo), com 1 ms de folga: o `f32` de
        // 1,2 s é 1,2000000477 s
        let want = self.start + (secs.max(0.0) as f64 * self.timescale as f64) as i64 + (self.timescale / 1000) as i64;
        self.recomeca();
        if self.am.inteira() { self.mira(want); } else { self.skip_before = want; self.salto = Some(Salto::Para(want, false)); }
    }
    /// Decodificador novo e fila vazia (seek).
    fn recomeca(&mut self) {
        self.novo_decodificador();
        self.espera_chave = false;
        self.perda_ate = i64::MIN;
        let q = core::mem::take(&mut self.queue);
        for (_, f) in q { self.recycle(f); }
        self.esvaziado = false;
        self.salto = None;
    }
    /// Escolhe, nas amostras carregadas, o quadro na tela em `want` e o quadro-chave de onde começar.
    fn mira(&mut self, want: i64) {
        let first = self.am.v.iter().map(|x| x.pts).min().unwrap_or(self.start);
        let target = self.am.v.iter().map(|x| x.pts).filter(|&p| p <= want).max().unwrap_or(first);
        self.next = self.am.v.iter().enumerate().filter(|(_, x)| x.key && x.pts <= target).map(|(i, _)| i).last().unwrap_or(0);
        self.skip_before = target;
    }
    /// C3.181: prévia do arraste da barra de progresso: como [`seek`](Self::seek), mas o primeiro quadro entregue é o
    /// quadro-chave antes de `secs` (aparece logo); os seguintes vão chegando até o alvo. Devolve o instante (s) do
    /// quadro-chave.
    pub fn seek_key(&mut self, secs: f32) -> f32 {
        self.seek(secs);
        if let Some(Salto::Para(want, _)) = self.salto {
            // C27.6: ainda sem carregar o trecho: o ponto de salto antes do alvo (quase sempre o próprio quadro-chave)
            self.salto = Some(Salto::Para(want, true));
            let kp = self.am.salto_entre(i64::MIN, want).unwrap_or(self.start);
            return (kp - self.start) as f32 / self.timescale.max(1) as f32;
        }
        let kp = self.am.v.get(self.next).map_or(self.skip_before, |s| s.pts);
        self.skip_before = kp;
        (kp - self.start) as f32 / self.timescale.max(1) as f32
    }
    /// Modo rápido para quando o decodificador não acompanha o tempo real: no AV1 os quadros que nenhum outro usa de
    /// referência pulam deblocking/CDEF/restauração (o "draft" do decodificador; a diferença quase não se vê e não se
    /// propaga). Devolve `true` se o codec tem esse modo.
    pub fn set_fast(&mut self, on: bool) -> bool {
        match &mut self.codec { Codec::Av1(d) => { d.set_draft(on); self.fast = on; true } Codec::Hevc(d) => { d.set_draft(on); self.fast = on; true } _ => false }
    }
    /// Devolve um quadro já usado (o decodificador reaproveita os planos).
    pub fn recycle(&mut self, f: YuvFrame) {
        match &mut self.codec {
            Codec::H264 { dec, .. } => dec.recycle_frame(f),
            _ => if self.pool.len() < FRAME_POOL_MAX { self.pool.push(f) },
        }
    }
}

/// YUV 4:2:0 (BT.601, faixa limitada 16-235) → RGB `0xFFRRGGBB`, escalado para `dw`x`dh` (vizinho mais próximo nos
/// eixos; o player já pede o tamanho da tela, então não há uma segunda escala).
///
/// C3.108: o caminho de sempre do player (1080p a cada quadro). Tabelas para os produtos, uma linha de origem por vez
/// (sem `get` por pixel) e linhas repetidas copiadas da anterior (ampliação). Resultado idêntico à fórmula direta
/// (ver o teste `to_rgb_matches_the_formula`).
/// Área de trabalho persistente do conversor. Mantém índices e linhas entre quadros para
/// que a reprodução 1080p não faça quatro alocações temporárias a cada atualização.
#[derive(Default)]
pub struct RgbWorkspace {
    xs: Vec<(u32, u32)>,
    ry: Vec<u8>,
    ru: Vec<u8>,
    rv: Vec<u8>,
}

pub fn to_rgb(f: &YuvFrame, dw: usize, dh: usize, out: &mut Vec<u32>) {
    let mut work = RgbWorkspace::default();
    to_rgb_with_workspace(f, dw, dh, out, &mut work);
}

pub fn to_rgb_with_workspace(f: &YuvFrame, dw: usize, dh: usize, out: &mut Vec<u32>, work: &mut RgbWorkspace) {
    // Buffer de saída reaproveitado: todo pixel é escrito abaixo.
    let pixels = dw.saturating_mul(dh);
    if out.len() != pixels { out.clear(); out.resize(pixels, 0xFF00_0000); }
    if f.width == 0 || f.height == 0 || dw == 0 || dh == 0 { out.fill(0xFF00_0000); return; }
    let (w, h) = (f.width, f.height);
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    if f.y.len() < w * h || f.u.len() < cw * ch || f.v.len() < cw * ch { return to_rgb_slow(f, dw, dh, out); }
    if work.xs.len() != dw {
        work.xs.clear();
        work.xs.reserve(dw);
        work.xs.extend((0..dw).map(|x| { let sx = (x * w / dw).min(w - 1); (sx as u32, (sx / 2) as u32) }));
    }
    work.ry.resize(dw, 0);
    work.ru.resize(dw, 0);
    work.rv.resize(dw, 0);
    let (xs, ry, ru, rv) = (&work.xs, &mut work.ry, &mut work.ru, &mut work.rv);
    let mut prev_sy = usize::MAX;
    for y in 0..dh {
        let sy = (y * h / dh).min(h - 1);
        if sy == prev_sy {
            let (done, rest) = out.split_at_mut(y * dw);
            rest[..dw].copy_from_slice(&done[(y - 1) * dw..]);
            continue;
        }
        prev_sy = sy;
        let yrow = &f.y[sy * w..sy * w + w];
        let c0 = (sy / 2) * cw;
        let (urow, vrow) = (&f.u[c0..c0 + cw], &f.v[c0..c0 + cw]);
        for (k, &(sx, cx)) in xs.iter().enumerate() {
            ry[k] = yrow[sx as usize];
            ru[k] = urow[cx as usize];
            rv[k] = vrow[cx as usize];
        }
        convert_row(&ry[..dw], &ru[..dw], &rv[..dw], &mut out[y * dw..(y + 1) * dw]);
    }
}

/// Uma linha já na escala: Y, U e V por pixel → `0xFFRRGGBB`. SSE2 de 8 em 8 (`pmaddwd` dá os mesmos inteiros da
/// fórmula e `packuswb` limita a 0..255); o resto com as tabelas.
pub(crate) fn convert_row(ys: &[u8], us: &[u8], vs: &[u8], out: &mut [u32]) { convert_row_dim(ys, us, vs, out, 256) }

/// C3.176: a mesma conversão com o **brilho por software** (`b` de 0 a 256, 256 = sem mudança) já dentro do SSE2:
/// cada canal sai como `(c·b) >> 8`, o mesmo inteiro de `FbFormat::pixel`, sem uma segunda passada escalar por pixel.
pub(crate) fn convert_row_dim(ys: &[u8], us: &[u8], vs: &[u8], out: &mut [u32], b: u32) {
    let n = out.len().min(ys.len()).min(us.len()).min(vs.len());
    let dim = b < 256;
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 faz parte do x86-64 básico (o alvo do Fer e o host dos testes); leituras de 8 bytes e escritas
        // de 8 pixels só enquanto `i + 8 <= n`, e os três planos têm `n` bytes.
        unsafe {
            use core::arch::x86_64::*;
            let z = _mm_setzero_si128();
            let (c16, c128) = (_mm_set1_epi16(16), _mm_set1_epi16(128));
            let k_y = _mm_set1_epi32((128 << 16) | 298); // (y, 1) · (298, 128) = 298·y + 128
            let k_r = _mm_set1_epi32(409);                     // (v, 0) · (409, 0)
            let k_g = _mm_set1_epi32(((-208i32 as u16 as i32) << 16) | (-100i32 as u16 as i32)); // (u, v) · (-100, -208)
            let k_b = _mm_set1_epi32(516);                     // (u, 0) · (516, 0)
            let one = _mm_set1_epi16(1);
            // com brilho, o alfa sai zero (como `FbFormat::pixel`, que mascara so os canais)
            let alpha = if dim { z } else { _mm_set1_epi8(-1) };
            let bvec = _mm_set1_epi16(b.min(256) as i16);
            // (c·b) >> 8 em 16 bits (255·256 cabe), de volta a bytes
            let dim8 = |x: __m128i| -> __m128i { _mm_packus_epi16(_mm_srli_epi16(_mm_mullo_epi16(_mm_unpacklo_epi8(x, z), bvec), 8), z) };
            while i + 8 <= n {
                let y8 = _mm_sub_epi16(_mm_unpacklo_epi8(_mm_loadl_epi64(ys.as_ptr().add(i) as *const __m128i), z), c16);
                let u8_ = _mm_sub_epi16(_mm_unpacklo_epi8(_mm_loadl_epi64(us.as_ptr().add(i) as *const __m128i), z), c128);
                let v8 = _mm_sub_epi16(_mm_unpacklo_epi8(_mm_loadl_epi64(vs.as_ptr().add(i) as *const __m128i), z), c128);
                let ch = |lo: bool| -> (__m128i, __m128i, __m128i) {
                    let pick = |a: __m128i, b: __m128i| if lo { _mm_unpacklo_epi16(a, b) } else { _mm_unpackhi_epi16(a, b) };
                    let yt = _mm_madd_epi16(pick(y8, one), k_y);
                    let r = _mm_srai_epi32(_mm_add_epi32(yt, _mm_madd_epi16(pick(v8, z), k_r)), 8);
                    let g = _mm_srai_epi32(_mm_add_epi32(yt, _mm_madd_epi16(pick(u8_, v8), k_g)), 8);
                    let b = _mm_srai_epi32(_mm_add_epi32(yt, _mm_madd_epi16(pick(u8_, z), k_b)), 8);
                    (r, g, b)
                };
                let (r0, g0, b0) = ch(true);
                let (r1, g1, b1) = ch(false);
                let mut r = _mm_packus_epi16(_mm_packs_epi32(r0, r1), z);
                let mut g = _mm_packus_epi16(_mm_packs_epi32(g0, g1), z);
                let mut b = _mm_packus_epi16(_mm_packs_epi32(b0, b1), z);
                if dim { r = dim8(r); g = dim8(g); b = dim8(b); }
                let bg = _mm_unpacklo_epi8(b, g);
                let ra = _mm_unpacklo_epi8(r, alpha);
                let p = out.as_mut_ptr().add(i) as *mut __m128i;
                _mm_storeu_si128(p, _mm_unpacklo_epi16(bg, ra));
                _mm_storeu_si128(p.add(1), _mm_unpackhi_epi16(bg, ra));
                i += 8;
            }
        }
    }
    let t = tables();
    for k in i..n {
        let yy = t.y[ys[k] as usize];
        let (u, v) = (us[k] as usize, vs[k] as usize);
        let (r, g, bl) = (clamp8(yy + t.rv[v]), clamp8(yy + t.gu[u] + t.gv[v]), clamp8(yy + t.bu[u]));
        out[k] = if dim { (r * b >> 8) << 16 | (g * b >> 8) << 8 | (bl * b >> 8) } else { 0xFF00_0000 | r << 16 | g << 8 | bl };
    }
}

#[inline(always)]
fn clamp8(x: i32) -> u32 { (x >> 8).clamp(0, 255) as u32 }

/// Produtos da conversão BT.601, já com o arredondamento (+128) na parcela do Y.
struct Tables { y: [i32; 256], rv: [i32; 256], gu: [i32; 256], gv: [i32; 256], bu: [i32; 256] }
fn tables() -> &'static Tables {
    static T: Tables = {
        let mut t = Tables { y: [0; 256], rv: [0; 256], gu: [0; 256], gv: [0; 256], bu: [0; 256] };
        let mut i = 0;
        while i < 256 {
            let c = i as i32 - 128;
            t.y[i] = (i as i32 - 16) * 298 + 128;
            t.rv[i] = 409 * c;
            t.gu[i] = -100 * c;
            t.gv[i] = -208 * c;
            t.bu[i] = 516 * c;
            i += 1;
        }
        t
    };
    &T
}

/// A fórmula direta, com planos incompletos (quadro estragado): o que faltar vira preto/cinza.
fn to_rgb_slow(f: &YuvFrame, dw: usize, dh: usize, out: &mut [u32]) {
    let cw = f.width.div_ceil(2);
    for y in 0..dh {
        let sy = (y * f.height / dh).min(f.height - 1);
        let (yrow, crow) = (sy * f.width, (sy / 2) * cw);
        for x in 0..dw {
            let sx = (x * f.width / dw).min(f.width - 1);
            let yy = (*f.y.get(yrow + sx).unwrap_or(&16) as i32 - 16) * 298;
            let u = *f.u.get(crow + sx / 2).unwrap_or(&128) as i32 - 128;
            let v = *f.v.get(crow + sx / 2).unwrap_or(&128) as i32 - 128;
            let r = ((yy + 409 * v + 128) >> 8).clamp(0, 255) as u32;
            let g = ((yy - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u32;
            let b = ((yy + 516 * u + 128) >> 8).clamp(0, 255) as u32;
            out[y * dw + x] = 0xFF00_0000 | r << 16 | g << 8 | b;
        }
    }
}

/// Tamanho que cabe em `bw`x`bh` mantendo a proporção do vídeo.
pub fn fit(vw: u32, vh: u32, bw: usize, bh: usize) -> (usize, usize) {
    if vw == 0 || vh == 0 { return (bw, bh); }
    let k = (bw as f64 / vw as f64).min(bh as f64 / vh as f64);
    (((vw as f64 * k) as usize).max(1), ((vh as f64 * k) as usize).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;
    use alloc::vec;

    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn crc32(d: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in d { c ^= b as u32; for _ in 0..8 { c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }; } }
        !c
    }
    fn refs(name: &str) -> Vec<(usize, usize, u32)> {
        let t = String::from_utf8(file(&std::format!("{name}.crc"))).unwrap();
        t.lines().map(|l| { let v: Vec<&str> = l.split(' ').collect(); (v[0].parse().unwrap(), v[1].parse().unwrap(), u32::from_str_radix(v[2], 16).unwrap()) }).collect()
    }
    use alloc::string::String;
    fn frame_crc(f: &YuvFrame) -> u32 { let mut d = f.y.clone(); d.extend_from_slice(&f.u); d.extend_from_slice(&f.v); crc32(&d) }

    /// C27.7: um arquivo com um buraco (bytes que não se leem). Leitura que toca o buraco falha.
    struct Furo<'a> { d: &'a [u8], ini: u64, fim: u64, armado: bool }
    impl Source for Furo<'_> {
        fn len(&self) -> u64 { self.d.len() as u64 }
        fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
            if self.armado && off < self.fim && off + buf.len() as u64 > self.ini { return Err(()); }
            Mem(self.d).read_at(off, buf)
        }
    }

    /// C27.7: uma amostra no meio do primeiro GOP não se lê (o pendrive falhou ali). Nenhum quadro que dependa dela pode
    /// aparecer: tudo o que sai é idêntico a algum quadro do ffmpeg (os que saem entre a perda e o próximo quadro-chave
    /// são só os decodificados antes dela, B-frames em ordem de exibição), e depois do quadro-chave o vídeo segue inteiro. No HEVC de GOP aberto, os quadros "pendurados" no GOP anterior (antes do
    /// quadro-chave em tempo) também ficam de fora.
    #[test]
    fn amostra_perdida_nunca_vira_borrao() {
        for (name, ext) in [("vid_main", "mp4"), ("vid_high", "mp4"), ("vid_hevcopen", "mp4"), ("vid_vp9", "webm")] {
            let f = file(&std::format!("{name}.{ext}"));
            let want = refs(name);
            let (_, mut limpo) = open(&mut Mem(&f)).unwrap();
            let mut certos = alloc::collections::BTreeMap::new();
            let mut src = Mem(&f);
            let mut i = 0;
            while let Some((t, fr)) = limpo.next_frame(&mut src) { assert_eq!(frame_crc(&fr), want[i].2); certos.insert((t * 1e6) as i64, frame_crc(&fr)); limpo.recycle(fr); i += 1; }
            let (_, st0) = open(&mut Mem(&f)).unwrap();
            let smp = st0.am.v[10];
            let chave2 = st0.am.v.iter().filter(|x| x.key).nth(1).expect("dois quadros-chave").pts;
            let t_chave = st0.secs_of(chave2);
            let mut furo = Furo { d: &f, ini: smp.off, fim: smp.off + smp.len as u64, armado: false };
            let (_, mut st) = open(&mut furo).unwrap();
            furo.armado = true; // o buraco aparece com o filme já aberto (o índice inteiro do WebM passa por ali)
            let (mut n, mut depois) = (0usize, 0usize);
            while let Some((t, fr)) = st.next_frame(&mut furo) {
                let us = (t * 1e6) as i64;
                assert_eq!(certos.get(&us).copied(), Some(frame_crc(&fr)), "{name}: quadro em {t:.3} s nao e nenhum do ffmpeg (borrao)");
                if t >= t_chave - 1e-6 { depois += 1; }
                st.recycle(fr);
                n += 1;
            }
            let todos_depois = certos.keys().filter(|&&us| us as f64 / 1e6 >= t_chave - 1e-6).count();
            assert_eq!(depois, todos_depois, "{name}: depois do quadro-chave o video segue inteiro");
            assert!(st.perdas >= 1 && st.recomecos == 1, "{name}: perdas {} recomecos {}", st.perdas, st.recomecos);
            assert!(n < certos.len(), "{name}");
        }
    }

    #[test]
    fn decodes_every_frame_exactly_like_ffmpeg() {
        // Main com B-frames e áudio (moov no fim), High (CABAC, 8x8, recorte 352x200), Baseline (CAVLC), fragmentado
        for (name, ext, codec) in [("vid_main", "mp4", "H.264"), ("vid_high", "mp4", "H.264"), ("vid_base", "mp4", "H.264"), ("vid_frag", "mp4", "H.264"),
            // WebM: VP8 com alt-ref, VP9 com superquadros, VP9 em tamanho ímpar
            ("vid_vp8", "webm", "VP8"), ("vid_vp9", "webm", "VP9"), ("vid_vp9odd", "webm", "VP9"),
            // AV1: libaom em WebM, SVT-AV1 em MP4 (referência: libdav1d)
            ("vid_av1", "webm", "AV1"), ("vid_av1svt", "mp4", "AV1"),
            // C27.6: HEVC Main, Main 10 (ponderada, WPP, fatias, listas de escala), GOP aberto com recorte; e em Matroska
            ("vid_hevc", "mp4", "HEVC"), ("vid_hevc10", "mp4", "HEVC"), ("vid_hevcopen", "mp4", "HEVC"), ("vid_vp9_10", "webm", "VP9"), ("vid_h264_10", "mp4", "H.264"), ("vid_h264_422", "mp4", "H.264"), ("vid_h264_int", "mp4", "H.264"), ("filme_h264", "mkv", "H.264"), ("filme_hevc", "mkv", "HEVC")] {
            let f = file(&std::format!("{name}.{ext}"));
            let want = refs(name);
            let mut src = Mem(&f);
            let (meta, mut st) = open(&mut src).unwrap_or_else(|| panic!("{name}: abre"));
            assert_eq!((meta.width as usize, meta.height as usize), (want[0].0, want[0].1), "{name}");
            assert_eq!(meta.codec, codec);
            let mut n = 0usize;
            let mut last = -1.0f64;
            while let Some((t, fr)) = st.next_frame(&mut src) {
                assert_eq!((fr.width, fr.height), (want[0].0, want[0].1), "{name} quadro {n}");
                assert!(t > last, "{name}: ordem de exibição ({t} depois de {last})");
                last = t;
                assert_eq!(frame_crc(&fr), want[n].2, "{name}: quadro {n} (t={t:.3}) difere do ffmpeg");
                st.recycle(fr);
                n += 1;
            }
            assert_eq!(n, want.len(), "{name}: total de quadros");
            assert_eq!(st.errors, 0, "{name}");
        }
        let (m, _) = open(&mut Mem(&file("vid_main.mp4"))).unwrap();
        assert!(m.has_audio && (m.secs - 2.0).abs() < 0.05 && (m.fps - 25.0).abs() < 0.5, "{m:?}");
        let (m, _) = open(&mut Mem(&file("vid_high.mp4"))).unwrap();
        assert!(!m.has_audio);
        for n in ["vid_vp8.webm", "vid_vp9.webm"] {
            let (m, _) = open(&mut Mem(&file(n))).unwrap();
            assert!(m.has_audio && m.container == "WebM" && (m.secs - 2.0).abs() < 0.05 && (m.fps - 25.0).abs() < 0.5, "{n}: {m:?}");
        }
        assert!(!open(&mut Mem(&file("vid_vp9odd.webm"))).unwrap().0.has_audio);
    }
    #[test]
    fn seek_starts_at_the_previous_keyframe_and_lands_on_the_target() {
        for (name, ext) in [("vid_main", "mp4"), ("vid_vp9", "webm"), ("vid_vp8", "webm"), ("vid_av1", "webm"), ("vid_av1svt", "mp4"), ("vid_hevc", "mp4"), ("vid_hevc10", "mp4"), ("vid_h264_10", "mp4"), ("vid_h264_int", "mp4")] {
            let f = file(&std::format!("{name}.{ext}"));
            let want = refs(name);
            let mut src = Mem(&f);
            let (_, mut st) = open(&mut src).unwrap();
            for t in [1.2f32, 0.0, 1.96, 0.5] {
                st.seek(t);
                let (pt, fr) = st.next_frame(&mut src).unwrap();
                let idx = (pt * 25.0).round() as usize;
                assert!(pt <= t as f64 + 0.0015 && t as f64 - pt < 0.04, "{name} t={t}: chegou em {pt} (quadro na tela nesse instante)");
                assert_eq!(frame_crc(&fr), want[idx].2, "{name} t={t}: quadro {idx} depois do seek");
                st.recycle(fr);
            }
        }
    }
    #[test]
    fn c3181_preview_seek_delivers_the_keyframe_first_and_then_reaches_the_target() {
        for (name, ext) in [("vid_main", "mp4"), ("vid_vp9", "webm"), ("vid_av1", "webm")] {
            let f = file(&std::format!("{name}.{ext}"));
            let want = refs(name);
            let mut src = Mem(&f);
            let (_, mut st) = open(&mut src).unwrap();
            let key = st.seek_key(1.5);
            assert!(key <= 1.5 + 0.001, "{name}: quadro-chave {key} depois do alvo");
            let (pt, fr) = st.next_frame(&mut src).unwrap();
            assert!((pt - key as f64).abs() < 0.002, "{name}: primeiro quadro {pt}, quadro-chave {key}");
            assert_eq!(frame_crc(&fr), want[(pt * 25.0).round() as usize].2, "{name}: o quadro-chave decodificado é o certo");
            st.recycle(fr);
            // os seguintes continuam em ordem até o alvo
            let mut last = pt;
            while last < 1.5 - 0.001 {
                let (p, fr) = st.next_frame(&mut src).unwrap();
                assert!(p > last, "{name}: em ordem");
                assert_eq!(frame_crc(&fr), want[(p * 25.0).round() as usize].2, "{name}: quadro {p}");
                st.recycle(fr);
                last = p;
            }
        }
    }
    #[test]
    fn rgb_conversion_and_fit() {
        let f = YuvFrame { width: 2, height: 2, y: vec![16, 235, 128, 128], u: vec![128], v: vec![128] };
        let mut out = Vec::new();
        to_rgb(&f, 2, 2, &mut out);
        assert_eq!(out[0] & 0xFFFFFF, 0x000000, "Y=16 é preto");
        assert_eq!(out[1] & 0xFFFFFF, 0xFFFFFF, "Y=235 é branco");
        let g = (out[2] >> 8) & 255;
        assert!((128..132).contains(&g), "cinza médio {g}");
        assert_eq!(fit(1920, 1080, 800, 800), (800, 450));
        assert_eq!(fit(480, 640, 1000, 500), (375, 500));
        let m = |codec, width, height| VideoMeta { codec, width, height, ..Default::default() };
        // sem teto de resolução: 4K e 8K abrem; só tamanho impossível é recusado
        for (c, w, h) in [("VP9", 3840, 2160), ("AV1", 7680, 4320), ("H.264", 4320, 7680), ("VP8", 1920, 1080)] { assert!(too_big(&m(c, w, h)).is_none(), "{c} {w}x{h}"); }
        assert!(too_big(&m("AV1", 0, 720)).is_some() && too_big(&m("VP9", 40000, 100)).is_some());
        // memória estimada: 4K H.264 ~150 MB, 8K AV1 bem mais (16 bits por amostra)
        let e4k = mem_estimate(&m("H.264", 3840, 2160)) >> 20;
        let e8k = mem_estimate(&m("AV1", 7680, 4320)) >> 20;
        assert!((140..180).contains(&e4k) && e8k > 1000, "{e4k} {e8k}");
    }
    #[test]
    fn to_rgb_matches_the_formula() {
        // tamanhos ímpares, redução e ampliação: a versão com tabelas dá exatamente o que a fórmula dá
        let mut seed = 12345u32;
        let mut rnd = || { seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345); (seed >> 16) as u8 };
        for (w, h, dw, dh) in [(7usize, 5usize, 7usize, 5usize), (33, 17, 20, 9), (16, 9, 41, 23), (1, 1, 3, 2), (64, 36, 64, 36)] {
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            let f = YuvFrame { width: w, height: h, y: (0..w * h).map(|_| rnd()).collect(), u: (0..cw * ch).map(|_| rnd()).collect(), v: (0..cw * ch).map(|_| rnd()).collect() };
            let (mut fast, mut slow) = (Vec::new(), vec![0u32; dw * dh]);
            to_rgb(&f, dw, dh, &mut fast);
            to_rgb_slow(&f, dw, dh, &mut slow);
            assert_eq!(fast, slow, "{w}x{h} -> {dw}x{dh}");
        }
        // planos incompletos: não entra em pânico (cai na fórmula com cinza no que falta)
        let f = YuvFrame { width: 4, height: 4, y: vec![100; 10], u: vec![], v: vec![] };
        let mut out = Vec::new();
        to_rgb(&f, 4, 4, &mut out);
        assert_eq!(out.len(), 16);
    }
    #[test]
    fn late_frames_nobody_references_are_skipped_without_damaging_the_rest() {
        // relógio lá na frente: todo B-frame descartável é pulado; os quadros que saem são idênticos aos do ffmpeg
        for name in ["vid_main", "vid_high", "vid_hevc", "vid_h264_10"] {
            let f = file(&std::format!("{name}.mp4"));
            let want = refs(name);
            let mut src = Mem(&f);
            let (meta, mut st) = open(&mut src).unwrap();
            st.set_late(1e9);
            let (mut n, mut last) = (0usize, -1.0f64);
            while let Some((t, fr)) = st.next_frame(&mut src) {
                let idx = (t * meta.fps as f64).round() as usize;
                assert!(t > last, "{name}: ordem de exibição");
                last = t;
                assert_eq!(frame_crc(&fr), want[idx].2, "{name}: quadro {idx} difere do ffmpeg depois de pular os descartáveis");
                st.recycle(fr);
                n += 1;
            }
            assert!(st.skipped > 0 && n + st.skipped as usize == want.len(), "{name}: {n} mostrados + {} pulados de {}", st.skipped, want.len());
            assert_eq!(st.errors, 0, "{name}");
        }
        // relógio no começo: nada é pulado
        let f = file("vid_main.mp4");
        let mut src = Mem(&f);
        let (_, mut st) = open(&mut src).unwrap();
        st.set_late(0.0);
        while let Some((_, fr)) = st.next_frame(&mut src) { st.recycle(fr); }
        assert_eq!(st.skipped, 0);
    }
    /// C27.6: um filme em MKV com o índice feito aos poucos: os mesmos quadros do índice inteiro, do começo ao fim e
    /// depois de saltar para qualquer lugar.
    #[test]
    fn c276_filme_com_o_indice_aos_poucos_mostra_os_mesmos_quadros() {
        for nome in ["filme_h264", "filme_hevc"] {
            let f = file(&std::format!("{nome}.mkv"));
            let want = refs(nome);
            let mut src = Mem(&f);
            let (meta, mut st) = open(&mut src).unwrap();
            assert!((meta.secs - 4.0).abs() < 0.1 && (meta.fps - 24.0).abs() < 0.6, "{meta:?}");
            let t = mkv::probe(&mut src).unwrap().video().unwrap().clone();
            st.am = Amostras::do_mkv_em(&mut src, &t, 0).unwrap();
            assert!(!st.am.inteira());
            let idx = |t: f64| (t * 24.0).round() as usize;
            let mut n = 0;
            while let Some((t, fr)) = st.next_frame(&mut src) { assert_eq!((idx(t), frame_crc(&fr)), (n, want[n].2), "{nome} quadro {n}"); st.recycle(fr); n += 1; }
            assert_eq!(n, want.len());
            for t in [3.2f32, 0.0, 2.6, 1.1, 3.95] {
                st.seek(t);
                let (pt, fr) = st.next_frame(&mut src).unwrap();
                assert!(pt <= t as f64 + 0.0015 && t as f64 - pt < 0.043, "{nome} t={t}: chegou em {pt}");
                assert_eq!(frame_crc(&fr), want[idx(pt)].2, "{nome} t={t}");
                st.recycle(fr);
                // prévia do arraste: primeiro o quadro-chave
                let k = st.seek_key(t);
                let (pt, fr) = st.next_frame(&mut src).unwrap();
                assert!((pt - k as f64).abs() < 0.002 && pt <= t as f64 + 0.002, "{nome} t={t}: chave {k}, veio {pt}");
                assert_eq!(frame_crc(&fr), want[idx(pt)].2);
                st.recycle(fr);
            }
            // muito atrás do som: pula para o último ponto de salto que já devia estar na tela
            st.seek(0.0);
            let (_, fr) = st.next_frame(&mut src).unwrap();
            st.recycle(fr);
            assert!(st.catch_up(3.5), "{nome}");
            let (pt, fr) = st.next_frame(&mut src).unwrap();
            assert!(pt > 1.9 && pt <= 3.5, "{nome}: {pt}");
            assert_eq!(frame_crc(&fr), want[idx(pt)].2);
        }
    }
    #[test]
    fn far_behind_jumps_to_the_next_keyframe() {
        for name in ["vid_main", "vid_av1svt"] {
            let ext = if name == "vid_main" { "mp4" } else { "mp4" };
            let f = file(&std::format!("{name}.{ext}"));
            let want = refs(name);
            let mut src = Mem(&f);
            let (meta, mut st) = open(&mut src).unwrap();
            let keys: Vec<i64> = st.am.v.iter().filter(|x| x.key).map(|x| x.pts).collect();
            if keys.len() < 2 { continue; }
            let (_, fr) = st.next_frame(&mut src).unwrap();
            st.recycle(fr);
            // o segundo quadro-chave já devia estar na tela: salta para ele
            let k = st.secs_of(keys[1]);
            assert!(st.catch_up(k + 0.01), "{name}: salta");
            assert_eq!(st.jumps, 1);
            let (t, fr) = st.next_frame(&mut src).unwrap();
            assert!((t - k).abs() < 1e-6, "{name}: recomeça no quadro-chave ({t} vs {k})");
            let idx = (t * meta.fps as f64).round() as usize;
            assert_eq!(frame_crc(&fr), want[idx].2, "{name}: quadro {idx} depois do salto");
            st.recycle(fr);
            // não há quadro-chave adiante até o instante pedido: não salta
            assert!(!st.catch_up(k), "{name}: não volta para trás");
        }
    }
    /// C27.6: muitos estragos pequenos (o que um download ruim faz): nenhum pode derrubar o serviço de vídeo.
    /// `ESTRAGOS=2000 cargo test ... c276_estragos -- --ignored` roda mais.
    #[test]
    fn c276_estragos_pequenos_nao_derrubam_o_decodificador() {
        let voltas: u32 = std::env::var("ESTRAGOS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut r = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        for n in ["vid_hevc.mp4", "vid_hevc10.mp4", "vid_hevcopen.mp4", "vid_h264_10.mp4", "vid_h264_422.mp4", "vid_h264_int.mp4"] {
            let f = file(n);
            for volta in 0..voltas {
                let mut bad = f.clone();
                for _ in 0..1 + r() % 12 { let at = (r() % bad.len() as u64) as usize; bad[at] ^= 1 << (r() % 8); }
                let copia = bad.clone();
                let ok = std::panic::catch_unwind(move || { if let Some((_, mut st)) = open(&mut Mem(&bad)) { let mut src = Mem(&bad); let mut k = 0; while let Some((_, fr)) = st.next_frame(&mut src) { st.recycle(fr); k += 1; if k > 400 { break; } } } });
                if ok.is_err() { let _ = std::fs::write("/tmp/estrago.bin", &copia); }
                assert!(ok.is_ok(), "{n} volta {volta}");
            }
        }
    }
    #[test]
    fn damaged_files_do_not_panic() {
        let f = file("vid_main.mp4");
        let mut bad = f.clone();
        let mid = bad.len() / 3;
        for b in &mut bad[mid..mid + 200] { *b ^= 0x5A; }
        if let Some((_, mut st)) = open(&mut Mem(&bad)) { let mut src = Mem(&bad); while let Some((_, fr)) = st.next_frame(&mut src) { st.recycle(fr); } }
        for cut in [0usize, 100, 1000, 30_000] { let _ = open(&mut Mem(&f[..cut.min(f.len())])); }
        // áudio só (M4A) não é vídeo
        assert!(open(&mut Mem(&file("aac_stereo.m4a"))).is_none());
        for n in ["vid_vp8.webm", "vid_vp9.webm", "vid_av1.webm", "vid_av1svt.mp4", "vid_hevc.mp4", "vid_hevc10.mp4", "vid_hevcopen.mp4", "vid_h264_10.mp4", "vid_h264_422.mp4", "vid_h264_int.mp4", "filme_h264.mkv", "filme_hevc.mkv"] {
            let f = file(n);
            for seed in [3usize, 7, 11] {
                let mut bad = f.clone();
                let at = bad.len() * seed / 13;
                for b in &mut bad[at..(at + 300).min(f.len())] { *b ^= 0x5A; }
                if let Some((_, mut st)) = open(&mut Mem(&bad)) { let mut src = Mem(&bad); while let Some((_, fr)) = st.next_frame(&mut src) { st.recycle(fr); } }
            }
            for cut in [0usize, 100, 1000, 30_000] { if let Some((_, mut st)) = open(&mut Mem(&f[..cut.min(f.len())])) { let mut src = Mem(&f[..cut.min(f.len())]); while let Some((_, fr)) = st.next_frame(&mut src) { st.recycle(fr); } } }
        }
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn speed() {
        let path = std::env::var("VIDBENCH").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/vid_main.mp4").into());
        let f = std::fs::read(&path).unwrap();
        let t = std::time::Instant::now();
        let mut n = 0;
        for _ in 0..5 {
            let mut src = crate::Mem(&f);
            let (_, mut st) = super::open(&mut src).unwrap();
            let mut rgb = alloc::vec::Vec::new();
            while let Some((_, fr)) = st.next_frame(&mut src) { super::to_rgb(&fr, 640, 480, &mut rgb); st.recycle(fr); n += 1; }
        }
        let s = t.elapsed().as_secs_f64();
        std::println!("{path}: {n} quadros (+RGB 640x480) em {s:.3} s = {:.0} quadros/s", n as f64 / s);
    }
    /// C3.108: decodificação sozinha, com os descartáveis pulados, e conversão RGB no tamanho da tela do Surface Go.
    #[test]
    #[ignore]
    fn speed_1080p() {
        let path = std::env::var("VIDBENCH").unwrap();
        let f = std::fs::read(&path).unwrap();
        for late in [false, true] {
            let mut src = crate::Mem(&f);
            let (_, mut st) = super::open(&mut src).unwrap();
            if late { st.set_late(1e9); }
            let t = std::time::Instant::now();
            let mut n = 0;
            let mut frames = alloc::vec::Vec::new();
            while let Some((_, fr)) = st.next_frame(&mut src) { n += 1; if frames.len() < 4 { frames.push(fr) } else { st.recycle(fr) } }
            let s = t.elapsed().as_secs_f64();
            std::println!("{}: {n} quadros mostrados, {} pulados, {s:.3} s ({:.1} ms por quadro do vídeo)", if late { "atrasado " } else { "normal   " }, st.skipped, s * 1000.0 / (n + st.skipped as usize) as f64);
            if !late {
                let mut rgb = alloc::vec::Vec::new();
                let t = std::time::Instant::now();
                for _ in 0..30 { for fr in &frames { super::to_rgb(core::hint::black_box(fr), 1800, 1012, &mut rgb); core::hint::black_box(&rgb); } }
                let a = t.elapsed().as_secs_f64() * 1000.0 / 120.0;
                let mut slow = alloc::vec![0u32; 1800 * 1012];
                let t = std::time::Instant::now();
                for _ in 0..30 { for fr in &frames { super::to_rgb_slow(core::hint::black_box(fr), 1800, 1012, &mut slow); core::hint::black_box(&slow); } }
                let b = t.elapsed().as_secs_f64() * 1000.0 / 120.0;
                std::println!("RGB 1800x1012: {a:.2} ms (antes {b:.2} ms)");
            }
        }
    }
}

#[cfg(test)]
mod dbg {
    #[test]
    #[ignore]
    fn dump() {
        let name = std::env::var("VIDDUMP").unwrap();
        let f = std::fs::read(&name).unwrap();
        let mut src = crate::Mem(&f);
        let (_, mut st) = super::open(&mut src).unwrap();
        let mut out = std::vec::Vec::new();
        let mut n = 0;
        while let Some((t, fr)) = st.next_frame(&mut src) { out.extend_from_slice(&fr.y); out.extend_from_slice(&fr.u); out.extend_from_slice(&fr.v); std::println!("{n} t={t:.3} {}x{} y={} u={} err={} y0={:?}", fr.width, fr.height, fr.y.len(), fr.u.len(), st.errors, &fr.y[1000..1006]); st.recycle(fr); n += 1; if n == 3 && std::env::var("VIDALL").is_err() { break; } }
        std::println!("total {n} quadros, {} erros", st.errors);
        std::fs::write("/tmp/ours.yuv", &out).unwrap();
    }

    #[test]
    fn c3124_ready_queue_shows_the_newest_due_frame_recycles_late_ones_and_is_bounded() {
        use crate::video::{ReadyQueue, READY_MAX};
        let mut q: ReadyQueue<u32> = ReadyQueue::new();
        let mut recycled = alloc::vec::Vec::new();
        assert!(q.take_due(1.0, |f| recycled.push(f)).is_none());
        for (i, pts) in [0.0f64, 0.033, 0.066].iter().enumerate() { assert!(q.wants_more()); q.push(*pts, i as u32); }
        assert!(!q.wants_more(), "teto fixo de {READY_MAX}");
        assert!(q.take_due(-0.5, |f| recycled.push(f)).is_none(), "nada na hora ainda");
        // a interface atrasou 70 ms: mostra o mais novo vencido, devolve os dois que passaram da hora
        assert_eq!(q.take_due(0.07, |f| recycled.push(f)), Some((0.066, 2)));
        assert_eq!(recycled, [0, 1]);
        assert!(q.is_empty() && q.wants_more());
        // fora de ordem (quadros B) entra no lugar certo
        q.push(0.2, 20); q.push(0.1, 10);
        assert_eq!(q.take_due(0.15, |f| recycled.push(f)), Some((0.1, 10)));
        q.clear(|f| recycled.push(f));
        assert_eq!(recycled.last(), Some(&20));
        assert!(q.is_empty());
    }
}
