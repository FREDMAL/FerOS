//! **Ogg Opus** (RFC 7845) para o player: cabeçalho `OpusHead` (canais, *pre-skip*, ganho de saída, mapeamento de
//! canais família 0 e 1), tags `OpusTags`, duração pelo granule (relógio de 48 kHz), corte exato do fim, seek com os
//! 80 ms de pré-rolagem que a RFC 7845 pede e mixagem de 3 a 8 canais para estéreo.
//!
//! O codec (RFC 6716: SILK, CELT e híbrido) vem da crate `opus1` — uma tradução para Rust da libopus 1.6.1, a
//! implementação de referência (BSD-3-Clause, como a libopus), sem `std`. Este módulo só faz o contêiner e a ligação
//! com o player. Conferido contra o PCM que a libopus (via ffmpeg) decodifica dos mesmos arquivos.
use crate::ogg::{self, PageHeader, FLAG_CONTINUED};
use crate::{Meta, Source};
use alloc::vec;
use alloc::vec::Vec;
use opus1::multistream::MultistreamDecoder;
use opus1::SampleRate;

/// Pré-rolagem depois de um seek (RFC 7845 §4.6): 80 ms a 48 kHz.
pub(crate) const PREROLL: u64 = 3840;
/// Maior pacote Opus: 120 ms a 48 kHz.
pub(crate) const MAX_FRAME: usize = 5760;

/// Cabeçalho `OpusHead`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head { pub channels: usize, pub pre_skip: u64, pub input_rate: u32, pub gain: i16, pub streams: usize, pub coupled: usize, pub mapping: Vec<u8> }

pub fn parse_head(p: &[u8]) -> Option<Head> {
    if p.len() < 19 || &p[..8] != b"OpusHead" || p[8] >> 4 != 0 { return None; }
    let channels = p[9] as usize;
    let pre_skip = u16::from_le_bytes([p[10], p[11]]) as u64;
    let input_rate = u32::from_le_bytes([p[12], p[13], p[14], p[15]]);
    let gain = i16::from_le_bytes([p[16], p[17]]);
    let family = p[18];
    if channels == 0 { return None; }
    let (streams, coupled, mapping) = match family {
        0 => {
            if channels > 2 { return None; }
            (1, channels - 1, (0..channels as u8).collect())
        }
        1 | 255 => {
            if p.len() < 21 + channels || channels > 8 && family == 1 { return None; }
            let (s, c) = (p[19] as usize, p[20] as usize);
            if s == 0 || c > s || s + c > 255 { return None; }
            (s, c, p[21..21 + channels].to_vec())
        }
        _ => return None,
    };
    Some(Head { channels, pre_skip, input_rate, gain, streams, coupled, mapping })
}

fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}
fn read_page(s: &mut dyn Source, off: u64) -> Option<(PageHeader, Vec<u8>)> {
    let mut hd = [0u8; 27];
    if rd(s, off, &mut hd) < 27 || &hd[..4] != b"OggS" { return None; }
    let nseg = hd[26] as usize;
    let mut segs = vec![0u8; nseg];
    if rd(s, off + 27, &mut segs) < nseg { return None; }
    let total = 27 + nseg + segs.iter().map(|&x| x as usize).sum::<usize>();
    let mut buf = vec![0u8; total];
    if rd(s, off, &mut buf) < total { return None; }
    Some((ogg::page(&buf)?, buf))
}
fn sync(s: &mut dyn Source, mut off: u64, serial: u32, len: u64) -> Option<(u64, PageHeader, Vec<u8>)> {
    let mut buf = vec![0u8; 8192];
    while off < len {
        let n = rd(s, off, &mut buf);
        if n < 4 { return None; }
        let last = off + n as u64 >= len;
        for i in 0..n - 3 {
            if &buf[i..i + 4] == b"OggS" {
                if let Some((h, d)) = read_page(s, off + i as u64) { if h.serial == serial { return Some((off + i as u64, h, d)); } }
            }
        }
        if last { return None; }
        off += (n - 3) as u64;
    }
    None
}

/// Duração (amostras a 48 kHz) de um pacote, pela tabela de conteúdo (TOC); 0 se inválido.
pub(crate) fn packet_samples(p: &[u8]) -> u64 { opus1::packet::nb_samples(p, SampleRate::Hz48000).unwrap_or(0) as u64 }

