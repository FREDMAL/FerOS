//! MP3 em fluxo para o app Música: tags **ID3v2/ID3v1**, duracao (cabecalho Xing/Info ou taxa de bits), **busca por tempo** (tabela
//! do Xing ou proporcao), **formas de onda** e decodificacao quadro a quadro com `nanomp3` (porte seguro do minimp3, so leitura de uma
//! janela de 16 KiB por vez). A fonte de bytes e um trait, entao serve para o pendrive, a RAM e os testes. `no_std` (usa `alloc`).
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod wavs;
pub mod flac;
pub mod ogg;
pub mod vorbis;
pub mod opus;
pub mod aac;
mod aac_tables;
pub mod mp4;
pub mod mkv;
pub mod amostras;
pub mod mka;
pub mod filme;
pub mod cinema;
pub mod video;
pub mod yuvplane;
pub mod diag;
use alloc::{string::String, vec, vec::Vec};
use nanomp3::{DecodeError, Decoder, MAX_SAMPLES_PER_FRAME};

/// De onde vem os bytes do arquivo (a GUI implementa para arquivos do kernel e de pendrives).
pub trait Source {
    fn len(&self) -> u64;
    /// Le ate `buf.len()` bytes a partir de `off`; devolve quantos leu (0 = fim).
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()>;
}

/// Fonte sobre bytes em memoria (testes e arquivos pequenos).
pub struct Mem<'a>(pub &'a [u8]);
impl Source for Mem<'_> {
    fn len(&self) -> u64 { self.0.len() as u64 }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let o = (off as usize).min(self.0.len());
        let n = buf.len().min(self.0.len() - o);
        buf[..n].copy_from_slice(&self.0[o..o + n]);
        Ok(n)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track: u32,
    pub secs: f32,
    pub sample_rate: u32,
    pub channels: u8,
    pub bitrate_kbps: u32,
}

const WINDOW: usize = 16 * 1024;

fn read_exact_at(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> bool {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => return false, Ok(n) => got += n }
    }
    true
}

// ───────────────────────── tags ─────────────────────────

fn latin1(b: &[u8]) -> String { b.iter().map(|&c| c as char).collect() }

fn utf16(b: &[u8], mut be: bool) -> String {
    let mut b = b;
    if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE { be = false; b = &b[2..]; } else if b.len() >= 2 && b[0] == 0xFE && b[1] == 0xFF { be = true; b = &b[2..]; }
    let u: Vec<u16> = b.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
    char::decode_utf16(u.into_iter()).map(|r| r.unwrap_or('?')).collect()
}

/// Texto de um quadro ID3v2 (primeiro byte = codificacao). Devolve so o primeiro valor, sem nulos nem espacos nas pontas.
fn id3_text(d: &[u8]) -> String {
    let Some((&enc, body)) = d.split_first() else { return String::new() };
    let s = match enc {
        0 => latin1(body.split(|&c| c == 0).next().unwrap_or(&[])),
        1 | 2 => {
            // UTF-16: o primeiro valor termina no primeiro 00 00 alinhado
            let mut end = body.len();
            let mut i = 0;
            while i + 1 < body.len() { if body[i] == 0 && body[i + 1] == 0 && i >= 2 { end = i; break; } i += 2; }
            utf16(&body[..end], enc == 2)
        }
        _ => String::from_utf8_lossy(body.split(|&c| c == 0).next().unwrap_or(&[])).into_owned(),
    };
    s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).into()
}

fn syncsafe(b: &[u8]) -> usize { b.iter().fold(0usize, |a, &x| (a << 7) | (x & 0x7F) as usize) }

