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
//!
//! Em todos: quadros em **ordem de exibição** com o tempo em segundos, seek pelo quadro-chave anterior (decodificador
//! novo, descarta até o alvo) e conversão YUV 4:2:0 (BT.601, faixa limitada) para RGB já no tamanho da tela.
use crate::mkv;
use crate::mp4::{self, VSample};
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
    let (bytes_per_px_x2, frames) = match m.codec { "AV1" => (6, 12), "VP9" => (3, 12), "VP8" => (3, 6), _ => (3, 12) };
    px * bytes_per_px_x2 / 2 * frames + 8 * 1024 * 1024
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoMeta { pub width: u32, pub height: u32, pub secs: f32, pub fps: f32, pub has_audio: bool, /// "H.264", "VP8", "VP9" ou "AV1".
    pub codec: &'static str, /// "MP4" ou "WebM".
    pub container: &'static str }

enum Codec {
    H264 { dec: H264, sps: Vec<Vec<u8>>, pps: Vec<Vec<u8>>, nal_len: usize, au: Vec<u8> },
    Vp8(Box<vp8_decoder::Decoder>),
    Vp9(Box<rusty_vp9::Vp9Decoder>),
    Av1(Box<filmcraft_av1::Decoder>),
}

/// O que reabrir o decodificador precisa (seek).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { H264, Vp8, Vp9, Av1 }

pub struct VideoStream {
    codec: Codec,
    kind: Kind,
    /// AV1: OBUs de configuração (cabeçalho de sequência) do `av1C`/`CodecPrivate`, dados a cada decodificador novo.
    av1_config: Vec<u8>,
    samples: Vec<VSample>,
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
    }
}

/// AV1: o decodificador precisa do cabeçalho de sequência antes do 1º quadro (o MP4/WebM o guarda no `av1C`).
fn av1_prime(c: &mut Codec, config: &[u8]) {
    if let Codec::Av1(d) = c { if !config.is_empty() { let _ = d.decode(config); } }
}

/// Abre o vídeo de um MP4 (H.264, AV1) ou WebM/Matroska (VP8, VP9, AV1). `None` se não houver faixa de vídeo que eu
/// decodifique (o motivo, para a tela, sai de [`open_why`]).
pub fn open(s: &mut dyn Source) -> Option<(VideoMeta, VideoStream)> { open_why(s).ok() }

/// Como [`open`], mas diz por que não abriu.
/// C3.126: HEVC só toca pela GPU (FerMedia Engine); não há decodificador HEVC por software no Fer.
pub const HEVC: &str = "vídeo HEVC (H.265): só a GPU decodifica (FerMedia Engine); não há HEVC por software no Fer";