pub struct OggOpus {
    dec: MultistreamDecoder,
    head: Head,
    serial: u32,
    first: u64,
    len: u64,
    pos: u64,
    queue: Vec<Vec<u8>>,
    partial: Vec<u8>,
    skip_cont: bool,
    pcm: Vec<f32>,
    pending: Vec<i16>,
    pending_at: usize,
    /// Posição (granule, 48 kHz, contando o pre-skip) do começo do próximo pacote decodificado.
    gpos: u64,
    /// Granule final (fim exato) e até onde descartar (pre-skip ou alvo de seek).
    end: u64,
    skip_to: u64,
    gain: f32,
    pub rate: u32,
    pub channels: u8,
    pub secs: f32,
    pub errors: u32,
    want_seek: Option<f32>,
    /// C27.7: mistura de cinema (só com mais de 2 canais).
    cinema: crate::cinema::Cinema,
    done: bool,
}

/// Abre um `.opus`/`.ogg` com Opus (primeiro fluxo lógico Opus do arquivo).
pub fn open(s: &mut dyn Source) -> Option<(Meta, OggOpus)> {
    let len = s.len();
    let (h0, d0) = read_page(s, 0)?;
    if h0.flags & ogg::FLAG_BOS == 0 { return None; }
    let mut pk = ogg::Packets::default();
    pk.push(&d0, &h0);
    let head = parse_head(&pk.out.first()?.0)?;
    let serial = h0.serial;
    let mut off = h0.len as u64;
    while pk.out.len() < 2 {
        let (h, d) = read_page(s, off)?;
        off += h.len as u64;
        if h.serial == serial { pk.push(&d, &h); }
        if off > 4 << 20 { return None; }
    }
    let mut m = Meta::default();
    let tags = &pk.out[1].0;
    if tags.len() >= 8 && &tags[..8] == b"OpusTags" { crate::flac::parse_vorbis_comment(&tags[8..], &mut m); }
    let dec = MultistreamDecoder::new(SampleRate::Hz48000, head.channels, head.streams, head.coupled, &head.mapping).ok()?;
    let mut end = 0u64;
    let mut p = len.saturating_sub(96 * 1024).max(off);
    while let Some((o, h, _)) = sync(s, p, serial, len) {
        if h.granule != u64::MAX { end = end.max(h.granule); }
        p = o + h.len as u64;
    }
    let secs = end.saturating_sub(head.pre_skip) as f32 / 48000.0;
    m.secs = secs;
    m.sample_rate = 48000;
    m.channels = head.channels.min(2) as u8;
    let gain = libm::powf(10.0, head.gain as f32 / (20.0 * 256.0));
    let st = OggOpus {
        dec, serial, first: off, len, pos: off, queue: pk.out.split_off(2).into_iter().map(|x| x.0).collect(), partial: Vec::new(), skip_cont: false,
        pcm: vec![0f32; MAX_FRAME * head.channels], pending: Vec::new(), pending_at: 0, gpos: 0, end, skip_to: head.pre_skip, gain,
        rate: 48000, channels: 2, secs, errors: 0, want_seek: None, cinema: crate::cinema::Cinema::nova(), done: false, head,
    };
    Some((m, st))
}

impl OggOpus {
    /// Lê a próxima página deste fluxo; devolve os pacotes completos e o granule da página. `None` = fim.
    fn next_page(&mut self, s: &mut dyn Source) -> Option<(usize, u64)> {
        let page = match read_page(s, self.pos) {
            Some((h, d)) => Some((self.pos, h, d)),
            None if self.pos + 27 >= self.len => None,
            None => { self.errors += 1; sync(s, self.pos + 1, self.serial, self.len) }
        };
        let (o, h, d) = page?;
        self.pos = o + h.len as u64;
        if h.serial != self.serial { return Some((0, u64::MAX)); }
        if h.flags & FLAG_CONTINUED == 0 { self.partial.clear(); self.skip_cont = false; }
        let segs = &d[27..h.header_len];
        let mut at = h.header_len;
        let mut first = true;
        let before = self.queue.len();
        for &l in segs {
            let chunk = &d[at..at + l as usize];
            at += l as usize;
            if !(first && self.skip_cont) { self.partial.extend_from_slice(chunk); }
            if l < 255 {
                if first && self.skip_cont { self.skip_cont = false; } else { self.queue.push(core::mem::take(&mut self.partial)); }
                first = false;
            }
        }
        Some((self.queue.len() - before, h.granule))
    }

