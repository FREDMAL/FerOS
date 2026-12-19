//! C27.6: **o som dos filmes**: AAC, AC-3 (Dolby Digital), E-AC-3 (Dolby Digital Plus) e MP3 em Matroska, AC-3/E-AC-3 em
//! MP4, e o Opus/Vorbis dos WebM grandes. O índice cresce conforme o som anda ([`crate::amostras`]), então um filme de 2 GB
//! começa a tocar na hora, sem percorrer o arquivo.
//!
//! Tempo: cada pacote traz o seu (ns no Matroska). A posição conta amostras desde o primeiro quadro de vídeo, que é o zero
//! do player: som que começa depois vira silêncio, som de antes é cortado, e um buraco no meio do arquivo não empurra o
//! resto para fora de sincronia.
use crate::cinema::Cinema;
use crate::amostras::{Amostras, PEQUENO};
use crate::mkv;
use crate::mp4::VSample;
use crate::opus::{self, Head, MAX_FRAME};
use crate::vorbis::Vorbis;
use crate::{aac, mp4, Meta, Source};
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use opus1::{multistream::MultistreamDecoder, SampleRate};

enum Dec {
    Aac(Box<aac::Decoder>),
    Ac3(Box<oxideav_ac3::Decodificador>),
    Mp3(Box<nanomp3::Decoder>),
    Opus { dec: MultistreamDecoder, head: Head, pcm: Vec<f32>, ganho: f32 },
    Vorbis(Box<Vorbis>),
}

pub struct FilmeAudio {
    dec: Dec,
    am: Amostras,
    nome: &'static str,
    /// Tempo (ns) que é o zero do player.
    base: i64,
    proxima: usize,
    raw: Vec<u8>,
    f32s: Vec<f32>,
    pend: Vec<i16>,
    pend_em: usize,
    /// Posição (amostras desde o zero do player) do fim do que já foi decodificado; nada antes de `corta` sai.
    pos: i64,
    corta: i64,
    /// Depois de um salto a posição vem do tempo do próximo pacote.
    acerta: bool,
    pub rate: u32,
    pub secs: f32,
    pub errors: u32,
    quer: Option<f32>,
    /// C27.7: mistura de cinema (só com mais de 2 canais).
    cinema: Cinema,
}

/// Uma folga que não se ouve, mas junta os arredondamentos do contêiner (1 ms por pacote) sem mexer no som.
const FOLGA_MS: i64 = 80;

fn le16(v: f32) -> i16 { opus::to16(v) }