pub fn open_why(s: &mut dyn Source) -> Result<(VideoMeta, VideoStream), String> {
    const NOT: &str = "formato de vídeo que eu não decodifico (os que tocam: MP4 com H.264 ou AV1, WebM com VP8, VP9 ou AV1)";
    if let Some(m) = mkv::probe(s) {
        if m.video().is_some_and(|t| t.codec == "V_MPEGH/ISO/HEVC") { return Err(HEVC.into()); }
        return open_mkv(s, m).ok_or_else(|| NOT.into()).and_then(size_ok);
    }
    let track = mp4::open_video(s).ok_or_else(|| String::from(NOT))?;
    if !track.hevc.is_empty() { return Err(HEVC.into()); }
    if !track.is_av1 && (track.sps.is_empty() || track.pps.is_empty() || !(1..=4).contains(&track.nal_len)) { return Err(NOT.into()); }
    let secs = track.duration as f32 / track.timescale.max(1) as f32;
    let (kind, name) = if track.is_av1 { (Kind::Av1, "AV1") } else { (Kind::H264, "H.264") };
    let meta = VideoMeta { width: track.width, height: track.height, secs, fps: fps(track.samples.len(), secs), has_audio: track.has_audio, codec: name, container: "MP4" };
    let codec = new_codec(kind, Some((&track.sps, &track.pps, track.nal_len)));
    let mut st = VideoStream::new(codec, kind, track.samples, track.timescale.max(1) as u64, track.start, meta);
    st.av1_config = track.av1;
    size_ok((meta, st)).map(|(m, mut st)| { av1_prime(&mut st.codec, &st.av1_config); (m, st) })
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
    let (kind, name) = match t.codec.as_str() { "V_VP8" => (Kind::Vp8, "VP8"), "V_VP9" => (Kind::Vp9, "VP9"), "V_AV1" => (Kind::Av1, "AV1"), _ => return None };
    let idx = mkv::index(s, t.number)?;
    let samples: Vec<VSample> = idx.frames.iter().filter(|f| f.ts != i64::MIN).map(|f| VSample { off: f.off, len: f.len, pts: f.ts, key: f.key }).collect();
    if samples.is_empty() { return None; }
    let start = samples.iter().map(|x| x.pts).min().unwrap_or(0);
    let last = samples.iter().map(|x| x.pts).max().unwrap_or(0);
    let per = if t.default_duration > 0 { t.default_duration as i64 } else if samples.len() > 1 { (last - start) / (samples.len() as i64 - 1) } else { 40_000_000 };
    let secs = ((last + per - start) as f64 / 1e9) as f32;
    let has_audio = m.audio().is_some_and(|a| a.codec == "A_OPUS" || a.codec == "A_VORBIS");
    let meta = VideoMeta { width: t.width, height: t.height, secs, fps: fps(samples.len(), secs), has_audio, codec: name, container: "WebM" };
    let mut st = VideoStream::new(new_codec(kind, None), kind, samples, 1_000_000_000, start, meta);
    // V_AV1: CodecPrivate = av1C (4 bytes + configOBUs)
    if kind == Kind::Av1 && t.private.len() > 4 && t.private[0] & 0x80 != 0 { st.av1_config = t.private[4..].to_vec(); }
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

impl VideoStream {
    fn new(codec: Codec, kind: Kind, samples: Vec<VSample>, timescale: u64, start: i64, meta: VideoMeta) -> VideoStream {
        VideoStream { codec, kind, fast: false, late_before: i64::MIN, skipped: 0, jumps: 0, av1_config: Vec::new(), samples, timescale, start, next: 0, queue: Vec::new(), skip_before: i64::MIN, raw: Vec::new(), pool: Vec::new(), errors: 0, meta }
    }
    fn secs_of(&self, pts: i64) -> f64 { (pts - self.start) as f64 / self.timescale.max(1) as f64 }
    fn blank(&mut self) -> YuvFrame { self.pool.pop().unwrap_or(YuvFrame { width: 0, height: 0, y: Vec::new(), u: Vec::new(), v: Vec::new() }) }

    /// Decodifica a amostra `i`; os quadros que saem vão para a fila com o tempo de exibição.
    fn decode(&mut self, s: &mut dyn Source, i: usize) {
        let smp = self.samples[i];
        self.raw.resize(smp.len as usize, 0);
        if rd(s, smp.off, &mut self.raw) < smp.len as usize { self.errors += 1; return; }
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
        };
        if !ok { self.errors += 1; }
    }

    /// Decodifica até ter um quadro para entregar. Devolve (segundos, quadro) em ordem de exibição; `None` no fim.
    pub fn next_frame(&mut self, s: &mut dyn Source) -> Option<(f64, YuvFrame)> {
        let depth = if self.kind == Kind::H264 { REORDER } else { 0 };
        loop {
            let at_end = self.next >= self.samples.len();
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
            let pts = self.samples[i].pts;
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
        let take_ready = |this: &mut Self| -> Option<(f64, YuvFrame)> {
            loop {
                if this.queue.len() <= depth && this.next < this.samples.len() { return None; }
                let k = this.queue.iter().enumerate().min_by_key(|(_, q)| q.0).map(|(k, _)| k)?;
                let (pts, frame) = this.queue.swap_remove(k);
                if pts < this.skip_before {
                    this.recycle(frame);
                    continue;
                }
                return Some((this.secs_of(pts), frame));
            }
        };

        if let Some(frame) = take_ready(self) {
            return (Some(frame), 0, self.next >= self.samples.len() && self.queue.is_empty());
        }
        if self.next >= self.samples.len() {
            return (None, 0, self.queue.is_empty());
        }

        let i = self.next;
        self.next += 1;
        let pts = self.samples[i].pts;
        if (pts < self.late_before || pts < self.skip_before) && self.disposable(s, i) {
            self.skipped += 1;
            return (None, 0, false);
        }
        let t0 = now_ms();
        self.decode(s, i);
        let decode_ms = now_ms().saturating_sub(t0);
        let frame = take_ready(self);
        let finished = self.next >= self.samples.len() && self.queue.is_empty() && frame.is_none();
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
        let smp = self.samples[i];
        let Codec::H264 { nal_len, .. } = &self.codec else { return false };
        let nl = *nal_len;
        if smp.key || nl == 0 || nl > 4 { return false; }
        let (mut o, end, mut slice) = (smp.off, smp.off + smp.len as u64, false);
        let mut h = [0u8; 5];
        while o + nl as u64 + 1 <= end {
            if rd(s, o, &mut h[..nl + 1]) < nl + 1 { return false; }
            let l = h[..nl].iter().fold(0u64, |a, &b| (a << 8) | b as u64);
            let (kind, ref_idc) = (h[nl] & 0x1f, (h[nl] >> 5) & 3);
            if l == 0 { return false; }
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
        // amostras em ordem de decodificação: o tempo cresce (fora a pequena troca dos B-frames), então para 1 s depois
        let stop = want + self.timescale as i64;
        let Some(k) = (self.next..self.samples.len()).take_while(|&i| self.samples[i].pts <= stop)
            .filter(|&i| self.samples[i].key && self.samples[i].pts <= want).last() else { return false };
        let h = match &self.codec { Codec::H264 { sps, pps, nal_len, .. } => Some((sps.clone(), pps.clone(), *nal_len)), _ => None };
        self.codec = new_codec(self.kind, h.as_ref().map(|(a, b, n)| (&a[..], &b[..], *n)));
        av1_prime(&mut self.codec, &self.av1_config);
        if self.fast { self.set_fast(true); }
        let q = core::mem::take(&mut self.queue);
        for (_, f) in q { self.recycle(f); }
        // quadros mostrados antes do quadro-chave (B-frames abertos) ficariam sem referência: só a partir dele
        self.skip_before = self.samples[k].pts;
        self.next = k;
        self.jumps += 1;
        true
    }

    /// Vai para `secs`: recomeça no quadro-chave anterior (decodificador novo) e descarta os quadros antes do alvo.
    pub fn seek(&mut self, secs: f32) {
        // cai no quadro que está na tela no instante pedido (o último com tempo <= alvo), com 1 ms de folga: o `f32` de
        // 1,2 s é 1,2000000477 s
        let want = self.start + (secs.max(0.0) as f64 * self.timescale as f64) as i64 + (self.timescale / 1000) as i64;
        let first = self.samples.iter().map(|x| x.pts).min().unwrap_or(self.start);
        let target = self.samples.iter().map(|x| x.pts).filter(|&p| p <= want).max().unwrap_or(first);
        let k = self.samples.iter().enumerate().filter(|(_, x)| x.key && x.pts <= target).map(|(i, _)| i).last().unwrap_or(0);
        let h = match &self.codec { Codec::H264 { sps, pps, nal_len, .. } => Some((sps.clone(), pps.clone(), *nal_len)), _ => None };
        self.codec = new_codec(self.kind, h.as_ref().map(|(a, b, n)| (&a[..], &b[..], *n)));
        av1_prime(&mut self.codec, &self.av1_config);
        if self.fast { self.set_fast(true); }
        let q = core::mem::take(&mut self.queue);
        for (_, f) in q { self.recycle(f); }
        self.next = k;
        self.skip_before = target;
    }
    /// C3.181: prévia do arraste da barra de progresso: como [`seek`](Self::seek), mas o primeiro quadro entregue é o
    /// quadro-chave antes de `secs` (aparece logo); os seguintes vão chegando até o alvo. Devolve o instante (s) do
    /// quadro-chave.
    pub fn seek_key(&mut self, secs: f32) -> f32 {
        self.seek(secs);
        let kp = self.samples.get(self.next).map_or(self.skip_before, |s| s.pts);
        self.skip_before = kp;
        (kp - self.start) as f32 / self.timescale.max(1) as f32
    }
    /// Modo rápido para quando o decodificador não acompanha o tempo real: no AV1 os quadros que nenhum outro usa de
    /// referência pulam deblocking/CDEF/restauração (o "draft" do decodificador; a diferença quase não se vê e não se
    /// propaga). Devolve `true` se o codec tem esse modo.
    pub fn set_fast(&mut self, on: bool) -> bool {
        match &mut self.codec { Codec::Av1(d) => { d.set_draft(on); self.fast = on; true } _ => false }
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

    #[test]
    fn decodes_every_frame_exactly_like_ffmpeg() {
        // Main com B-frames e áudio (moov no fim), High (CABAC, 8x8, recorte 352x200), Baseline (CAVLC), fragmentado
        for (name, ext, codec) in [("vid_main", "mp4", "H.264"), ("vid_high", "mp4", "H.264"), ("vid_base", "mp4", "H.264"), ("vid_frag", "mp4", "H.264"),
            // WebM: VP8 com alt-ref, VP9 com superquadros, VP9 em tamanho ímpar
            ("vid_vp8", "webm", "VP8"), ("vid_vp9", "webm", "VP9"), ("vid_vp9odd", "webm", "VP9"),
            // AV1: libaom em WebM, SVT-AV1 em MP4 (referência: libdav1d)
            ("vid_av1", "webm", "AV1"), ("vid_av1svt", "mp4", "AV1")] {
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
        for (name, ext) in [("vid_main", "mp4"), ("vid_vp9", "webm"), ("vid_vp8", "webm"), ("vid_av1", "webm"), ("vid_av1svt", "mp4")] {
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
        for name in ["vid_main", "vid_high"] {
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
    #[test]
    fn far_behind_jumps_to_the_next_keyframe() {
        for name in ["vid_main", "vid_av1svt"] {
            let ext = if name == "vid_main" { "mp4" } else { "mp4" };
            let f = file(&std::format!("{name}.{ext}"));
            let want = refs(name);
            let mut src = Mem(&f);
            let (meta, mut st) = open(&mut src).unwrap();
            let keys: Vec<i64> = st.samples.iter().filter(|x| x.key).map(|x| x.pts).collect();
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
        for n in ["vid_vp8.webm", "vid_vp9.webm", "vid_av1.webm", "vid_av1svt.mp4"] {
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
