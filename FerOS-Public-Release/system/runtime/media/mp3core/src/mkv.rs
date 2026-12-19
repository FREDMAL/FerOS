//! Leitor de **WebM / Matroska** (EBML): o contêiner do vídeo do YouTube e da web (`.webm`, `.mkv`).
//!
//! Lê o cabeçalho EBML (DocType `webm` ou `matroska`), `Info` (escala de tempo, duração), `Tracks` (número, tipo,
//! `CodecID`, `CodecPrivate`, tamanho do vídeo, taxa/canais do áudio, `CodecDelay`) e percorre os `Cluster`s montando
//! o índice de quadros de uma faixa: `SimpleBlock` e `BlockGroup`/`Block` (com `ReferenceBlock` = não é quadro-chave e
//! `DiscardPadding` = fim exato do áudio), com os três tipos de *lacing* (Xiph, EBML e fixo). Aceita cluster e
//! segmento de tamanho desconhecido (arquivos gravados ao vivo). Elementos cifrados ou comprimidos (`ContentEncoding`)
//! não são suportados: a faixa é recusada.
//!
//! Só índices são guardados (posição e tamanho de cada quadro no arquivo); os bytes são lidos na hora de decodificar.
use crate::Source;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const EBML: u32 = 0x1A45_DFA3;
const DOCTYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TIMESCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const CODEC_DELAY: u32 = 0x56AA;
const SEEK_PREROLL: u32 = 0x56BB;
const DEFAULT_DURATION: u32 = 0x23_E383;
const FLAG_ENABLED: u32 = 0xB9;
const CONTENT_ENCODINGS: u32 = 0x6D80;
// C27.6: compressão "header stripping" (bytes iguais no começo de toda amostra, guardados uma vez só), índice de saltos
const CONTENT_ENCODING: u32 = 0x6240;
const CONTENT_COMPRESSION: u32 = 0x5034;
const COMP_ALGO: u32 = 0x4254;
const COMP_SETTINGS: u32 = 0x4255;
const CONTENT_ENCRYPTION: u32 = 0x5035;
const FLAG_DEFAULT: u32 = 0x88;
const LANGUAGE: u32 = 0x22_B59C;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POS: u32 = 0x53AC;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;
const CUE_CLUSTER: u32 = 0xF1;
const VIDEO: u32 = 0xE0;
const PIXEL_W: u32 = 0xB0;
const PIXEL_H: u32 = 0xBA;
const AUDIO: u32 = 0xE1;
const SAMPLING: u32 = 0xB5;
const CHANNELS: u32 = 0x9F;
const CLUSTER: u32 = 0x1F43_B675;
const TIMECODE: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const REFERENCE_BLOCK: u32 = 0xFB;
const DISCARD_PADDING: u32 = 0x75A2;
/// Filhos diretos do `Segment`: num cluster de tamanho desconhecido, achar um destes quer dizer que o cluster acabou.
const LEVEL1: [u32; 8] = [CLUSTER, INFO, TRACKS, 0x1C53_BB6B, 0x114D_9B74, 0x1254_C367, 0x1941_A469, 0x1043_A770];

/// Tipos de faixa do Matroska.
pub const KIND_VIDEO: u8 = 1;
pub const KIND_AUDIO: u8 = 2;

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub number: u64,
    pub kind: u8,
    pub codec: String,
    pub private: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rate: f64,
    pub channels: u8,
    /// Atraso do codificador e pré-rolagem (ns), duração padrão de um quadro (ns, 0 = não diz).
    pub codec_delay: u64,
    pub seek_preroll: u64,
    pub default_duration: u64,
    /// Comprimido ou cifrado: não dá para ler.
    pub encoded: bool,
    /// C27.6: bytes cortados do começo de cada quadro ("header stripping" do mkvmerge): vão na frente da amostra.
    pub strip: Vec<u8>,
    /// C27.6: faixa padrão (`FlagDefault`; sem o campo = sim).
    pub default: bool,
    pub language: String,
}

/// Um quadro no arquivo. `ts` em nanossegundos (do bloco; quadros de um *lace* depois do 1º têm `ts = i64::MIN`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame { pub off: u64, pub len: u32, pub ts: i64, pub key: bool }