/// Filme em Matroska: o som que o índice inteiro de [`crate::mka`] não abre, ou arquivos grandes demais para ele.
pub fn open_mkv(s: &mut dyn Source) -> Option<(Meta, FilmeAudio)> { open_mkv_em(s, PEQUENO) }
fn open_mkv_em(s: &mut dyn Source, pequeno: u64) -> Option<(Meta, FilmeAudio)> {
    let m = mkv::probe(s)?;
    let t = m.audio()?.clone();
    let mut meta = Meta::default();
    let (dec, nome, mut rate) = match t.codec.as_str() {
        "A_OPUS" | "A_VORBIS" if s.len() <= pequeno => return None,
        "A_AAC" => { let c = aac::parse_asc(&t.private)?; (Dec::Aac(Box::new(aac::Decoder::new(c))), "AAC", c.rate) }
        "A_AC3" => (Dec::Ac3(Box::new(oxideav_ac3::Decodificador::novo())), "AC-3", t.rate as u32),
        "A_EAC3" => (Dec::Ac3(Box::new(oxideav_ac3::Decodificador::novo())), "E-AC-3", t.rate as u32),
        "A_MPEG/L3" => (Dec::Mp3(Box::new(nanomp3::Decoder::new())), "MP3", t.rate as u32),
        "A_OPUS" => {
            let head = opus::parse_head(&t.private)?;
            let dec = MultistreamDecoder::new(SampleRate::Hz48000, head.channels, head.streams, head.coupled, &head.mapping).ok()?;
            let ganho = libm::powf(10.0, head.gain as f32 / (20.0 * 256.0));
            (Dec::Opus { dec, pcm: vec![0f32; MAX_FRAME * head.channels], head, ganho }, "Opus", 48000)
        }
        "A_VORBIS" => { let [a, b, c] = mkv::xiph_headers(&t.private)?; let v = Vorbis::new(a, b, c, &mut meta)?; let r = v.rate; (Dec::Vorbis(Box::new(v)), "Vorbis", r) }
        _ => return None,
    };
    let am = Amostras::do_mkv(s, &t)?;
    if let Dec::Ac3(_) = &dec {
        // a taxa que vale é a do fluxo (a do contêiner às vezes vem errada)
        let mut b = Vec::new();
        if am.le(s, 0, &mut b) { if let Some((r, _, _)) = oxideav_ac3::cabeca(&b) { rate = r; } }
    }
    if rate == 0 { return None; }
    // o zero do player é o primeiro quadro de vídeo (o mesmo de `video::open_mkv`)
    let base = m.video().cloned().and_then(|v| Amostras::do_mkv(s, &v)).map_or_else(|| am.limites(0).0, |v| v.limites(0).0);
    let fim = match &am.aos { Some(a) if a.duracao > 0 => a.duracao, _ => am.v.iter().map(|x| x.pts).filter(|&p| p != i64::MIN).max().unwrap_or(0) - base + 20_000_000 };
    Some(FilmeAudio::pronto(meta, dec, am, nome, base, rate, t.channels, (fim as f64 / 1e9) as f32))
}

/// AC-3 ou E-AC-3 em MP4 (`ac-3`, `ec-3`).
pub fn open_mp4(s: &mut dyn Source) -> Option<(Meta, FilmeAudio)> {
    let t = mp4::open_dolby(s)?;
    let mut b = vec![0u8; 64.min(t.frames.first()?.len as usize)];
    if s.read_at(t.frames.first()?.off, &mut b).ok()? < b.len() { return None; }
    let (rate, n, eac3) = oxideav_ac3::cabeca(&b)?;
    // pacotes de tamanho fixo: o tempo é a conta (em ns, como no Matroska)
    let ns = |i: usize| (i as u64 * n as u64 * 1_000_000_000 / rate as u64) as i64;
    let v: Vec<VSample> = t.frames.iter().enumerate().map(|(i, f)| VSample { off: f.off, len: f.len, pts: ns(i), key: true }).collect();
    let secs = (ns(v.len()) as f64 / 1e9) as f32;
    let base = (t.priming as i128 * 1_000_000_000 / t.timescale.max(1) as i128) as i64;
    Some(FilmeAudio::pronto(t.meta.clone(), Dec::Ac3(Box::new(oxideav_ac3::Decodificador::novo())), Amostras::fixas(v), if eac3 { "E-AC-3" } else { "AC-3" }, base, rate, 2, secs))
}

/// Mistura para estéreo um quadro de `n` canais (`c(k)` = canal `k`) na ordem dada por `ordem`: índices de L, R, C, Ls, Rs
/// (`usize::MAX` = não tem). C27.7: a mistura de cinema (fala inteira, nivelador, joelho); o LFE fica de fora.
fn estereo(c: impl Fn(usize) -> f32, ordem: &[usize; 5], cin: &mut Cinema) -> (i16, i16) {
    let g = |k: usize| if ordem[k] == usize::MAX { 0.0 } else { c(ordem[k]) };
    let (l, r) = crate::cinema::de_51(g(0), g(1), g(2), g(3), g(4));
    cin.sai(l, r)
}
const N: usize = usize::MAX;
/// Disposições do AC-3 (`acmod`): índices de L, R, C, Ls, Rs.
const ACMOD: [[usize; 5]; 8] = [[0, 1, N, N, N], [0, 0, N, N, N], [0, 1, N, N, N], [0, 2, 1, N, N], [0, 1, N, 2, 2], [0, 2, 1, 3, 3], [0, 1, N, 2, 3], [0, 2, 1, 3, 4]];

