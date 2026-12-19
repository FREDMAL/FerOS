//! **Áudio de um WebM/Matroska** (`.webm`, `.mkv`, `.mka`): Opus (`A_OPUS`, o do YouTube) ou Vorbis (`A_VORBIS`, o
//! WebM antigo). O contêiner vem de [`crate::mkv`]; os codecs são os mesmos dos arquivos Ogg (`opus1` e o Vorbis do
//! Fer), só alimentados pelos quadros do Matroska em vez das páginas Ogg.
//!
//! Tempo: no Matroska o tempo de cada bloco Opus já conta o *pre-skip* (o 1º bloco é 0); o `CodecDelay` só desloca a
//! apresentação. Então a posição de um pacote, em amostras de 48 kHz, é o tempo do bloco — igual ao granule do Ogg —
//! e o fim exato sai do último bloco menos o `DiscardPadding`.
use crate::mkv::{self, Frame};
use crate::opus::{self, Head, MAX_FRAME, PREROLL};
use crate::vorbis::Vorbis;
use crate::{Meta, Source};
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use opus1::multistream::MultistreamDecoder;
use opus1::SampleRate;

/// C27.6: codecs de áudio em Matroska que o Fer decodifica.
pub fn toca(codec: &str) -> bool { matches!(codec, "A_OPUS" | "A_VORBIS" | "A_AAC" | "A_AC3" | "A_EAC3" | "A_MPEG/L3") }

enum Codec {
    Opus { dec: MultistreamDecoder, head: Head, pcm: Vec<f32>, gain: f32 },
    Vorbis(Box<Vorbis>),
}

pub struct MkvAudio {
    codec: Codec,
    frames: Vec<Frame>,
    /// Posição exata (amostras) do começo da saída de cada quadro, somando as durações (TOC do Opus, tamanhos de
    /// bloco do Vorbis): o tempo dos blocos do Matroska é arredondado ao milissegundo e não serve para um seek exato.
    pos: Vec<u64>,
    next: usize,
    raw: Vec<u8>,
    pending: Vec<i16>,
    pending_at: usize,
    /// Opus: posição (48 kHz, com o pre-skip) do começo do próximo pacote; Vorbis: amostras já produzidas.
    gpos: u64,
    /// Descarta até aqui (pre-skip ou alvo do seek) e para aqui (fim exato; 0 = até acabarem os quadros).
    skip_to: u64,
    end: u64,
    pub rate: u32,
    pub channels: u8,
    pub secs: f32,
    pub errors: u32,
    want_seek: Option<f32>,
    /// C27.7: mistura de cinema (só com mais de 2 canais).
    cinema: crate::cinema::Cinema,
}

fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}