#[derive(Clone, Debug, Default)]
pub struct Mkv {
    /// Nanossegundos por unidade de tempo do arquivo (padrão 1 ms) e duração em ns (0 = não diz).
    pub scale: u64,
    pub duration: u64,
    pub tracks: Vec<Track>,
    /// Quadros da faixa pedida em [`index`], em ordem de decodificação.
    pub frames: Vec<Frame>,
    /// Bytes a descartar no fim (ns), do `DiscardPadding` do último bloco da faixa.
    pub discard_end: u64,
    /// Fim do último quadro da faixa (ns): o ts do último bloco + a duração padrão, se houver.
    pub last_ts: i64,
}

/// Leitor com janela: o índice lê milhares de cabeçalhos pequenos, e cada `read_at` pode ser uma chamada ao sistema.
pub(crate) struct Rd<'a> { s: &'a mut dyn Source, len: u64, win: Vec<u8>, at: u64, jan: usize }
const WIN: usize = 64 * 1024;
impl<'a> Rd<'a> {
    pub(crate) fn new(s: &'a mut dyn Source) -> Rd<'a> { Rd::nova(s, WIN) }
    /// C27.6: com outra janela (pequena para saltar de cabeçalho em cabeçalho).
    pub(crate) fn nova(s: &'a mut dyn Source, jan: usize) -> Rd<'a> { let len = s.len(); Rd { s, len, win: Vec::new(), at: 0, jan } }
    pub(crate) fn fill(&mut self, off: u64, need: usize) -> Option<&[u8]> {
        if off < self.at || off + need as u64 > self.at + self.win.len() as u64 {
            let n = self.jan.max(need).min((self.len.saturating_sub(off)) as usize);
            self.win.resize(n, 0);
            let mut got = 0;
            while got < n {
                match self.s.read_at(off + got as u64, &mut self.win[got..]) { Ok(0) | Err(_) => break, Ok(k) => got += k }
            }
            self.win.truncate(got);
            self.at = off;
        }
        let o = (off - self.at) as usize;
        self.win.get(o..o + need)
    }
    fn bytes(&mut self, off: u64, n: usize) -> Option<Vec<u8>> {
        if n > 16 << 20 { return None; }
        self.fill(off, n).map(|b| b.to_vec())
    }
    /// Cabeçalho de elemento em `off`: (id, tamanho do conteúdo ou `None` = desconhecido, bytes do cabeçalho).
    fn head(&mut self, off: u64) -> Option<(u32, Option<u64>, u64)> {
        let avail = (self.len.saturating_sub(off)).min(12) as usize;
        let b = self.fill(off, avail)?;
        let (id, il) = vint(b, true)?;
        if il > 4 { return None; }
        let (sz, sl) = vint(b.get(il..)?, false)?;
        let unknown = sz == (1u64 << (7 * sl)) - 1;
        Some((id as u32, if unknown { None } else { Some(sz) }, (il + sl) as u64))
    }
}

/// Inteiro de tamanho variável do EBML. `keep` = mantém o bit marcador (IDs). Devolve (valor, bytes).
fn vint(b: &[u8], keep: bool) -> Option<(u64, usize)> {
    let f = *b.first()?;
    if f == 0 { return None; }
    let n = f.leading_zeros() as usize + 1;
    if n > 8 || b.len() < n { return None; }
    let mut v = if keep { f as u64 } else { (f as u64) & (0xFF >> n) };
    for &x in &b[1..n] { v = (v << 8) | x as u64; }
    Some((v, n))
}
fn uint(b: &[u8]) -> u64 { b.iter().take(8).fold(0u64, |a, &x| (a << 8) | x as u64) }
fn float(b: &[u8]) -> f64 {
    match b.len() {
        4 => f32::from_bits(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) as f64,
        8 => f64::from_bits(u64::from_be_bytes(b.try_into().unwrap_or([0; 8]))),
        _ => 0.0,
    }
}

/// Filhos de um elemento mestre já lido inteiro: (id, conteúdo).
fn children(b: &[u8]) -> Vec<(u32, &[u8])> {
    let mut v = Vec::new();
    let mut o = 0usize;
    while o < b.len() {
        let Some((id, il)) = vint(&b[o..], true) else { break };
        let Some((sz, sl)) = vint(&b[o + il..], false) else { break };
        let st = o + il + sl;
        let end = st.saturating_add(sz as usize).min(b.len());
        v.push((id as u32, &b[st..end]));
        o = end;
    }
    v
}

fn parse_track(b: &[u8]) -> Track {
    let mut t = Track { channels: 1, rate: 8000.0, default: true, ..Default::default() };
    let mut enabled = true;
    for (id, c) in children(b) {
        match id {
            TRACK_NUMBER => t.number = uint(c),
            TRACK_TYPE => t.kind = uint(c) as u8,
            CODEC_ID => t.codec = String::from_utf8_lossy(c).trim_end_matches('\0').into(),
            CODEC_PRIVATE => t.private = c.to_vec(),
            CODEC_DELAY => t.codec_delay = uint(c),
            SEEK_PREROLL => t.seek_preroll = uint(c),
            DEFAULT_DURATION => t.default_duration = uint(c),
            FLAG_ENABLED => enabled = uint(c) != 0,
            CONTENT_ENCODINGS => for (id, c) in children(c) {
                if id != CONTENT_ENCODING { continue; }
                // só o corte de cabeçalho (algoritmo 3) se desfaz; zlib/bz2/lzo e cifra: a faixa não é lida
                let (mut algo, mut dados, mut cifra) = (0u64, Vec::new(), false);
                for (id, c) in children(c) {
                    match id {
                        CONTENT_COMPRESSION => for (id, c) in children(c) { match id { COMP_ALGO => algo = uint(c), COMP_SETTINGS => dados = c.to_vec(), _ => {} } },
                        CONTENT_ENCRYPTION => cifra = true,
                        _ => {}
                    }
                }
                if algo == 3 && !cifra { t.strip = dados; } else { t.encoded = true; }
            },
            FLAG_DEFAULT => t.default = uint(c) != 0,
            LANGUAGE => t.language = String::from_utf8_lossy(c).trim_end_matches('\0').into(),
            VIDEO => for (id, c) in children(c) { match id { PIXEL_W => t.width = uint(c) as u32, PIXEL_H => t.height = uint(c) as u32, _ => {} } },
            AUDIO => for (id, c) in children(c) { match id { SAMPLING => t.rate = float(c), CHANNELS => t.channels = uint(c).clamp(1, 255) as u8, _ => {} } },
            _ => {}
        }
    }
    if !enabled { t.kind = 0; }
    t
}

/// Cabeçalho do bloco em `off` (conteúdo de `SimpleBlock`/`Block` de `len` bytes): número da faixa, tempo relativo,
/// flags e os quadros (posição absoluta, tamanho).
fn block(r: &mut Rd, off: u64, len: u64) -> Option<(u64, i16, u8, Vec<(u64, u32)>)> {
    let hn = len.min(16 + 8 * 255) as usize; // cabeçalho + tamanhos de lacing (no máximo)
    let b = r.bytes(off, hn.min(len as usize))?;
    let (track, tl) = vint(&b, false)?;
    let ts = i16::from_be_bytes([*b.get(tl)?, *b.get(tl + 1)?]);
    let flags = *b.get(tl + 2)?;
    let mut o = tl + 3;
    let lacing = (flags >> 1) & 3;
    if lacing == 0 {
        return Some((track, ts, flags, vec![(off + o as u64, (len - o as u64) as u32)]));
    }
    let n = *b.get(o)? as usize + 1;
    o += 1;
    let mut sizes: Vec<u64> = Vec::with_capacity(n);
    match lacing {
        1 => { // Xiph: cada tamanho em bytes 255 + resto
            for _ in 0..n - 1 {
                let mut s = 0u64;
                loop { let x = *b.get(o)?; o += 1; s += x as u64; if x != 255 { break; } }
                sizes.push(s);
            }
        }
        3 => { // EBML: o 1º em vint, os outros como diferença (vint com sinal)
            let (first, l) = vint(b.get(o..)?, false)?;
            o += l;
            sizes.push(first);
            let mut prev = first as i64;
            for _ in 1..n - 1 {
                let (raw, l) = vint(b.get(o..)?, false)?;
                o += l;
                let bias = (1i64 << (7 * l - 1)) - 1;
                prev += raw as i64 - bias;
                if prev < 0 { return None; }
                sizes.push(prev as u64);
            }
        }
        _ => { // fixo: todos iguais
            let each = (len - o as u64) / n as u64;
            sizes = vec![each; n - 1];
        }
    }
    let used: u64 = sizes.iter().sum::<u64>() + o as u64;
    if used > len { return None; }
    sizes.push(len - used);
    let mut at = off + o as u64;
    let mut v = Vec::with_capacity(n);
    for s in sizes { v.push((at, s as u32)); at += s; }
    Some((track, ts, flags, v))
}

/// Abre o arquivo e lê só os metadados (`Info` e `Tracks`). `None` se não for EBML Matroska/WebM.
pub fn probe(s: &mut dyn Source) -> Option<Mkv> { scan(s, None) }

/// Lê os metadados e o índice de quadros da faixa `want` (número da faixa). Com `None`, para nos metadados.
pub fn index(s: &mut dyn Source, want: u64) -> Option<Mkv> { scan(s, Some(want)) }

fn scan(s: &mut dyn Source, want: Option<u64>) -> Option<Mkv> {
    let len = s.len();
    let mut r = Rd::new(s);
    let (id, sz, hl) = r.head(0)?;
    if id != EBML { return None; }
    let sz = sz?;
    let hdr = r.bytes(hl, sz.min(256) as usize)?;
    let doc = children(&hdr).into_iter().find(|(i, _)| *i == DOCTYPE).map(|(_, c)| c)?;
    if doc != b"webm" && doc != b"matroska" { return None; }
    let mut off = hl + sz;
    // Segment (pode haver Void antes)
    let seg_end;
    loop {
        let (id, sz, hl) = r.head(off)?;
        if id == SEGMENT { off += hl; seg_end = sz.map_or(len, |z| (off + z).min(len)); break; }
        off += hl + sz?;
        if off >= len { return None; }
    }
    let mut m = Mkv { scale: 1_000_000, last_ts: i64::MIN, ..Default::default() };
    let mut dur_units = 0.0f64;
    let mut have_tracks = false;
    let mut dd = 0u64;
    while off < seg_end {
        let Some((id, sz, hl)) = r.head(off) else { break };
        match id {
            INFO | TRACKS => {
                let Some(z) = sz else { break };
                let b = r.bytes(off + hl, z as usize)?;
                if id == INFO {
                    for (i, c) in children(&b) { match i { TIMESCALE => m.scale = uint(c).max(1), DURATION => dur_units = float(c), _ => {} } }
                } else {
                    m.tracks = children(&b).into_iter().filter(|(i, _)| *i == TRACK_ENTRY).map(|(_, c)| parse_track(c)).collect();
                    have_tracks = true;
                    if let Some(w) = want { dd = m.tracks.iter().find(|t| t.number == w).map_or(0, |t| t.default_duration); }
                }
                off += hl + z;
            }
            CLUSTER => {
                if want.is_none() && have_tracks { break; }
                let Some(w) = want else { off += hl + sz.unwrap_or(0); if sz.is_none() { break; } continue };
                // C27.6: um elemento por vez, pelo mesmo caminho do índice aos poucos
                let (mut p, mut cl) = (off, None);
                let sc = m.scale as i64;
                loop {
                    let q = p;
                    if passo(&mut r, w, sc, seg_end, &mut p, &mut cl, &mut |ts, key, fr, pad| push(&mut m, ts, key, fr, dd, pad)).is_none() { p = seg_end; break; }
                    // fora do cluster: de volta ao laço dos elementos do segmento
                    if cl.is_none() && q != off { break; }
                }
                off = p;
            }
            _ => {
                let Some(z) = sz else { break };
                off += hl + z;
            }
        }
    }
    if !have_tracks { return None; }
    m.duration = (dur_units * m.scale as f64) as u64;
    Some(m)
}

/// C27.6: um passo no segmento a partir de `p`: entra num `Cluster`, ou lê um elemento dele (`quadros(tempo ns, chave,
/// [(posição, tamanho)], descarte ns)` quando é um bloco da faixa `w`). `cl` = (fim do cluster ou `u64::MAX` se o tamanho
/// é desconhecido, tempo dele). `None` = acabou.
#[allow(clippy::type_complexity)]
pub(crate) fn passo(r: &mut Rd, w: u64, escala: i64, seg_fim: u64, p: &mut u64, cl: &mut Option<(u64, i64)>, quadros: &mut dyn FnMut(i64, bool, &[(u64, u32)], u64)) -> Option<()> {
    if *p >= seg_fim { return None; }
    if cl.is_some_and(|(fim, _)| *p >= fim) { *cl = None; return Some(()); }
    let (id, sz, hl) = r.head(*p)?;
    let Some((_, cts)) = cl.as_mut() else {
        if id == CLUSTER { *cl = Some((sz.map_or(u64::MAX, |z| (*p + hl + z).min(seg_fim)), 0)); *p += hl; } else { *p += hl + sz?; }
        return Some(());
    };
    if cl_fim_desconhecido(id) { *cl = None; return Some(()); }
    let z = sz?;
    let body = *p + hl;
    if body + z > r.len { return None; }
    match id {
        TIMECODE => if let Some(b) = r.fill(body, z as usize) { *cts = uint(b) as i64 },
        SIMPLE_BLOCK => {
            let c = *cts;
            if let Some((t, rel, fl, fr)) = block(r, body, z) { if t == w { quadros((c + rel as i64) * escala, fl & 0x80 != 0, &fr, 0); } }
        }
        BLOCK_GROUP => {
            let c = *cts;
            let mut g = body;
            let (mut blk, mut is_ref, mut pad) = (None, false, 0i64);
            while g < body + z {
                let Some((gid, Some(gz), ghl)) = r.head(g) else { break };
                match gid {
                    BLOCK => blk = Some((g + ghl, gz)),
                    REFERENCE_BLOCK => is_ref = true,
                    DISCARD_PADDING => if let Some(b) = r.fill(g + ghl, gz as usize) { let v = uint(b) as i64; let sh = 64 - 8 * gz.min(8) as u32; pad = if sh < 64 { (v << sh) >> sh } else { 0 }; },
                    _ => {}
                }
                g += ghl + gz;
            }
            if let Some((bo, bz)) = blk {
                if let Some((t, rel, _, fr)) = block(r, bo, bz) { if t == w { quadros((c + rel as i64) * escala, !is_ref, &fr, pad.max(0) as u64); } }
            }
        }
        _ => {}
    }
    *p = body + z;
    Some(())
}
/// Filhos do segmento nunca aparecem dentro de um cluster: achar um quer dizer que o cluster (de tamanho desconhecido) acabou.
fn cl_fim_desconhecido(id: u32) -> bool { LEVEL1.contains(&id) }

/// C27.6: o que o índice aos poucos precisa saber do arquivo.
pub(crate) struct Base { pub escala: i64, pub duracao: i64, pub seg_fim: u64, seg_ini: u64, /// O primeiro `Cluster`.
    pub primeiro: u64, cues: Option<u64> }
pub(crate) fn base(s: &mut dyn Source) -> Option<Base> {
    let len = s.len();
    let mut r = Rd::new(s);
    let (id, sz, hl) = r.head(0)?;
    if id != EBML { return None; }
    let mut off = hl + sz?;
    let seg_fim;
    loop {
        let (id, sz, hl) = r.head(off)?;
        if id == SEGMENT { off += hl; seg_fim = sz.map_or(len, |z| (off + z).min(len)); break; }
        off += hl + sz?;
        if off >= len { return None; }
    }
    let mut b = Base { escala: 1_000_000, duracao: 0, seg_fim, seg_ini: off, primeiro: 0, cues: None };
    let mut dur = 0.0f64;
    while off < seg_fim {
        let (id, sz, hl) = r.head(off)?;
        match id {
            CLUSTER => { b.primeiro = off; break; }
            CUES => b.cues = Some(off),
            INFO => for (i, c) in children(&r.bytes(off + hl, sz? as usize)?) { match i { TIMESCALE => b.escala = uint(c).max(1) as i64, DURATION => dur = float(c), _ => {} } },
            SEEK_HEAD => for (i, c) in children(&r.bytes(off + hl, sz? as usize)?) {
                if i != SEEK { continue; }
                let k = children(c);
                let campo = |q: u32| k.iter().find(|x| x.0 == q).map(|x| uint(x.1));
                if campo(SEEK_ID) == Some(CUES as u64) { b.cues = b.cues.or(campo(SEEK_POS).map(|p| b.seg_ini + p)); }
            },
            _ => {}
        }
        off += hl + sz?;
    }
    b.duracao = (dur * b.escala as f64) as i64;
    (b.primeiro > 0).then_some(b)
}
/// Os pontos de salto do arquivo (`Cues`): da faixa pedida; se ela não tem (o áudio quase nunca tem), os de qualquer uma.
pub(crate) fn cues(r: &mut Rd, b: &Base, faixa: u64) -> Vec<(i64, u64)> {
    let ler = |r: &mut Rd| -> Option<Vec<(i64, u64, u64)>> {
        let off = b.cues?;
        let (id, sz, hl) = r.head(off)?;
        if id != CUES { return None; }
        let d = r.bytes(off + hl, sz? as usize)?;
        let mut v = Vec::new();
        for (i, c) in children(&d) {
            if i != CUE_POINT { continue; }
            let k = children(c);
            let Some(t) = k.iter().find(|x| x.0 == CUE_TIME).map(|x| uint(x.1) as i64 * b.escala) else { continue };
            for (_, p) in k.iter().filter(|x| x.0 == CUE_TRACK_POS) {
                let p = children(p);
                let campo = |q: u32| p.iter().find(|x| x.0 == q).map(|x| uint(x.1));
                if let (Some(tr), Some(pos)) = (campo(CUE_TRACK), campo(CUE_CLUSTER)) { let at = b.seg_ini + pos; if at >= b.primeiro && at < b.seg_fim { v.push((t, at, tr)); } }
            }
        }
        Some(v)
    };
    let v = ler(r).unwrap_or_default();
    let da_faixa = v.iter().any(|x| x.2 == faixa);
    let mut o: Vec<(i64, u64)> = v.into_iter().filter(|x| !da_faixa || x.2 == faixa).map(|x| (x.0, x.1)).collect();
    o.sort_unstable();
    o.dedup_by_key(|x| x.1);
    // um índice que aponta para o lugar errado é pior que nenhum: confere o primeiro e o último
    for k in [o.first().copied(), o.last().copied()].into_iter().flatten() { if r.head(k.1).is_none_or(|h| h.0 != CLUSTER) { return Vec::new(); } }
    o
}
/// Sem `Cues`: o começo de cada `Cluster` (um salto de cabeçalho por trecho). `None` se algum não diz o tamanho.
pub(crate) fn clusters(r: &mut Rd, b: &Base) -> Option<Vec<(i64, u64)>> {
    let mut v = Vec::new();
    let mut off = b.primeiro;
    while off < b.seg_fim {
        let Some((id, sz, hl)) = r.head(off) else { break };
        let z = sz?;
        if id == CLUSTER {
            // o tempo é o primeiro campo do cluster (depois de um CRC-32 ou Void, às vezes)
            let mut p = off + hl;
            for _ in 0..4 {
                let Some((cid, Some(cz), chl)) = r.head(p) else { break };
                if cid == TIMECODE { let t = uint(r.fill(p + chl, cz.min(8) as usize)?) as i64; v.push((t * b.escala, off)); break; }
                p += chl + cz;
            }
        }
        off += hl + z;
    }
    v.sort_unstable();
    Some(v)
}

fn push(m: &mut Mkv, ts: i64, key: bool, fr: &[(u64, u32)], dd: u64, pad: u64) {
    for (k, &(off, len)) in fr.iter().enumerate() {
        m.frames.push(Frame { off, len, ts: if k == 0 { ts } else { i64::MIN }, key });
    }
    m.discard_end = pad;
    m.last_ts = m.last_ts.max(ts + dd as i64);
}

impl Mkv {
    pub fn video(&self) -> Option<&Track> { self.tracks.iter().find(|t| t.kind == KIND_VIDEO && !t.encoded) }
    /// C27.6: a faixa de áudio padrão que o Fer decodifica; sem ela, a primeira que ele decodifica; senão a primeira.
    pub fn audio(&self) -> Option<&Track> {
        let v = || self.tracks.iter().filter(|t| t.kind == KIND_AUDIO && !t.encoded);
        v().find(|t| t.default && crate::mka::toca(&t.codec)).or_else(|| v().find(|t| crate::mka::toca(&t.codec))).or_else(|| v().next())
    }
}

/// `CodecPrivate` do Vorbis no Matroska: os três cabeçalhos em lacing Xiph.
pub fn xiph_headers(p: &[u8]) -> Option<[&[u8]; 3]> {
    if *p.first()? != 2 { return None; }
    let mut o = 1;
    let mut l = [0usize; 2];
    for x in &mut l {
        loop { let b = *p.get(o)?; o += 1; *x += b as usize; if b != 255 { break; } }
    }
    let a = p.get(o..o + l[0])?;
    let b = p.get(o + l[0]..o + l[0] + l[1])?;
    let c = p.get(o + l[0] + l[1]..)?;
    Some([a, b, c])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;
    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }

    #[test]
    fn reads_tracks_and_indexes_every_frame() {
        let f = file("vid_vp9.webm");
        let m = probe(&mut Mem(&f)).unwrap();
        let v = m.video().unwrap();
        let a = m.audio().unwrap();
        assert_eq!((v.codec.as_str(), v.width, v.height), ("V_VP9", 320, 240));
        assert_eq!((a.codec.as_str(), a.channels, a.rate as u32), ("A_OPUS", 1, 48000));
        assert!(&a.private[..8] == b"OpusHead" && a.codec_delay > 0);
        assert!((m.duration as f64 / 1e9 - 2.008).abs() < 0.01, "{}", m.duration);
        let vi = index(&mut Mem(&f), v.number).unwrap();
        assert_eq!(vi.frames.len(), 50);
        assert!(vi.frames[0].key && vi.frames[0].ts == 0 && vi.frames[1].ts == 40_000_000 && !vi.frames[1].key);
        let ai = index(&mut Mem(&f), a.number).unwrap();
        assert_eq!(ai.frames.len(), 101);
        // tamanhos batem com o ffprobe (1º e último pacote de áudio)
        assert_eq!((ai.frames[0].len, ai.frames[100].len), (216, 236));
    }
    #[test]
    fn vorbis_private_and_lacing() {
        let f = file("vid_vp8.webm");
        let m = probe(&mut Mem(&f)).unwrap();
        let a = m.audio().unwrap();
        assert_eq!(a.codec, "A_VORBIS");
        let h = xiph_headers(&a.private).unwrap();
        assert!(h[0][0] == 1 && &h[0][1..7] == b"vorbis" && h[1][0] == 3 && h[2][0] == 5);
        assert_eq!(m.video().unwrap().codec, "V_VP8");
    }
    #[test]
    fn ebml_lacing_and_unknown_sizes_and_damage() {
        // lacing EBML com 3 quadros: 10, 13 (+3), 7 (resto)
        // faixa 1, tempo 0, flags lacing EBML, 3 quadros, 1º = 10, diferença +3 (vint com sinal de 1 byte: 3 + 63)
        let mut b = vec![0x81u8, 0x00, 0x00, 0x06, 2, 0x80 | 10, 0x80 | (3 + 63)];
        let hl = b.len();
        b.extend(std::iter::repeat_n(7u8, 10 + 13 + 7));
        let mut src = Mem(&b);
        let mut r = Rd::new(&mut src);
        let (t, _, _, fr) = block(&mut r, 0, b.len() as u64).unwrap();
        assert_eq!(t, 1);
        assert_eq!(fr, vec![(hl as u64, 10), (hl as u64 + 10, 13), (hl as u64 + 23, 7)]);
        // arquivos cortados ou estragados não travam nem entram em pânico
        let f = file("vid_vp9.webm");
        for cut in [0usize, 10, 40, 300, 5000, 40_000] { let _ = index(&mut Mem(&f[..cut]), 1); }
        let mut bad = f.clone();
        for i in (200..bad.len()).step_by(97) { bad[i] ^= 0xA5; }
        let _ = index(&mut Mem(&bad), 1);
        assert!(probe(&mut Mem(&file("vid_main.mp4"))).is_none());
    }
}