/// Le o ID3v2 do inicio (se houver) e devolve onde o audio comeca.
fn read_id3v2(s: &mut dyn Source, m: &mut Meta) -> u64 {
    let mut h = [0u8; 10];
    if !read_exact_at(s, 0, &mut h) || &h[0..3] != b"ID3" || h[5] & 0x0F != 0 || h[6..10].iter().any(|&b| b & 0x80 != 0) { return 0; }
    let ver = h[3];
    let size = syncsafe(&h[6..10]);
    let total = 10 + size + if h[5] & 0x10 != 0 { 10 } else { 0 };
    let mut pos = 10usize;
    if h[5] & 0x40 != 0 {
        // cabecalho estendido
        let mut e = [0u8; 4];
        if read_exact_at(s, 10, &mut e) { pos += if ver == 4 { syncsafe(&e) } else { u32::from_be_bytes(e) as usize + 4 }; }
    }
    let end = 10 + size;
    while pos + if ver == 2 { 6 } else { 10 } <= end {
        let mut fh = [0u8; 10];
        let hl = if ver == 2 { 6 } else { 10 };
        if !read_exact_at(s, pos as u64, &mut fh[..hl]) || fh[0] == 0 { break; }
        let (id, fsize) = if ver == 2 { (&fh[0..3], (fh[3] as usize) << 16 | (fh[4] as usize) << 8 | fh[5] as usize) } else { (&fh[0..4], if ver == 4 { syncsafe(&fh[4..8]) } else { u32::from_be_bytes([fh[4], fh[5], fh[6], fh[7]]) as usize }) };
        if fsize == 0 || pos + hl + fsize > end { break; }
        let field = match id { b"TIT2" | b"TT2" => Some(0), b"TPE1" | b"TP1" => Some(1), b"TALB" | b"TAL" => Some(2), b"TRCK" | b"TRK" => Some(3), _ => None };
        if let Some(f) = field {
            let mut d = vec![0u8; fsize.min(512)];
            if read_exact_at(s, (pos + hl) as u64, &mut d) {
                let t = id3_text(&d);
                match f { 0 => m.title = t, 1 => m.artist = t, 2 => m.album = t, _ => m.track = t.split('/').next().and_then(|x| x.trim().parse().ok()).unwrap_or(0) }
            }
        }
        pos += hl + fsize;
    }
    total as u64
}

fn read_id3v1(s: &mut dyn Source, m: &mut Meta) {
    let len = s.len();
    if len < 128 { return; }
    let mut t = [0u8; 128];
    if !read_exact_at(s, len - 128, &mut t) || &t[0..3] != b"TAG" { return; }
    let f = |a: usize, b: usize| -> String { latin1(&t[a..b]).trim_matches(|c: char| c == '\0' || c.is_whitespace()).into() };
    if m.title.is_empty() { m.title = f(3, 33); }
    if m.artist.is_empty() { m.artist = f(33, 63); }
    if m.album.is_empty() { m.album = f(63, 93); }
}

// ───────────────────────── quadros e Xing ─────────────────────────

struct First { off: u64, size: usize, layer: u8, rate: u32, ch: u8, kbps: u32, spf: u32, vbr: Option<Xing> }
struct Xing { frames: Option<u32>, bytes: Option<u32>, toc: Option<[u8; 100]>, vbr: bool }

fn parse_xing(f: &[u8]) -> Option<Xing> {
    if f.len() < 40 { return None; }
    let mpeg1 = (f[1] >> 3) & 3 == 3;
    let mono = f[3] >> 6 == 3;
    let side = match (mpeg1, mono) { (true, true) => 17, (true, false) => 32, (false, true) => 9, (false, false) => 17 };
    let off = 4 + if f[1] & 1 == 0 { 2 } else { 0 } + side;
    let t = f.get(off..off + 8)?;
    let vbr = match &t[0..4] { b"Xing" => true, b"Info" => false, _ => return None };
    let flags = t[7];
    let mut p = off + 8;
    let be = |p: usize| -> Option<u32> { Some(u32::from_be_bytes(f.get(p..p + 4)?.try_into().ok()?)) };
    let frames = if flags & 1 != 0 { let v = be(p); p += 4; v } else { None };
    let bytes = if flags & 2 != 0 { let v = be(p); p += 4; v } else { None };
    let toc = if flags & 4 != 0 { f.get(p..p + 100).map(|x| { let mut a = [0u8; 100]; a.copy_from_slice(x); a }) } else { None };
    Some(Xing { frames, bytes, toc, vbr })
}