/// Abre a faixa de áudio de um WebM/Matroska. `None` se não for Matroska ou se o áudio não for Opus/Vorbis.
pub fn open(s: &mut dyn Source) -> Option<(Meta, MkvAudio)> {
    let probe = mkv::probe(s)?;
    let t = probe.audio()?.clone();
    let idx = mkv::index(s, t.number)?;
    if idx.frames.is_empty() { return None; }
    let mut m = Meta::default();
    let last = *idx.frames.iter().rev().find(|f| f.ts != i64::MIN)?;
    let mut r = mkv::Rd::new(s);
    let (codec, rate, pos, end, skip_to) = match t.codec.as_str() {
        "A_OPUS" => {
            let head = opus::parse_head(&t.private)?;
            let dec = MultistreamDecoder::new(SampleRate::Hz48000, head.channels, head.streams, head.coupled, &head.mapping).ok()?;
            // posição de cada pacote = soma das durações (TOC) dos anteriores; o fim exato tira o DiscardPadding
            let mut pos = Vec::with_capacity(idx.frames.len() + 1);
            let mut g = 0u64;
            for f in &idx.frames {
                pos.push(g);
                let n = f.len.min(2) as usize;
                g += r.fill(f.off, n).map_or(0, opus::packet_samples);
            }
            pos.push(g);
            let end = g.saturating_sub(ns_to(idx.discard_end as i64, 48000));
            let gain = libm::powf(10.0, head.gain as f32 / (20.0 * 256.0));
            let skip = head.pre_skip;
            m.channels = head.channels.min(2) as u8;
            (Codec::Opus { dec, pcm: vec![0f32; MAX_FRAME * head.channels], head, gain }, 48000u32, pos, end, skip)
        }
        "A_VORBIS" => {
            let [a, b, c] = mkv::xiph_headers(&t.private)?;
            let v = Vorbis::new(a, b, c, &mut m)?;
            let rate = v.rate;
            // saída do pacote j (j >= 1) = bloco(j-1)/4 + bloco(j)/4; o 1º só aquece a sobreposição
            let mut pos = Vec::with_capacity(idx.frames.len() + 1);
            let (mut g, mut prev) = (0u64, 0u64);
            for (j, f) in idx.frames.iter().enumerate() {
                pos.push(g);
                let n = f.len.min(4) as usize;
                let bs = r.fill(f.off, n).and_then(|p| v.packet_blocksize(p)).unwrap_or(0) as u64;
                if j > 0 && bs > 0 && prev > 0 { g += prev / 4 + bs / 4; }
                if bs > 0 { prev = bs; }
            }
            pos.push(g);
            (Codec::Vorbis(Box::new(v)), rate, pos, g, 0)
        }
        _ => return None,
    };
    let _ = last;
    let secs = match &codec {
        Codec::Opus { head, .. } => end.saturating_sub(head.pre_skip) as f32 / 48000.0,
        Codec::Vorbis(_) => end as f32 / rate as f32,
    };
    m.secs = secs;
    m.sample_rate = rate;
    let st = MkvAudio {
        codec, frames: idx.frames, pos, next: 0, raw: Vec::new(), pending: Vec::new(), pending_at: 0, gpos: 0, skip_to, end,
        rate, channels: 2, secs, errors: 0, want_seek: None, cinema: crate::cinema::Cinema::nova(),
    };
    Some((m, st))
}

fn ns_to(ns: i64, rate: u32) -> u64 { (ns.max(0) as u128 * rate as u128 / 1_000_000_000) as u64 }

impl MkvAudio {
    pub fn codec_name(&self) -> &'static str { match self.codec { Codec::Opus { .. } => "Opus", Codec::Vorbis(_) => "Vorbis" } }

    /// Decodifica o próximo quadro para `pending`. `false` = acabou.
    fn next_packet(&mut self, s: &mut dyn Source) -> bool {
        loop {
            if self.next >= self.frames.len() { return false; }
            if self.end > 0 && self.gpos >= self.end { return false; }
            let f = self.frames[self.next];
            self.next += 1;
            self.raw.resize(f.len as usize, 0);
            if rd(s, f.off, &mut self.raw) < f.len as usize { self.errors += 1; continue; }
            self.pending.clear();
            self.pending_at = 0;
            let (wl, wr);
            let start = self.gpos;
            match &mut self.codec {
                Codec::Opus { dec, head, pcm, gain } => {
                    let ch = head.channels;
                    let n = match dec.decode(&self.raw, MAX_FRAME, &mut pcm[..MAX_FRAME * ch]) { Ok(n) => n as u64, Err(_) => { self.errors += 1; continue; } };
                    self.gpos += n;
                    let from = self.skip_to.max(start).min(self.gpos);
                    let to = if self.end > 0 { self.gpos.min(self.end) } else { self.gpos };
                    (wl, wr) = crate::cinema::pesos(ch);
                    for i in (from - start) as usize..to.max(from).saturating_sub(start) as usize {
                        let fr = &pcm[i * ch..i * ch + ch];
                        let (l, r) = mix(fr.len(), |c| fr[c], &wl, &wr);
                        let (l, r) = if ch > 2 { self.cinema.sai(l * *gain, r * *gain) } else { (opus::to16(l * *gain), opus::to16(r * *gain)) };
                        self.pending.push(l);
                        self.pending.push(r);
                    }
                }
                Codec::Vorbis(v) => {
                    if v.decode(&self.raw).is_err() { self.errors += 1; continue; }
                    let n = v.out_len as u64;
                    self.gpos += n;
                    let from = self.skip_to.max(start).min(self.gpos);
                    let to = if self.end > 0 { self.gpos.min(self.end) } else { self.gpos };
                    let ch = v.channels;
                    (wl, wr) = crate::cinema::pesos(ch);
                    let o = &v.out;
                    for i in (from - start) as usize..to.max(from).saturating_sub(start) as usize {
                        let (l, r) = mix(ch, |c| o[c][i], &wl, &wr);
                        let (l, r) = if ch > 2 { self.cinema.sai(l, r) } else { (opus::to16(l), opus::to16(r)) };
                        self.pending.push(l);
                        self.pending.push(r);
                    }
                }
            }
            if !self.pending.is_empty() { return true; }
        }
    }

    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        if let Some(t) = self.want_seek.take() { self.seek(t); }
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