    fn next_packet(&mut self, s: &mut dyn Source) -> bool {
        loop {
            if self.done { return false; }
            if self.queue.is_empty() {
                if self.next_page(s).is_none() { self.done = true; return false; }
                continue;
            }
            let p = self.queue.remove(0);
            let ch = self.head.channels;
            let n = match self.dec.decode(&p, MAX_FRAME, &mut self.pcm[..MAX_FRAME * ch]) {
                Ok(n) => n as u64,
                Err(_) => { self.errors += 1; continue; }
            };
            let start = self.gpos;
            self.gpos += n;
            // [start, gpos) em granule: entrega só o que passa do pre-skip/alvo e não passa do fim
            let from = self.skip_to.max(start).min(self.gpos);
            let to = if self.end > 0 { self.gpos.min(self.end) } else { self.gpos };
            self.pending.clear();
            self.pending_at = 0;
            if to > from {
                let (wl, wr) = crate::cinema::pesos(ch);
                let g = self.gain;
                for i in (from - start) as usize..(to - start) as usize {
                    let f = &self.pcm[i * ch..i * ch + ch];
                    let (l, r) = match ch {
                        1 => (f[0], f[0]),
                        2 => (f[0], f[1]),
                        _ => {
                            let (mut l, mut r) = (0f32, 0f32);
                            for c in 0..ch.min(8) { l += f[c] * wl[c]; r += f[c] * wr[c]; }
                            (l, r)
                        }
                    };
                    let (l, r) = if ch > 2 { self.cinema.sai(l * g, r * g) } else { (to16(l * g), to16(r * g)) };
                    self.pending.push(l);
                    self.pending.push(r);
                }
                return true;
            }
            if self.end > 0 && self.gpos >= self.end { self.done = true; return false; }
        }
    }

    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        if let Some(t) = self.want_seek.take() { self.seek(s, t); }
        let mut got = 0;
        while got < want {
            if self.pending_at >= self.pending.len() && !self.next_packet(s) { break; }
            let avail = (self.pending.len() - self.pending_at) / 2;
            let take = avail.min(want - got);
            out.extend_from_slice(&self.pending[self.pending_at..self.pending_at + take * 2]);
            self.pending_at += take * 2;
            got += take;
        }
        got
    }

    pub fn request_seek(&mut self, secs: f32) { self.want_seek = Some(secs); }

    fn restart(&mut self, pos: u64) {
        self.pos = pos;
        self.queue.clear();
        self.partial.clear();
        self.pending.clear();
        self.pending_at = 0;
        self.dec.reset_state();
        self.done = false;
    }

    /// Vai para `secs`: busca binária pelo granule, recomeça uns 80 ms antes (pré-rolagem: o decodificador converge) e
    /// descarta até a amostra exata.
    pub fn seek(&mut self, s: &mut dyn Source, secs: f32) {
        let target = self.head.pre_skip + (secs.max(0.0) as f64 * 48000.0) as u64;
        let want = target.saturating_sub(PREROLL);
        let mut best: Option<(u64, PageHeader)> = None;
        if want > self.head.pre_skip {
            let (mut lo, mut hi) = (self.first, self.len);
            for _ in 0..32 {
                if hi <= lo + 1 { break; }
                let mid = lo + (hi - lo) / 2;
                match sync(s, mid, self.serial, self.len) {
                    Some((o, h, _)) if h.granule != u64::MAX && h.granule <= want => { best = Some((o, h)); lo = mid; }
                    Some((o, h, _)) if h.granule == u64::MAX => { lo = o + 1; }
                    _ => hi = mid,
                }
            }
        }
        let Some((o, h)) = best else {
            // do começo: o pre-skip já é a pré-rolagem
            self.restart(self.first);
            self.gpos = 0;
            self.skip_to = target;
            return;
        };
        // recomeça NA página escolhida: o granule dela é o fim do último pacote completo nela; voltando pelas durações
        // (cada pacote diz a sua no TOC) sabemos onde começa o primeiro pacote inteiro
        self.restart(o);
        self.skip_cont = true;
        let Some((n, g)) = self.next_page(s) else { self.done = true; return };
        let _ = n;
        let back: u64 = self.queue.iter().map(|p| packet_samples(p)).sum();
        self.gpos = if g != u64::MAX { g.saturating_sub(back) } else { h.granule.saturating_sub(back) };
        self.skip_to = target;
    }

    fn clone_fresh(&self) -> Option<OggOpus> {
        let h = &self.head;
        Some(OggOpus {
            dec: MultistreamDecoder::new(SampleRate::Hz48000, h.channels, h.streams, h.coupled, &h.mapping).ok()?,
            head: h.clone(), serial: self.serial, first: self.first, len: self.len, pos: self.first, queue: Vec::new(), partial: Vec::new(), skip_cont: false,
            pcm: vec![0f32; MAX_FRAME * h.channels], pending: Vec::new(), pending_at: 0, gpos: 0, end: self.end, skip_to: h.pre_skip, gain: self.gain,
            rate: 48000, channels: 2, secs: self.secs, errors: 0, want_seek: None, cinema: crate::cinema::Cinema::nova(), done: false,
        })
    }
}