/// Janela de busca do primeiro quadro e o quanto de lixo/zeros antes dele toleramos (arquivos reais têm preenchimento fora do ID3).
const SCAN_WIN: usize = 32 * 1024;
const SCAN_MAX: u64 = 4 * 1024 * 1024;

fn find_first(s: &mut dyn Source, from: u64) -> Option<First> {
    let mut buf = vec![0u8; SCAN_WIN];
    let mut base = from;
    while base < from + SCAN_MAX && base < s.len() {
        let mut got = 0;
        while got < buf.len() { match s.read_at(base + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n } }
        if got < 4 { return None; }
        let w = &buf[..got];
        if let Some(fr) = nanomp3::frames(w).find(|f| f.layer == 3 || f.layer == 2 || f.layer == 1) {
            let spf = fr.samples as u32;
            return Some(First { off: base + fr.offset as u64, size: fr.data.len(), layer: fr.layer, rate: fr.sample_rate, ch: fr.channels.num(), kbps: fr.bitrate_kbps, spf, vbr: if fr.layer == 3 { parse_xing(fr.data) } else { None } });
        }
        if got < buf.len() { return None; }
        base += (SCAN_WIN - 4096) as u64; // sobrepõe 4 KiB: um quadro não some na emenda das janelas
    }
    None
}

/// Fluxo de decodificacao de um arquivo MP3 (a fonte e passada a cada chamada, o estado fica aqui).
pub struct Stream {
    /// no heap: o decodificador tem ~23 KB e `Stream`/`Audio` são movidos por valor várias vezes (a pilha da GUI é de 256 KiB)
    dec: alloc::boxed::Box<Decoder>,
    buf: Vec<u8>,
    pos: usize,
    buf_off: u64,
    eof: bool,
    /// onde comeca o audio de verdade (depois do quadro Xing, se houver) e onde acaba (antes do ID3v1)
    start: u64,
    end: u64,
    /// onde comeca o quadro Xing (a tabela de busca e relativa a ele)
    tag_off: u64,
    pub rate: u32,
    pub channels: u8,
    kbps: u32,
    xing: Option<Xing>,
    pub secs: f32,
    /// contadores do decodificador (para o visor de diagnóstico)
    pub stats: diag::DecStats,
}

/// Abre o arquivo: tags, duracao e posicao do primeiro quadro de audio. `None` se nao for um MP3 (ou nao achar nenhum quadro).
pub fn open(s: &mut dyn Source) -> Option<(Meta, Stream)> {
    let mut m = Meta::default();
    let st = open_with_meta(s, &mut m)?;
    Some((m, st))
}

/// Como `open`, mas preenche o `Meta` de quem chama (o visor de diagnóstico usa isso).
pub fn open_with_meta(s: &mut dyn Source, m: &mut Meta) -> Option<Stream> {
    let mut mm = core::mem::take(m);
    let r = open_inner(s, &mut mm);
    *m = mm;
    r
}

fn open_inner(s: &mut dyn Source, m: &mut Meta) -> Option<Stream> {
    let from = read_id3v2(s, m);
    read_id3v1(s, m);
    let len = s.len();
    let first = find_first(s, from)?;
    if first.rate == 0 { return None; }
    let mut end = len;
    let mut tail = [0u8; 3];
    if len >= 128 && read_exact_at(s, len - 128, &mut tail) && &tail == b"TAG" { end = len - 128; }
    let (start, secs) = match &first.vbr {
        Some(x) => {
            let secs = match x.frames { Some(n) => n as f32 * first.spf as f32 / first.rate as f32, None => (end.saturating_sub(first.off) * 8) as f32 / (first.kbps.max(1) * 1000) as f32 };
            (first.off + first.size as u64, secs)
        }
        None => (first.off, if first.kbps > 0 { (end.saturating_sub(first.off) * 8) as f32 / (first.kbps * 1000) as f32 } else { 0.0 }),
    };
    m.secs = secs;
    m.sample_rate = first.rate;
    m.channels = first.ch;
    m.bitrate_kbps = first.kbps;
    let st = Stream { dec: alloc::boxed::Box::new(Decoder::new()), buf: Vec::new(), pos: 0, buf_off: start, eof: false, start, end, tag_off: first.off, rate: first.rate, channels: first.ch, kbps: first.kbps, xing: first.vbr, secs, stats: diag::DecStats::default() };
    Some(st)
}