impl FilmeAudio {
    #[allow(clippy::too_many_arguments)]
    fn pronto(mut meta: Meta, dec: Dec, am: Amostras, nome: &'static str, base: i64, rate: u32, canais: u8, secs: f32) -> (Meta, FilmeAudio) {
        meta.secs = secs;
        meta.sample_rate = rate;
        meta.channels = canais.clamp(1, 2);
        (meta, FilmeAudio { dec, am, nome, base, proxima: 0, raw: Vec::new(), f32s: Vec::new(), pend: Vec::new(), pend_em: 0, pos: 0, corta: 0, acerta: true, rate, secs, errors: 0, quer: None, cinema: Cinema::nova() })
    }
    pub fn codec_name(&self) -> &'static str { self.nome }
    fn amostras_de(&self, ns: i64) -> i64 { (ns as i128 * self.rate as i128 / 1_000_000_000) as i64 }

    /// Um pacote → `pend`. `false` = acabou.
    fn pacote(&mut self, s: &mut dyn Source) -> bool {
        loop {
            self.am.garante(s, self.proxima);
            if self.am.acabou(self.proxima) { return false; }
            let i = self.proxima;
            self.proxima += 1;
            let mut raw = core::mem::take(&mut self.raw);
            let lido = self.am.le(s, i, &mut raw);
            self.pend.clear();
            self.pend_em = 0;
            if lido { if !self.decodifica(&raw) { self.errors += 1; } } else { self.errors += 1; }
            self.raw = raw;
            let n = (self.pend.len() / 2) as i64;
            let ts = self.am.v[i].pts;
            if n == 0 { continue; } // o primeiro pacote de um Vorbis, ou um estragado: o tempo do próximo acerta a posição
            if ts != i64::MIN {
                let quando = self.amostras_de(ts - self.base);
                let dif = quando - self.pos;
                if core::mem::take(&mut self.acerta) { self.pos = quando; }
                else if dif > self.rate as i64 * FOLGA_MS / 1000 {
                    // faltou um pedaço do arquivo (ou o som só começa depois): silêncio no lugar, sem correr na frente da imagem
                    let z = dif.min(self.rate as i64 * 10);
                    let mut com = vec![0i16; z as usize * 2];
                    com.append(&mut self.pend);
                    self.pend = com;
                    self.pos = quando - z;
                } else if dif < -(self.rate as i64 * FOLGA_MS / 1000) { self.pos = quando; }
            }
            let n = (self.pend.len() / 2) as i64;
            let ini = self.pos;
            self.pos += n;
            // o começo do player cai no meio do silêncio antes do som: completa
            if self.primeiro() && self.corta >= 0 && ini > self.corta && ini - self.corta <= self.rate as i64 * 10 {
                let mut com = vec![0i16; (ini - self.corta) as usize * 2];
                com.append(&mut self.pend);
                self.pend = com;
                self.corta = i64::MIN;
                return true;
            }
            if self.pos <= self.corta { continue; }
            if ini < self.corta { self.pend_em = (self.corta - ini) as usize * 2; }
            self.corta = i64::MIN;
            return true;
        }
    }
    /// Ainda não saiu nada desde a abertura ou o salto (o corte está armado).
    fn primeiro(&self) -> bool { self.corta != i64::MIN }