pub(crate) fn to16(v: f32) -> i16 { libm::roundf(v * 32768.0).clamp(-32768.0, 32767.0) as i16 }

fn peak_of(t: &mut OggOpus, s: &mut dyn Source, secs: f32) -> u8 {
    t.seek(s, secs);
    let mut pcm = Vec::new();
    t.read(s, &mut pcm, 2400);
    let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
}
/// Pico do ponto `i` de `n` da forma de onda.
pub fn peak_at(s: &mut dyn Source, st: &OggOpus, i: usize, n: usize) -> u8 {
    let Some(mut t) = st.clone_fresh() else { return 0 };
    peak_of(&mut t, s, st.secs * i as f32 / n.max(1) as f32)
}
pub fn peaks(s: &mut dyn Source, st: &OggOpus, n: usize) -> Vec<u8> {
    let Some(mut t) = st.clone_fresh() else { return vec![0; n] };
    (0..n).map(|i| peak_of(&mut t, s, st.secs * i as f32 / n.max(1) as f32)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;

    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn as_i16(b: &[u8]) -> Vec<i16> { b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() }
    fn decode_all(f: &[u8]) -> (Meta, Vec<i16>, u32) {
        let mut src = Mem(f);
        let (m, mut st) = open(&mut src).expect("abre");
        let mut out = Vec::new();
        while st.read(&mut src, &mut out, 4096) > 0 {}
        (m, out, st.errors)
    }
    fn snr(a: &[i16], b: &[i16]) -> f64 {
        let sig: f64 = b.iter().map(|&v| (v as f64).powi(2)).sum();
        let err: f64 = a.iter().zip(b).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum();
        10.0 * libm::log10(sig / err.max(1e-9))
    }

    #[test]
    fn head_parsing() {
        let mut h = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00".to_vec();
        assert_eq!(parse_head(&h), Some(Head { channels: 2, pre_skip: 312, input_rate: 48000, gain: 0, streams: 1, coupled: 1, mapping: alloc::vec![0, 1] }));
        h[8] = 0x10; // versão maior desconhecida
        assert_eq!(parse_head(&h), None);
        assert_eq!(parse_head(b"OpusHead\x01\x06\x38\x01\x80\xbb\x00\x00\x00\x00\x00"), None, "família 0 com 6 canais");
        let s51 = b"OpusHead\x01\x06\x38\x01\x80\xbb\x00\x00\x00\x00\x01\x04\x02\x00\x04\x01\x02\x03\x05";
        let h = parse_head(s51).unwrap();
        assert_eq!((h.streams, h.coupled, h.mapping.len()), (4, 2, 6));
    }

    #[test]
    fn decodes_like_libopus() {
        // CELT (música), SILK (voz em banda estreita/larga) e híbrido; referência: libopus via ffmpeg
        for (name, ch) in [("tone", 2), ("opus_silk_nb", 1), ("opus_silk_wb", 1), ("opus_hybrid", 2), ("opus_celt_lowdelay", 2)] {
            let (m, out, errors) = decode_all(&file(&std::format!("{name}.opus")));
            let want = as_i16(&file(&std::format!("{name}_opus.s16")));
            let want: Vec<i16> = if ch == 1 { want.iter().flat_map(|&v| [v, v]).collect() } else { want };
            assert_eq!(errors, 0, "{name}");
            assert_eq!(out.len(), want.len(), "{name}: total de amostras (pre-skip e fim pelo granule)");
            let worst = out.iter().zip(&want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            let s = snr(&out, &want);
            assert!(worst <= 2 && s > 80.0, "{name}: diferença máxima {worst}, SNR {s:.1} dB");
            assert_eq!(m.sample_rate, 48000);
        }
        let (m, _, _) = decode_all(&file("opus_hybrid.opus"));
        assert_eq!((m.title.as_str(), m.artist.as_str()), ("Faixa Opus", "Fer"));
        assert!((m.secs - 3.0).abs() < 0.02, "{}", m.secs);
    }
    #[test]
    fn surround_5_1_is_mixed_down() {
        let (_, out, errors) = decode_all(&file("opus51.opus"));
        let want = crate::cinema::pela_cinema(&as_i16(&file("opus51_cinema.s16"))); // C27.7
        assert_eq!(errors, 0);
        let n = out.len().min(want.len());
        assert!((out.len() as i64 - want.len() as i64).abs() <= 2 * 960, "{} vs {}", out.len(), want.len());
        assert!(snr(&out[..n], &want[..n]) > 40.0, "SNR {:.1}", snr(&out[..n], &want[..n]));
    }
    #[test]
    fn seek_lands_on_the_right_sample() {
        let f = file("opus_hybrid.opus");
        let want = as_i16(&file("opus_hybrid_opus.s16"));
        let mut src = Mem(&f);
        let (_, mut st) = open(&mut src).unwrap();
        for t in [0.0f32, 0.5, 1.37, 2.9, 1.0] {
            st.request_seek(t);
            let mut out = Vec::new();
            assert_eq!(st.read(&mut src, &mut out, 480), 480, "t={t}");
            let at = (t as f64 * 48000.0) as usize * 2;
            // depois da pré-rolagem de 80 ms o decodificador convergiu: quase idêntico ao decodificado do começo
            let s = snr(&out, &want[at..at + 960]);
            assert!(s > 40.0, "t={t}: SNR {s:.1} dB");
        }
        let p = peaks(&mut src, &st, 30);
        assert!(p.iter().all(|&v| v > 20), "{p:?}");
    }
    #[test]
    fn damaged_and_truncated_files_do_not_panic() {
        let f = file("opus_hybrid.opus");
        let mut bad = f.clone();
        let mid = bad.len() / 2;
        for b in &mut bad[mid..mid + 40] { *b ^= 0x5A; }
        let (_, out, errors) = decode_all(&bad);
        assert!(errors > 0 && out.len() > 48000 * 2);
        let (_, out, _) = decode_all(&f[..f.len() * 2 / 3]);
        assert!(out.len() > 48000);
        for cut in [0usize, 10, 27, 40, 100, 500] { let _ = open(&mut Mem(&f[..cut.min(f.len())])); }
        let mut g = f.clone();
        for i in (60..3000).step_by(89) { g[i] ^= 0xFF; }
        if let Some((_, mut st)) = open(&mut Mem(&g)) { let mut o = Vec::new(); let mut src = Mem(&g); while st.read(&mut src, &mut o, 4096) > 0 {} }
    }
    #[test]
    fn music_app_path_through_open_audio() {
        let f = file("opus_hybrid.opus");
        let mut src = Mem(&f);
        let (m, mut a) = crate::open_audio(&mut src).expect("abre pela fachada");
        assert_eq!((a.format(), a.rate(), a.channels()), ("Opus", 48000, 2));
        assert_eq!(m.title, "Faixa Opus");
        a.seek(1.0);
        let mut out = Vec::new();
        assert_eq!(a.read(&mut src, &mut out, 100), 100);
        assert!(a.peak_at(&mut src, 10, 64) > 20);
        // Vorbis continua sendo Vorbis
        let v = file("vorbis_q6.ogg");
        assert_eq!(crate::open_audio(&mut Mem(&v)).unwrap().1.format(), "Vorbis");
    }
}