impl Stream {
    fn refill(&mut self, s: &mut dyn Source) {
        if self.eof || self.buf.len() - self.pos >= WINDOW / 2 { return; }
        self.buf.drain(..self.pos);
        self.buf_off += self.pos as u64;
        self.pos = 0;
        let next = self.buf_off + self.buf.len() as u64;
        if next >= self.end { self.eof = true; return; }
        let want = ((self.end - next) as usize).min(WINDOW);
        let old = self.buf.len();
        self.buf.resize(old + want, 0);
        let mut got = 0;
        while got < want {
            match s.read_at(next + got as u64, &mut self.buf[old + got..old + want]) { Ok(0) | Err(_) => { self.eof = true; break; } Ok(n) => got += n }
        }
        self.buf.truncate(old + got);
        if next + got as u64 >= self.end { self.eof = true; }
    }

    /// Byte do arquivo para o instante `secs` (tabela do Xing se houver; senao proporcao).
    fn byte_for(&self, secs: f32) -> u64 {
        let secs = secs.clamp(0.0, (self.secs - 0.05).max(0.0));
        if let Some(Xing { toc: Some(t), bytes, vbr: true, .. }) = &self.xing {
            let total = bytes.map_or(self.end - self.tag_off, |b| b as u64) as f32;
            let pct = if self.secs > 0.0 { secs / self.secs * 100.0 } else { 0.0 };
            let i = (pct as usize).min(99);
            let (a, b) = (t[i] as f32, if i + 1 < 100 { t[i + 1] as f32 } else { 256.0 });
            let frac = (a + (b - a) * (pct - i as f32)) / 256.0;
            return (self.tag_off + (frac * total) as u64).clamp(self.start, self.end);
        }
        let per_sec = if self.kbps > 0 { self.kbps as f32 * 125.0 } else { (self.end - self.start) as f32 / self.secs.max(1.0) };
        (self.start + (secs * per_sec) as u64).clamp(self.start, self.end)
    }

    /// Vai para o instante `secs`: o decodificador recomeca (os 1-2 primeiros quadros saem mudos e sao descartados).
    pub fn seek(&mut self, secs: f32) {
        self.buf.clear();
        self.pos = 0;
        self.buf_off = self.byte_for(secs);
        self.eof = false;
        self.dec = alloc::boxed::Box::new(Decoder::new());
    }

    pub fn ended(&self) -> bool { self.eof && self.pos >= self.buf.len() }

    /// Decodifica ate `want` quadros estereo (L,R intercalados em i16) e ACRESCENTA a `out`. Devolve quantos quadros entregou;
    /// 0 significa fim do arquivo (ou erro de leitura).
    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        let mut pcm = [0i16; MAX_SAMPLES_PER_FRAME];
        let mut produced = 0usize;
        let mut idle = 0;
        self.stats.calls += 1;
        while produced < want {
            self.refill(s);
            if self.pos >= self.buf.len() { if self.eof { self.stats.end_seen = true; } break; }
            let (used, r) = self.dec.decode(&self.buf[self.pos..], &mut pcm);
            let at = self.buf_off + self.pos as u64;
            self.stats.bytes += used as u64;
            self.pos += used.max(1).min(self.buf.len() - self.pos);
            match r {
                Ok(info) if info.samples_produced > 0 => {
                    idle = 0;
                    let n = info.samples_produced;
                    self.stats.frames_ok += 1;
                    self.stats.samples += n as u64;
                    if info.channels.num() == 2 { out.extend_from_slice(&pcm[..n * 2]); } else { for &x in &pcm[..n] { out.push(x); out.push(x); } }
                    produced += n;
                }
                Err(DecodeError::NoFrame) if self.eof => { self.stats.end_seen = true; self.pos = self.buf.len(); break; }
                other => {
                    self.stats.note(&other, at);
                    idle += 1;
                    if idle > 2000 { self.stats.gave_up += 1; break; }
                }
            }
        }
        produced
    }
}