    fn decodifica(&mut self, d: &[u8]) -> bool {
        match &mut self.dec {
            Dec::Aac(a) => {
                let ok = a.decode(d).is_ok();
                if !ok { a.out.iter_mut().for_each(|o| o.fill(0.0)); }
                let o = &a.out;
                // ordem dos elementos do AAC: C, L, R, (Ls, Rs), LFE
                let ordem = [1, 2, 0, if o.len() >= 5 { 3 } else { N }, if o.len() >= 5 { 4 } else { N }];
                for i in 0..o.first().map_or(0, |v| v.len()) {
                    let (l, r) = match o.len() { 1 => (le16(o[0][i]), le16(o[0][i])), 2 => (le16(o[0][i]), le16(o[1][i])), _ => estereo(|k| o[k][i], &ordem, &mut self.cinema) };
                    self.pend.push(l);
                    self.pend.push(r);
                }
                ok
            }
            Dec::Ac3(a) => {
                let Some(b) = a.decodifica(d, &mut self.f32s) else { return false };
                let o = ACMOD[(b.acmod & 7) as usize];
                for q in self.f32s.chunks_exact(b.canais) {
                    let (l, r) = if b.plenos <= 2 { (le16(q[o[0]]), le16(q[o[1]])) } else { estereo(|k| q[k], &o, &mut self.cinema) };
                    self.pend.push(l);
                    self.pend.push(r);
                }
                true
            }
            Dec::Mp3(m) => {
                let mut pcm = [0i16; nanomp3::MAX_SAMPLES_PER_FRAME];
                let (mut p, mut ok) = (0, false);
                while p < d.len() {
                    let (usado, r) = m.decode(&d[p..], &mut pcm);
                    p += usado.max(1);
                    if let Ok(i) = r {
                        if i.samples_produced == 0 { continue; }
                        ok = true;
                        if i.channels.num() == 2 { self.pend.extend_from_slice(&pcm[..i.samples_produced * 2]); } else { for &x in &pcm[..i.samples_produced] { self.pend.push(x); self.pend.push(x); } }
                    }
                }
                ok
            }
            Dec::Opus { dec, head, pcm, ganho } => {
                let ch = head.channels;
                let Ok(n) = dec.decode(d, MAX_FRAME, &mut pcm[..MAX_FRAME * ch]) else { return false };
                let (wl, wr) = crate::cinema::pesos(ch);
                for i in 0..n {
                    let q = &pcm[i * ch..i * ch + ch];
                    let (l, r) = crate::mka::mix(ch, |c| q[c], &wl, &wr);
                    let (l, r) = if ch > 2 { self.cinema.sai(l * *ganho, r * *ganho) } else { (le16(l * *ganho), le16(r * *ganho)) };
                    self.pend.push(l);
                    self.pend.push(r);
                }
                true
            }
            Dec::Vorbis(v) => {
                if v.decode(d).is_err() { return false; }
                let (wl, wr) = crate::cinema::pesos(v.channels);
                for i in 0..v.out_len {
                    let (l, r) = crate::mka::mix(v.channels, |c| v.out[c][i], &wl, &wr);
                    let (l, r) = if v.channels > 2 { self.cinema.sai(l, r) } else { (le16(l), le16(r)) };
                    self.pend.push(l);
                    self.pend.push(r);
                }
                true
            }
        }
    }

    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        if let Some(t) = self.quer.take() { self.vai(s, t); }
        let mut got = 0;
        while got < want {
            if self.pend_em >= self.pend.len() && !self.pacote(s) { break; }
            let take = ((self.pend.len() - self.pend_em) / 2).min(want - got);
            out.extend_from_slice(&self.pend[self.pend_em..self.pend_em + take * 2]);
            self.pend_em += take * 2;
            got += take;
        }
        got
    }
    pub fn request_seek(&mut self, secs: f32) { self.quer = Some(secs); }

    /// Vai para `secs`: recomeça uns pacotes antes (a sobreposição das janelas) e descarta até a amostra.
    fn vai(&mut self, s: &mut dyn Source, secs: f32) {
        self.pend.clear();
        self.pend_em = 0;
        let alvo = self.base + (secs.max(0.0) as f64 * 1e9) as i64;
        let volta = match &mut self.dec {
            Dec::Aac(a) => { a.reset(); 60_000_000 }
            Dec::Ac3(a) => { a.zera(); 100_000_000 }
            Dec::Mp3(m) => { **m = nanomp3::Decoder::new(); 120_000_000 } // o reservatório de bits vem dos quadros de antes
            Dec::Opus { dec, .. } => { dec.reset_state(); 100_000_000 }
            Dec::Vorbis(v) => { v.reset(); 120_000_000 }
        };
        let de = (alvo - volta).max(i64::MIN + 1);
        self.am.traz(s, de);
        self.proxima = self.am.v.iter().enumerate().filter(|(_, x)| x.pts != i64::MIN && x.pts <= de).map(|(i, _)| i).last().unwrap_or(0);
        self.acerta = true;
        self.corta = self.amostras_de(alvo - self.base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;
    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn tudo(a: &mut FilmeAudio, f: &[u8]) -> Vec<i16> { let mut o = Vec::new(); while a.read(&mut Mem(f), &mut o, 5000) > 0 {} o }
    fn erro(a: &[i16], b: &[i16]) -> f64 { let n = a.len().min(b.len()).max(1); (a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).powi(2)).sum::<f64>() / n as f64).sqrt() }
    /// O tom de 440 Hz passa por zero subindo quantas vezes por segundo?
    fn hz(a: &[i16], rate: u32) -> f64 { let c = a.chunks_exact(2).map(|x| x[0]).collect::<Vec<_>>(); c.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64 * rate as f64 / c.len() as f64 }

    #[test]
    fn som_dos_filmes_igual_ao_do_ffmpeg() {
        // AAC e AC-3 em Matroska, AC-3 5.1 e E-AC-3 em MP4/MKV, MP3: (arquivo, codec, erro médio aceito contra o ffmpeg)
        for (nome, codec, lim) in [("filme_h264.mkv", "AAC", 12.0), ("filme_hevc.mkv", "AC-3", 3.0), ("som_eac3.mkv", "E-AC-3", 3.0), ("som_mp3.mkv", "MP3", 3.0), ("som_ac3.mp4", "AC-3", 3.0), ("som_eac3.mp4", "E-AC-3", 3.0)] {
            let f = file(nome);
            let (m, mut a) = open_mkv_em(&mut Mem(&f), 0).or_else(|| open_mp4(&mut Mem(&f))).unwrap_or_else(|| panic!("{nome}: abre"));
            assert_eq!((a.codec_name(), m.sample_rate), (codec, 48000), "{nome}");
            let o = tudo(&mut a, &f);
            assert_eq!(a.errors, 0, "{nome}");
            let h = hz(&o[9600..o.len() - 9600], 48000);
            assert!((h - 440.0).abs() < 2.0, "{nome}: {h} Hz");
            let r: Vec<i16> = file(&std::format!("{}.s16", nome.rsplit_once('.').unwrap().0)).chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            // o ffmpeg pode começar uma fração de pacote antes ou depois: alinha procurando o menor erro
            let melhor = (0..2600usize).map(|d| (erro(&o[d * 2 + 4096..40000], &r[4096..]), d as i64)).chain((1..2600usize).map(|d| (erro(&o[4096..40000], &r[d * 2 + 4096..]), -(d as i64)))).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            assert!(melhor.0 < lim, "{nome}: erro {:.1} com {} amostras de diferença", melhor.0, melhor.1);
            std::println!("{nome}: erro {:.2}, deslocamento {} amostras", melhor.0, melhor.1);
        }
    }

    #[test]
    fn cinco_ponto_um_vira_estereo_com_a_fala_nos_dois_lados() {
        // L = 300 Hz, R = 500 Hz, C = 1000 Hz (a fala): o centro tem de sair igual nos dois canais
        for nome in ["som_51.mkv", "som_51e.mkv"] {
            let f = file(nome);
            let (_, mut a) = open_mkv(&mut Mem(&f)).unwrap();
            let o = tudo(&mut a, &f);
            let forca = |c: usize, hz: f64| { let n = 24000; let (mut re, mut im) = (0.0, 0.0); for i in 0..n { let w = 2.0 * std::f64::consts::PI * hz * i as f64 / 48000.0; let v = o[(12000 + i) * 2 + c] as f64; re += v * w.cos(); im += v * w.sin(); } (re * re + im * im).sqrt() / n as f64 };
            let (cl, cr) = (forca(0, 1000.0), forca(1, 1000.0));
            assert!(cl > 300.0 && (cl / cr - 1.0).abs() < 0.02, "{nome}: centro {cl:.0} / {cr:.0}");
            assert!(forca(0, 300.0) > 20.0 * forca(1, 300.0), "{nome}: a esquerda só na esquerda");
            assert!(forca(1, 500.0) > 20.0 * forca(0, 500.0), "{nome}: a direita só na direita");
        }
    }

    #[test]
    fn saltar_cai_na_amostra_certa_e_o_indice_aos_poucos_da_o_mesmo_som() {
        for nome in ["filme_h264.mkv", "filme_hevc.mkv", "som_eac3.mkv"] {
            let f = file(nome);
            let (_, mut a) = open_mkv(&mut Mem(&f)).unwrap();
            let o = tudo(&mut a, &f);
            let t = mkv::probe(&mut Mem(&f)).unwrap().audio().unwrap().clone();
            let (_, mut b) = open_mkv(&mut Mem(&f)).unwrap();
            b.am = Amostras::do_mkv_em(&mut Mem(&f), &t, 0).unwrap();
            assert!(!b.am.inteira());
            assert!(tudo(&mut b, &f) == o, "{nome}: mesmo som");
            for a in [&mut a, &mut b] {
                for k in [0.6f32, 0.0, 0.8, 0.17, 0.35] {
                    let s = k * (o.len() / 96000) as f32;
                    a.request_seek(s);
                    let mut x = Vec::new();
                    assert_eq!(a.read(&mut Mem(&f), &mut x, 4800), 4800, "{nome} {s}");
                    let i = (s as f64 * 48000.0).round() as usize * 2;
                    // o tempo do contêiner é em milissegundos: até 1 ms de diferença (48 amostras)
                    let e = (0..=50usize).flat_map(|d| [erro(&x[2400..], &o[(i + 2400 + d * 2).min(o.len() - 1)..]), erro(&x[2400..], &o[(i + 2400).saturating_sub(d * 2)..])]).fold(f64::MAX, f64::min);
                    assert!(e < 40.0, "{nome} {s}: erro {e:.1}");
                }
            }
        }
    }

    #[test]
    fn som_estragado_nao_derruba() {
        let voltas: u32 = std::env::var("ESTRAGOS").ok().and_then(|v| v.parse().ok()).unwrap_or(25);
        let mut x = 0x1357_9BDFu32;
        let mut r = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as usize };
        for nome in ["filme_h264.mkv", "filme_hevc.mkv", "som_eac3.mkv", "som_51.mkv", "som_51e.mkv", "som_mp3.mkv", "som_ac3.mp4", "som_eac3.mp4"] {
            let f = file(nome);
            for volta in 0..voltas {
                let mut b = f.clone();
                for _ in 0..1 + r() % 40 { let i = r() % b.len(); b[i] ^= 1 << (r() % 8); }
                let ok = std::panic::catch_unwind(|| { for a in [open_mkv(&mut Mem(&b)), open_mp4(&mut Mem(&b))].into_iter().flatten() { let mut a = a.1; let mut o = Vec::new(); while o.len() < 2_000_000 && a.read(&mut Mem(&b), &mut o, 5000) > 0 {} } });
                assert!(ok.is_ok(), "{nome} volta {volta}");
            }
        }
    }
}