    /// Vai para `secs`: recomeça num bloco antes do alvo (Opus: com os 80 ms de pré-rolagem; Vorbis: dois blocos longos,
    /// o 1º só aquece a sobreposição) e descarta até a amostra.
    pub fn seek(&mut self, secs: f32) {
        self.pending.clear();
        self.pending_at = 0;
        let rate = self.rate;
        let (target, back) = match &mut self.codec {
            Codec::Opus { dec, head, .. } => { dec.reset_state(); (head.pre_skip + (secs.max(0.0) as f64 * 48000.0) as u64, PREROLL) }
            Codec::Vorbis(v) => { v.reset(); ((secs.max(0.0) as f64 * rate as f64) as u64, v.bs[1] as u64 * 2) }
        };
        let want = target.saturating_sub(back);
        // Opus: último pacote que começa até `want`. Vorbis: o 1º pacote depois do reset só aquece a sobreposição e a
        // saída começa no seguinte, então o seguinte é que precisa começar até `want` (k = 0: do começo do arquivo).
        let n = self.frames.len();
        let (k, g) = match self.codec {
            Codec::Opus { .. } => { let k = self.pos[..n].partition_point(|&p| p <= want).saturating_sub(1); (k, self.pos[k]) }
            Codec::Vorbis(_) => match self.pos[1..=n].partition_point(|&p| p <= want).saturating_sub(1) { 0 => (0, 0), k => (k, self.pos[k + 1]) },
        };
        self.next = k;
        self.gpos = g;
        self.skip_to = target;
    }

    fn fresh(&self) -> Option<MkvAudio> {
        let codec = match &self.codec {
            Codec::Opus { head, gain, .. } => Codec::Opus {
                dec: MultistreamDecoder::new(SampleRate::Hz48000, head.channels, head.streams, head.coupled, &head.mapping).ok()?,
                pcm: vec![0f32; MAX_FRAME * head.channels], head: head.clone(), gain: *gain,
            },
            Codec::Vorbis(v) => Codec::Vorbis(Box::new(v.clone_tables())),
        };
        Some(MkvAudio { codec, frames: self.frames.clone(), pos: self.pos.clone(), next: 0, raw: Vec::new(), pending: Vec::new(), pending_at: 0, gpos: 0, skip_to: 0, end: self.end, rate: self.rate, channels: 2, secs: self.secs, errors: 0, want_seek: None, cinema: crate::cinema::Cinema::nova() })
    }
}

pub(crate) fn mix(ch: usize, at: impl Fn(usize) -> f32, wl: &[f32; 8], wr: &[f32; 8]) -> (f32, f32) {
    match ch {
        1 => (at(0), at(0)),
        2 => (at(0), at(1)),
        _ => {
            let (mut l, mut r) = (0f32, 0f32);
            for c in 0..ch.min(8) { l += at(c) * wl[c]; r += at(c) * wr[c]; }
            (l, r)
        }
    }
}