/// Pico (0..255) do ponto `i` de `n` na forma de onda: decodifica ~6 quadros nesse ponto (lê só 8 KiB do arquivo).
pub fn peak_at(s: &mut dyn Source, st: &Stream, i: usize, n: usize) -> u8 {
    let mut pcm = [0i16; MAX_SAMPLES_PER_FRAME];
    let mut buf = vec![0u8; 8 * 1024];
    let at = st.byte_for(st.secs * (i as f32 + 0.5) / n.max(1) as f32);
    let got = { let mut g = 0; while g < buf.len() { match s.read_at(at + g as u64, &mut buf[g..]) { Ok(0) | Err(_) => break, Ok(k) => g += k } } g };
    let mut dec = Decoder::new();
    let (mut pos, mut peak, mut frames) = (0usize, 0i32, 0);
    while pos < got && frames < 6 {
        let (used, r) = dec.decode(&buf[pos..got], &mut pcm);
        pos += used.max(1);
        if let Ok(info) = r {
            if info.samples_produced > 0 {
                frames += 1;
                if frames >= 3 { for &x in &pcm[..info.samples_produced * info.channels.num() as usize] { peak = peak.max((x as i32).abs()); } }
            }
        }
    }
    (libm::sqrtf(peak as f32 / 32768.0) * 255.0).clamp(0.0, 255.0) as u8
}

/// `n` picos (0..255) da forma de onda: decodifica um trecho curto em `n` pontos do arquivo (rapido: nao decodifica a musica toda).
pub fn peaks(s: &mut dyn Source, st: &Stream, n: usize) -> Vec<u8> { (0..n).map(|i| peak_at(s, st, i, n)).collect() }

/// Um arquivo de áudio aberto (MP3, WAV, FLAC, Ogg Vorbis, Ogg Opus, AAC em MP4/ADTS ou Opus/Vorbis em WebM): o que o player precisa, sem se importar com o formato.
pub enum Audio { Mp3(Stream), Wav(wavs::WavStream), Flac(flac::FlacStream), Vorbis(alloc::boxed::Box<vorbis::OggVorbis>), Opus(alloc::boxed::Box<opus::OggOpus>), Aac(alloc::boxed::Box<aac::AacStream>), Mkv(alloc::boxed::Box<mka::MkvAudio>), Filme(alloc::boxed::Box<filme::FilmeAudio>) }
/// Abre pelo conteúdo: RIFF/WAVE = WAV, `fLaC` = FLAC, `OggS` com Vorbis ou Opus = Ogg; `ftyp` = MP4/M4A (AAC); EBML = WebM/Matroska
/// (Opus ou Vorbis); ADTS = AAC cru; senão tenta MP3.
pub fn open_audio(s: &mut dyn Source) -> Option<(Meta, Audio)> {
    if let Some((m, w)) = wavs::open(s) { return Some((m, Audio::Wav(w))); }
    if let Some((m, f)) = flac::open(s) { return Some((m, Audio::Flac(f))); }
    if let Some((m, v)) = vorbis::open(s) { return Some((m, Audio::Vorbis(alloc::boxed::Box::new(v)))); }
    if let Some((m, o)) = opus::open(s) { return Some((m, Audio::Opus(alloc::boxed::Box::new(o)))); }
    if let Some((m, a)) = aac::open_mp4(s) { return Some((m, Audio::Aac(alloc::boxed::Box::new(a)))); }
    if let Some((m, a)) = filme::open_mp4(s).or_else(|| filme::open_mkv(s)) { return Some((m, Audio::Filme(alloc::boxed::Box::new(a)))); } // C27.6
    if let Some((m, a)) = mka::open(s) { return Some((m, Audio::Mkv(alloc::boxed::Box::new(a)))); }
    if let Some((m, a)) = aac::open_adts(s) { return Some((m, Audio::Aac(alloc::boxed::Box::new(a)))); }
    open(s).map(|(m, st)| (m, Audio::Mp3(st)))
}
impl Audio {
    pub fn rate(&self) -> u32 { match self { Audio::Mp3(s) => s.rate, Audio::Wav(w) => w.rate, Audio::Flac(f) => f.rate, Audio::Vorbis(v) => v.rate, Audio::Opus(o) => o.rate, Audio::Aac(a) => a.rate, Audio::Mkv(a) => a.rate, Audio::Filme(a) => a.rate } }
    pub fn channels(&self) -> u8 { match self { Audio::Mp3(s) => s.channels, Audio::Wav(w) => w.channels, Audio::Flac(f) => f.channels, Audio::Vorbis(v) => v.channels, Audio::Opus(o) => o.channels, Audio::Aac(a) => a.channels, Audio::Mkv(a) => a.channels, Audio::Filme(_) => 2 } }
    /// Contadores do decodificador (só MP3).
    pub fn stats(&self) -> Option<&diag::DecStats> { match self { Audio::Mp3(s) => Some(&s.stats), _ => None } }
    pub fn secs(&self) -> f32 { match self { Audio::Mp3(s) => s.secs, Audio::Wav(w) => w.secs, Audio::Flac(f) => f.secs, Audio::Vorbis(v) => v.secs, Audio::Opus(o) => o.secs, Audio::Aac(a) => a.secs, Audio::Mkv(a) => a.secs, Audio::Filme(a) => a.secs } }
    pub fn seek(&mut self, secs: f32) { match self { Audio::Mp3(s) => s.seek(secs), Audio::Wav(w) => w.seek(secs), Audio::Flac(f) => f.request_seek(secs), Audio::Vorbis(v) => v.request_seek(secs), Audio::Opus(o) => o.request_seek(secs), Audio::Aac(a) => a.request_seek(secs), Audio::Mkv(a) => a.request_seek(secs), Audio::Filme(a) => a.request_seek(secs) } }
    pub fn read(&mut self, src: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        match self { Audio::Mp3(s) => s.read(src, out, want), Audio::Wav(w) => w.read(src, out, want), Audio::Flac(f) => f.read(src, out, want), Audio::Vorbis(v) => v.read(src, out, want), Audio::Opus(o) => o.read(src, out, want), Audio::Aac(a) => a.read(src, out, want), Audio::Mkv(a) => a.read(src, out, want), Audio::Filme(a) => a.read(src, out, want) }
    }
    pub fn peaks(&self, src: &mut dyn Source, n: usize) -> Vec<u8> {
        match self { Audio::Mp3(s) => peaks(src, s, n), Audio::Wav(w) => wavs::peaks(src, w, n), Audio::Flac(f) => flac::peaks(src, f, n), Audio::Vorbis(v) => vorbis::peaks(src, v, n), Audio::Opus(o) => opus::peaks(src, o, n), Audio::Aac(a) => aac::peaks(src, a, n), Audio::Mkv(a) => mka::peaks(src, a, n), /* um filme não tem forma de onda: custaria ler o arquivo todo */ Audio::Filme(_) => vec![0; n] }
    }
    /// Um ponto só da forma de onda (para calcular aos poucos, sem travar a tela).
    pub fn peak_at(&self, src: &mut dyn Source, i: usize, n: usize) -> u8 {
        match self { Audio::Mp3(s) => peak_at(src, s, i, n), Audio::Wav(w) => wavs::peak_at(src, w, i, n), Audio::Flac(f) => flac::peak_at(src, f, i, n), Audio::Vorbis(v) => vorbis::peak_at(src, v, i, n), Audio::Opus(o) => opus::peak_at(src, o, i, n), Audio::Aac(a) => aac::peak_at(src, a, i, n), Audio::Mkv(a) => mka::peak_at(src, a, i, n), Audio::Filme(_) => 0 }
    }
    /// Nome curto do formato (para a tela).
    pub fn format(&self) -> &'static str { match self { Audio::Mp3(_) => "MP3", Audio::Wav(_) => "WAV", Audio::Flac(_) => "FLAC", Audio::Vorbis(_) => "Vorbis", Audio::Opus(_) => "Opus", Audio::Aac(_) => "AAC", Audio::Mkv(a) => a.codec_name(), Audio::Filme(a) => a.codec_name() } }
}

#[cfg(test)]
mod tests;