fn peak_of(t: &mut MkvAudio, s: &mut dyn Source, secs: f32) -> u8 {
    t.seek(secs);
    let mut pcm = Vec::new();
    t.read(s, &mut pcm, 2400);
    let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
}
pub fn peak_at(s: &mut dyn Source, st: &MkvAudio, i: usize, n: usize) -> u8 {
    let Some(mut t) = st.fresh() else { return 0 };
    peak_of(&mut t, s, st.secs * i as f32 / n.max(1) as f32)
}
pub fn peaks(s: &mut dyn Source, st: &MkvAudio, n: usize) -> Vec<u8> {
    let Some(mut t) = st.fresh() else { return vec![0; n] };
    (0..n).map(|i| peak_of(&mut t, s, st.secs * i as f32 / n.max(1) as f32)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;
    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn as_i16(b: &[u8]) -> Vec<i16> { b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() }
    fn decode_all(f: &[u8]) -> (Meta, Vec<i16>, MkvAudio) {
        let mut src = Mem(f);
        let (m, mut st) = open(&mut src).expect("abre");
        let mut out = Vec::new();
        while st.read(&mut src, &mut out, 4096) > 0 {}
        (m, out, st)
    }
    fn snr(a: &[i16], b: &[i16]) -> f64 {
        let n = a.len().min(b.len());
        let sig: f64 = b[..n].iter().map(|&v| (v as f64).powi(2)).sum();
        let err: f64 = a[..n].iter().zip(&b[..n]).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum();
        10.0 * (sig / err.max(1e-9)).log10()
    }

    /// Mesmo PCM que o ffmpeg (libopus / vorbis) tira do mesmo WebM, em estéreo s16.
    #[test]
    fn webm_opus_and_vorbis_match_ffmpeg() {
        for (name, codec) in [("vid_vp9.webm", "Opus"), ("vid_vp8.webm", "Vorbis"), ("vid_av1.webm", "Opus")] {
            let f = file(name);
            let want = as_i16(&file(&std::format!("{name}.s16")));
            let (m, got, st) = decode_all(&f);
            assert_eq!(st.codec_name(), codec);
            assert_eq!(st.errors, 0, "{name}");
            let s = snr(&got, &want);
            if std::env::var("MKADBG").is_ok() { let best = (-2000i64..2000).step_by(1).map(|d| { let (a, b) = if d >= 0 { (&got[(d as usize * 2).min(got.len())..], &want[..]) } else { (&got[..], &want[((-d) as usize * 2).min(want.len())..]) }; (snr(a, b) as i64, d) }).max().unwrap(); std::println!("{name}: melhor deslocamento {best:?}"); }
            std::println!("{name}: {} amostras (ffmpeg {}), SNR {s:.1} dB, {:.3} s", got.len() / 2, want.len() / 2, m.secs);
            assert!(s > 90.0, "{name}: SNR {s:.1} dB");
            assert_eq!(got.len(), want.len(), "{name}: começo e fim exatos (pre-skip, DiscardPadding)");
            assert!((m.secs - 2.0).abs() < 0.05, "{name}: {}", m.secs);
        }
    }
    #[test]
    fn seek_lands_near_the_target() {
        for name in ["vid_vp9.webm", "vid_vp8.webm"] {
        let f = file(name);
        let want = as_i16(&file(&std::format!("{name}.s16")));
        let mut src = Mem(&f);
        let (_, mut st) = open(&mut src).unwrap();
        for t in [1.0f32, 0.3, 1.7, 0.0] {
            st.seek(t);
            let mut out = Vec::new();
            st.read(&mut src, &mut out, 4800);
            let at = (t * 48000.0) as usize * 2;
            let s = snr(&out, &want[at..at + out.len()]);
            // amostra certa (um deslocamento daria SNR negativo); o resto é a convergência do decodificador depois da pré-rolagem
            assert!(s > 30.0, "{name} t={t}: SNR {s:.1} dB");
        }
        let p = peaks(&mut src, &st, 8);
        assert!(p.iter().all(|&x| x > 50), "{p:?}");
        }
    }
    #[test]
    fn no_audio_or_not_webm() {
        assert!(open(&mut Mem(&file("vid_vp9odd.webm"))).is_none());
        assert!(open(&mut Mem(&file("vid_main.mp4"))).is_none());
        let f = file("vid_vp9.webm");
        let mut bad = f.clone();
        for i in (500..bad.len()).step_by(61) { bad[i] ^= 0x3C; }
        if let Some((_, mut st)) = open(&mut Mem(&bad)) { let mut o = Vec::new(); let mut src = Mem(&bad); while st.read(&mut src, &mut o, 4096) > 0 {} }
    }
}
