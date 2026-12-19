//! Decodificador **AAC-LC** próprio (ISO/IEC 14496-3, perfil Low Complexity) e os fluxos que o player usa:
//! `.m4a`/`.mp4` (via `mp4.rs`, inclusive MP4 fragmentado) e `.aac` cru com cabeçalhos **ADTS**.
//!
//! Implementa: AudioSpecificConfig (com HE-AAC explícito: decodifica só o núcleo AAC-LC, na taxa do núcleo), elementos
//! SCE/CPE/LFE/DSE/PCE/FIL, `ics_info` com todas as sequências de janela e agrupamento de janelas curtas, seções,
//! fatores de escala, pulsos, TNS, dados espectrais (codebooks 1-11, escape), M/S, intensity stereo, PNS, quantização
//! inversa e o banco de filtros (IMDCT 2048/256, janelas seno e KBD, troca de forma, overlap-add). Não suportado:
//! SBR/PS (HE-AAC v1/v2 tocam sem as altas frequências), canais de acoplamento (CCE), Main/SSR/LTP, quadros de 960.
//!
//! As tabelas (codebooks e bandas) estão em `aac_tables.rs`. Conferido contra o PCM que o ffmpeg decodifica.
use crate::aac_tables as tb;
use crate::vorbis::Imdct;
use crate::{Meta, Source};
use alloc::vec;
use alloc::vec::Vec;

// ───────────────────────── bits (MSB primeiro) ─────────────────────────
struct Bits<'a> { d: &'a [u8], pos: usize }
impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self { Bits { d, pos: 0 } }
    fn left(&self) -> usize { (self.d.len() * 8).saturating_sub(self.pos) }
    #[inline]
    fn get(&mut self, n: u32) -> Option<u32> {
        if n == 0 { return Some(0); }
        if self.left() < n as usize { self.pos = self.d.len() * 8; return None; }
        let mut v = 0u32;
        for _ in 0..n {
            let b = (self.d[self.pos >> 3] >> (7 - (self.pos & 7))) & 1;
            v = (v << 1) | b as u32;
            self.pos += 1;
        }
        Some(v)
    }
    #[inline]
    fn bit(&mut self) -> Option<bool> { self.get(1).map(|b| b == 1) }
    /// Até 16 bits seguintes sem consumir (zeros depois do fim).
    #[inline]
    fn peek16(&self) -> u32 {
        let (byte, bit) = (self.pos >> 3, self.pos & 7);
        let mut v: u32 = 0;
        for i in 0..3 { v = (v << 8) | *self.d.get(byte + i).unwrap_or(&0) as u32; }
        (v >> (8 - bit)) & 0xFFFF
    }
    fn align(&mut self) { self.pos = (self.pos + 7) & !7; }
    fn skip(&mut self, n: usize) -> Option<()> { if self.left() < n { self.pos = self.d.len() * 8; return None; } self.pos += n; Some(()) }
}

// ───────────────────────── Huffman ─────────────────────────
const FAST: u32 = 9;
/// Decodificador de um codebook: atalho de `FAST` bits + árvore para códigos longos.
struct Huff { fast: Vec<(u16, u8)>, tree: Vec<[i32; 2]> }
const NONE: i32 = i32::MIN;
impl Huff {
    fn new(tab: &[(u32, u8)]) -> Huff {
        let mut h = Huff { fast: vec![(0, 0); 1 << FAST], tree: vec![[NONE, NONE]] };
        for (idx, &(code, len)) in tab.iter().enumerate() {
            let len = len as u32;
            if len <= FAST {
                let base = (code << (FAST - len)) as usize;
                for k in 0..(1usize << (FAST - len)) { h.fast[base + k] = (idx as u16, len as u8); }
            }
            let mut node = 0usize;
            for k in (0..len).rev() {
                let b = ((code >> k) & 1) as usize;
                if k == 0 { h.tree[node][b] = -(idx as i32) - 1; } else {
                    if h.tree[node][b] == NONE { h.tree.push([NONE, NONE]); let n = h.tree.len() as i32 - 1; h.tree[node][b] = n; }
                    node = h.tree[node][b] as usize;
                }
            }
        }
        h
    }
    #[inline]
    fn decode(&self, br: &mut Bits) -> Option<usize> {
        let v = br.peek16() >> (16 - FAST);
        let (idx, len) = self.fast[v as usize];
        if len != 0 && len as usize <= br.left() { br.pos += len as usize; return Some(idx as usize); }
        let mut node = 0usize;
        loop {
            let c = self.tree[node][br.get(1)? as usize];
            if c == NONE { return None; }
            if c < 0 { return Some((-c - 1) as usize); }
            node = c as usize;
        }
    }
}

struct Books { sf: Huff, spec: Vec<Huff> }
fn books() -> Books {
    Books {
        sf: Huff::new(&tb::SCALEFACTOR),
        spec: vec![
            Huff::new(&tb::SPECTRUM_1), Huff::new(&tb::SPECTRUM_2), Huff::new(&tb::SPECTRUM_3), Huff::new(&tb::SPECTRUM_4),
            Huff::new(&tb::SPECTRUM_5), Huff::new(&tb::SPECTRUM_6), Huff::new(&tb::SPECTRUM_7), Huff::new(&tb::SPECTRUM_8),
            Huff::new(&tb::SPECTRUM_9), Huff::new(&tb::SPECTRUM_10), Huff::new(&tb::SPECTRUM_11),
        ],
    }
}

// ───────────────────────── configuração ─────────────────────────
/// `AudioSpecificConfig` (o que interessa ao AAC-LC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config { pub object_type: u8, pub sf_index: u8, pub rate: u32, pub channels: u8, /// HE-AAC (SBR) sinalizado: só o núcleo é decodificado.
    pub sbr: bool }

fn rate_of(i: u8) -> Option<u32> { tb::SAMPLE_RATES.get(i as usize).copied() }
fn index_of(rate: u32) -> u8 {
    // §4.5.4: taxa explícita fora da lista usa a tabela da faixa mais próxima
    match rate { 92017.. => 0, 75132.. => 1, 55426.. => 2, 46009.. => 3, 37566.. => 4, 27713.. => 5, 23004.. => 6, 18783.. => 7, 13856.. => 8, 11502.. => 9, 9391.. => 10, _ => 11 }
}

pub fn parse_asc(d: &[u8]) -> Option<Config> {
    let mut b = Bits::new(d);
    let aot = |b: &mut Bits| -> Option<u8> { let a = b.get(5)? as u8; if a == 31 { Some(32 + b.get(6)? as u8) } else { Some(a) } };
    let freq = |b: &mut Bits| -> Option<(u8, u32)> {
        let i = b.get(4)? as u8;
        if i == 15 { let r = b.get(24)?; Some((index_of(r), r)) } else { Some((i, rate_of(i)?)) }
    };
    let mut object_type = aot(&mut b)?;
    let (mut sf_index, mut rate) = freq(&mut b)?;
    let channels = b.get(4)? as u8;
    let mut sbr = false;
    if object_type == 5 || object_type == 29 {
        sbr = true;
        let _ext = freq(&mut b)?;
        object_type = aot(&mut b)?;
    }
    if !matches!(object_type, 1 | 2 | 4) { return None; } // Main/LC/LTP: só o LC é decodificado (Main/LTP sem predição)
    // GASpecificConfig
    if b.bit()? { return None; } // frameLengthFlag: quadros de 960 amostras não suportados
    if b.bit()? { b.get(14)?; } // dependsOnCoreCoder
    let _ext = b.bit()?;
    if channels == 0 { /* PCE no ASC: os elementos do fluxo dizem os canais */ }
    if rate == 0 { return None; }
    if sf_index > 12 { sf_index = index_of(rate); rate = rate_of(sf_index)?; }
    Some(Config { object_type, sf_index, rate, channels, sbr })
}

// ───────────────────────── ICS ─────────────────────────
const ONLY_LONG: u8 = 0;
const LONG_START: u8 = 1;
const EIGHT_SHORT: u8 = 2;
const LONG_STOP: u8 = 3;
const ZERO_HCB: u8 = 0;
const NOISE_HCB: u8 = 13;
const INTENSITY_HCB2: u8 = 14;
const INTENSITY_HCB: u8 = 15;

#[derive(Clone, Default)]
struct IcsInfo { seq: u8, shape: u8, max_sfb: usize, groups: Vec<usize> }
impl IcsInfo {
    fn short(&self) -> bool { self.seq == EIGHT_SHORT }
}

#[derive(Clone, Default)]
struct Tns { n_filt: [u8; 8], filt: [[(u8, u8, bool, [f32; 20]); 4]; 8] }

/// Estado e dados de um canal num quadro.
#[derive(Clone)]
struct Chan {
    info: IcsInfo,
    cb: Vec<u8>,
    sf: Vec<i32>,
    spec: Vec<f32>,
    tns: Option<Tns>,
    /// Segunda metade janelada do quadro anterior (overlap) e a forma da janela dele.
    overlap: Vec<f32>,
    prev_shape: u8,
}
impl Chan {
    fn new() -> Chan { Chan { info: IcsInfo::default(), cb: vec![0; 8 * 64], sf: vec![0; 8 * 64], spec: vec![0.0; 1024], tns: None, overlap: vec![0.0; 1024], prev_shape: 0 } }
}

pub struct Decoder {
    pub cfg: Config,
    books: Books,
    chans: Vec<Chan>,
    imdct_long: Imdct,
    imdct_short: Imdct,
    /// Janelas [seno, KBD] para 2048 e 256 pontos (só a metade de subida).
    win_long: [Vec<f32>; 2],
    win_short: [Vec<f32>; 2],
    pow43: Vec<f32>,
    noise: u32,
    buf: Vec<f32>,
    fft: Vec<(f32, f32)>,
    /// Saída do último quadro: um vetor de 1024 amostras por canal (na ordem dos elementos).
    pub out: Vec<Vec<f32>>,
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0f64, 1.0f64, 1.0f64);
    loop {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        if term < 1e-12 * sum { return sum; }
        k += 1.0;
    }
}
/// Metade de subida da janela KBD de `n` pontos (alfa 4 longa, 6 curta) e da janela seno.
fn windows(n: usize, alpha: f64) -> [Vec<f32>; 2] {
    let half = n / 2;
    let sine = (0..half).map(|i| libm::sin(core::f64::consts::PI / n as f64 * (i as f64 + 0.5)) as f32).collect();
    let w: Vec<f64> = (0..=half).map(|j| { let x = 2.0 * j as f64 / half as f64 - 1.0; bessel_i0(core::f64::consts::PI * alpha * libm::sqrt((1.0 - x * x).max(0.0))) }).collect();
    let total: f64 = w.iter().sum();
    let mut acc = 0.0;
    let kbd = (0..half).map(|i| { acc += w[i]; libm::sqrt(acc / total) as f32 }).collect();
    [sine, kbd]
}

impl Decoder {
    pub fn new(cfg: Config) -> Decoder {
        Decoder {
            cfg, books: books(), chans: Vec::new(), imdct_long: Imdct::new(2048), imdct_short: Imdct::new(256),
            win_long: windows(2048, 4.0), win_short: windows(256, 6.0),
            pow43: (0..8192u32).map(|i| libm::pow(i as f64, 4.0 / 3.0) as f32).collect(),
            noise: 0x1f2e_3d4c, buf: vec![0.0; 2048], fft: Vec::new(), out: Vec::new(),
        }
    }
    /// Esquece os quadros anteriores (depois de um seek).
    pub fn reset(&mut self) { for c in &mut self.chans { c.overlap.fill(0.0); c.prev_shape = 0; } }

    fn swb(&self, short: bool) -> &'static [u16] { if short { tb::swb_offsets_short(self.cfg.sf_index) } else { tb::swb_offsets_long(self.cfg.sf_index) } }

    fn ics_info(&self, br: &mut Bits) -> Option<IcsInfo> {
        if br.bit()? { /* ics_reserved_bit */ }
        let seq = br.get(2)? as u8;
        let shape = br.get(1)? as u8;
        let mut info = IcsInfo { seq, shape, max_sfb: 0, groups: Vec::new() };
        if seq == EIGHT_SHORT {
            info.max_sfb = br.get(4)? as usize;
            let grouping = br.get(7)?;
            info.groups.push(1);
            for i in (0..7).rev() {
                if grouping & (1 << i) != 0 { *info.groups.last_mut()? += 1; } else { info.groups.push(1); }
            }
            if info.max_sfb > self.swb(true).len() - 1 { return None; }
        } else {
            info.max_sfb = br.get(6)? as usize;
            info.groups.push(1);
            if br.bit()? { return None; } // predictor_data_present: só existe em AAC Main
            if info.max_sfb > self.swb(false).len() - 1 { return None; }
        }
        Some(info)
    }

    /// `individual_channel_stream`: preenche `ch` com os coeficientes já desquantizados (sem M/S, IS e TNS).
    fn ics(&mut self, br: &mut Bits, ci: usize, common: Option<&IcsInfo>) -> Option<()> {
        let global_gain = br.get(8)? as i32;
        let info = match common { Some(i) => i.clone(), None => self.ics_info(br)? };
        let short = info.short();
        let swb = self.swb(short);
        let ng = info.groups.len();
        let mut cb = vec![0u8; ng * 64];
        // section_data
        let (sbits, sesc) = if short { (3u32, 7u32) } else { (5, 31) };
        for g in 0..ng {
            let mut k = 0usize;
            while k < info.max_sfb {
                let c = br.get(4)? as u8;
                if c == 12 { return None; } // reservado
                let mut len = 0usize;
                loop { let inc = br.get(sbits)?; len += inc as usize; if inc != sesc { break; } }
                if k + len > info.max_sfb { return None; }
                for s in k..k + len { cb[g * 64 + s] = c; }
                k += len;
            }
        }
        // scale_factor_data
        let mut sf = vec![0i32; ng * 64];
        let (mut scale, mut noise_e, mut is_pos) = (global_gain, global_gain - 90, 0i32);
        let mut noise_first = true;
        for g in 0..ng {
            for s in 0..info.max_sfb {
                let i = g * 64 + s;
                match cb[i] {
                    ZERO_HCB => sf[i] = 0,
                    INTENSITY_HCB | INTENSITY_HCB2 => { is_pos += self.books.sf.decode(br)? as i32 - 60; sf[i] = is_pos; }
                    NOISE_HCB => {
                        if noise_first { noise_first = false; noise_e += br.get(9)? as i32 - 256; } else { noise_e += self.books.sf.decode(br)? as i32 - 60; }
                        sf[i] = noise_e;
                    }
                    _ => { scale += self.books.sf.decode(br)? as i32 - 60; if !(0..=255).contains(&scale) { return None; } sf[i] = scale; }
                }
            }
        }
        // pulse_data (só janelas longas)
        let mut pulses: Vec<(usize, i32)> = Vec::new();
        if br.bit()? {
            if short { return None; }
            let n = br.get(2)? as usize + 1;
            let start = br.get(6)? as usize;
            if start >= swb.len() - 1 { return None; }
            let mut k = swb[start] as usize;
            for _ in 0..n {
                k += br.get(5)? as usize;
                let amp = br.get(4)? as i32;
                if k >= 1024 { return None; }
                pulses.push((k, amp));
            }
        }
        // tns_data
        let tns = if br.bit()? {
            let mut t = Tns::default();
            let nw = if short { 8 } else { 1 };
            for w in 0..nw {
                t.n_filt[w] = br.get(if short { 1 } else { 2 })? as u8;
                if t.n_filt[w] == 0 { continue; }
                let coef_res = br.get(1)? as u32;
                for f in 0..t.n_filt[w] as usize {
                    let length = br.get(if short { 4 } else { 6 })? as u8;
                    let order = br.get(if short { 3 } else { 5 })? as u8;
                    let mut dir = false;
                    let mut coefs = [0f32; 20];
                    if order > 0 {
                        if order as usize > if short { 7 } else { 12 } { return None; }
                        dir = br.bit()?;
                        let compress = br.get(1)?;
                        let res_bits = coef_res + 3;
                        let nbits = res_bits - compress;
                        let iq = ((1u32 << (res_bits - 1)) as f64 - 0.5) / core::f64::consts::FRAC_PI_2;
                        let iqm = ((1u32 << (res_bits - 1)) as f64 + 0.5) / core::f64::consts::FRAC_PI_2;
                        for c in coefs.iter_mut().take(order as usize) {
                            let raw = br.get(nbits)? as i32;
                            let v = if raw & (1 << (nbits - 1)) != 0 { raw - (1 << nbits) } else { raw };
                            *c = libm::sin(v as f64 / if v >= 0 { iq } else { iqm }) as f32;
                        }
                    }
                    t.filt[w][f] = (length, order, dir, coefs);
                }
            }
            Some(t)
        } else { None };
        if br.bit()? { return None; } // gain_control_data: só SSR
        // spectral_data → coeficientes inteiros
        let mut q = vec![0i32; 1024];
        let mut win = 0usize;
        for (g, &glen) in info.groups.iter().enumerate() {
            for s in 0..info.max_sfb {
                let c = cb[g * 64 + s];
                let (lo, hi) = (swb[s] as usize, swb[s + 1] as usize);
                if c == ZERO_HCB || c >= NOISE_HCB { continue; }
                let book = &self.books.spec[c as usize - 1];
                for w in 0..glen {
                    let base = (win + w) * if short { 128 } else { 0 };
                    let mut k = lo;
                    while k < hi {
                        let idx = book.decode(br)? as i32;
                        let mut vals = [0i32; 4];
                        let n = match c {
                            1 | 2 => { vals = [idx / 27 - 1, (idx / 9) % 3 - 1, (idx / 3) % 3 - 1, idx % 3 - 1]; 4 }
                            3 | 4 => { vals = [idx / 27, (idx / 9) % 3, (idx / 3) % 3, idx % 3]; 4 }
                            5 | 6 => { vals[0] = idx / 9 - 4; vals[1] = idx % 9 - 4; 2 }
                            7 | 8 => { vals[0] = idx / 8; vals[1] = idx % 8; 2 }
                            9 | 10 => { vals[0] = idx / 13; vals[1] = idx % 13; 2 }
                            _ => { vals[0] = idx / 17; vals[1] = idx % 17; 2 }
                        };
                        if matches!(c, 3 | 4 | 7 | 8 | 9 | 10 | 11) {
                            for v in vals.iter_mut().take(n) { if *v != 0 && br.bit()? { *v = -*v; } }
                        }
                        if c == 11 {
                            for v in vals.iter_mut().take(n) {
                                if v.abs() == 16 {
                                    let mut nn = 0u32;
                                    while br.bit()? { nn += 1; if nn > 8 { return None; } }
                                    let esc = (1i32 << (nn + 4)) + br.get(nn + 4)? as i32;
                                    *v = if *v < 0 { -esc } else { esc };
                                }
                            }
                        }
                        for (j, v) in vals.iter().take(n).enumerate() { if base + k + j < 1024 { q[base + k + j] = *v; } }
                        k += n;
                    }
                }
            }
            win += glen;
        }
        for (k, amp) in pulses { q[k] += if q[k] < 0 { -amp } else { amp }; }
        // desquantização e PNS
        let ch = &mut self.chans[ci];
        ch.spec.fill(0.0);
        let mut win = 0usize;
        for (g, &glen) in info.groups.iter().enumerate() {
            for s in 0..info.max_sfb {
                let i = g * 64 + s;
                let (lo, hi) = (swb[s] as usize, swb[s + 1] as usize);
                for w in 0..glen {
                    let base = (win + w) * if short { 128 } else { 0 };
                    match cb[i] {
                        ZERO_HCB | INTENSITY_HCB | INTENSITY_HCB2 => {}
                        NOISE_HCB => {
                            let mut e = 0f32;
                            for k in lo..hi {
                                self.noise = self.noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                                let r = (self.noise as i32) as f32;
                                ch.spec[base + k] = r;
                                e += r * r;
                            }
                            let gain = libm::exp2f(0.25 * sf[i] as f32) / libm::sqrtf(e.max(1e-30));
                            for k in lo..hi { ch.spec[base + k] *= gain; }
                        }
                        _ => {
                            let gain = libm::exp2f(0.25 * (sf[i] - 100) as f32);
                            for k in lo..hi {
                                let v = q[base + k];
                                let m = v.unsigned_abs() as usize;
                                let p = if m < 8192 { self.pow43[m] } else { libm::powf(m as f32, 4.0 / 3.0) };
                                ch.spec[base + k] = if v < 0 { -p * gain } else { p * gain };
                            }
                        }
                    }
                }
            }
            win += glen;
        }
        ch.info = info;
        ch.cb = cb;
        ch.sf = sf;
        ch.tns = tns;
        Some(())
    }

    fn ms_is(&mut self, l: usize, r: usize, ms_mask: u8, ms_used: &[bool]) {
        let info = self.chans[l].info.clone();
        let short = info.short();
        let swb = self.swb(short);
        let (a, b) = if l < r { let (x, y) = self.chans.split_at_mut(r); (&mut x[l], &mut y[0]) } else { return };
        let mut win = 0usize;
        for (g, &glen) in info.groups.iter().enumerate() {
            for s in 0..info.max_sfb {
                let i = g * 64 + s;
                let used = ms_mask == 2 || (ms_mask == 1 && ms_used[i]);
                let (lo, hi) = (swb[s] as usize, swb[s + 1] as usize);
                for w in 0..glen {
                    let base = (win + w) * if short { 128 } else { 0 };
                    let rc = b.cb[i];
                    if rc == INTENSITY_HCB || rc == INTENSITY_HCB2 {
                        let mut scale = libm::exp2f(-0.25 * b.sf[i] as f32);
                        if rc == INTENSITY_HCB2 { scale = -scale; }
                        if ms_mask == 1 && ms_used[i] { scale = -scale; }
                        for k in lo..hi { b.spec[base + k] = a.spec[base + k] * scale; }
                    } else if used && a.cb[i] != NOISE_HCB && rc != NOISE_HCB {
                        for k in lo..hi {
                            let (m, sd) = (a.spec[base + k], b.spec[base + k]);
                            a.spec[base + k] = m + sd;
                            b.spec[base + k] = m - sd;
                        }
                    }
                }
            }
            win += glen;
        }
    }

    fn apply_tns(&mut self, ci: usize) {
        let Some(t) = self.chans[ci].tns.clone() else { return };
        let info = self.chans[ci].info.clone();
        let short = info.short();
        let swb = self.swb(short);
        let num_swb = swb.len() - 1;
        let mmm = tb::tns_max_bands(self.cfg.sf_index, short).min(info.max_sfb);
        let nw = if short { 8 } else { 1 };
        let spec = &mut self.chans[ci].spec;
        for w in 0..nw {
            let mut bottom = num_swb;
            for f in 0..t.n_filt[w] as usize {
                let (length, order, dir, coefs) = t.filt[w][f];
                let top = bottom;
                bottom = top.saturating_sub(length as usize);
                let order = order as usize;
                if order == 0 { continue; }
                // coeficientes de reflexão → LPC (recursão de Levinson, como no ffmpeg)
                let mut lpc = [0f32; 20];
                for i in 0..order {
                    // `coefs` vem da fórmula do padrão (sin(v/iqfac)); o ffmpeg guarda o negativo em tabela e usa -coef
                    let r = coefs[i];
                    lpc[i] = r;
                    for j in 0..(i + 1) >> 1 {
                        let (f0, b0) = (lpc[j], lpc[i - 1 - j]);
                        lpc[j] = f0 + r * b0;
                        lpc[i - 1 - j] = b0 + r * f0;
                    }
                }
                let start = swb[bottom.min(mmm)] as isize;
                let end = swb[top.min(mmm)] as isize;
                let size = end - start;
                if size <= 0 { continue; }
                let (mut pos, inc) = if dir { (end - 1, -1isize) } else { (start, 1) };
                pos += (w * 128) as isize;
                for m in 0..size as usize {
                    let mut acc = spec[pos as usize];
                    for i in 1..=m.min(order) { acc -= spec[(pos - i as isize * inc) as usize] * lpc[i - 1]; }
                    spec[pos as usize] = acc;
                    pos += inc;
                }
            }
        }
    }

    /// IMDCT + janela + overlap-add do canal `ci`; escreve 1024 amostras em `out`.
    fn synth(&mut self, ci: usize, out: &mut [f32]) {
        let (seq, shape) = (self.chans[ci].info.seq, self.chans[ci].info.shape as usize);
        let prev = self.chans[ci].prev_shape as usize;
        let buf = &mut self.buf;
        buf.fill(0.0);
        // a IMDCT da Vorbis não tem o fator 2/N do AAC
        let (wl, ws) = (&self.win_long, &self.win_short);
        if seq == EIGHT_SHORT {
            let mut tmp = vec![0f32; 256];
            for w in 0..8 {
                self.imdct_short.run(&self.chans[ci].spec[w * 128..w * 128 + 128], &mut tmp, &mut self.fft);
                let left = if w == 0 { &ws[prev] } else { &ws[shape] };
                let off = 448 + w * 128;
                for i in 0..128 {
                    buf[off + i] += tmp[i] * left[i] * (2.0 / 256.0);
                    buf[off + 128 + i] += tmp[128 + i] * ws[shape][127 - i] * (2.0 / 256.0);
                }
            }
        } else {
            let mut tmp = vec![0f32; 2048];
            self.imdct_long.run(&self.chans[ci].spec, &mut tmp, &mut self.fft);
            for i in 0..2048 {
                let w = match (seq, i) {
                    (LONG_STOP, i) if i < 448 => 0.0,
                    (LONG_STOP, i) if i < 576 => ws[prev][i - 448],
                    (LONG_STOP, i) if i < 1024 => 1.0,
                    (_, i) if i < 1024 => wl[prev][i],
                    (LONG_START, i) if i < 1472 => 1.0,
                    (LONG_START, i) if i < 1600 => ws[shape][127 - (i - 1472)],
                    (LONG_START, _) => 0.0,
                    (_, i) => wl[shape][2047 - i],
                };
                buf[i] = tmp[i] * w * (2.0 / 2048.0);
            }
            let _ = ONLY_LONG;
        }
        let ch = &mut self.chans[ci];
        for i in 0..1024 { out[i] = (ch.overlap[i] + buf[i]) / 32768.0; }
        ch.overlap.copy_from_slice(&buf[1024..2048]);
        ch.prev_shape = shape as u8;
    }

    /// Decodifica um quadro (access unit / raw_data_block). Saída em `out` (um vetor de 1024 por canal, ±1.0).
    pub fn decode(&mut self, au: &[u8]) -> Result<usize, ()> {
        let mut br = Bits::new(au);
        let mut order: Vec<usize> = Vec::new();
        let mut next = 0usize;
        loop {
            let Some(id) = br.get(3) else { break };
            match id {
                0 | 3 => {
                    br.get(4).ok_or(())?;
                    let ci = self.chan(next);
                    next += 1;
                    self.ics(&mut br, ci, None).ok_or(())?;
                    order.push(ci);
                }
                1 => {
                    br.get(4).ok_or(())?;
                    let (l, r) = (self.chan(next), self.chan(next + 1));
                    next += 2;
                    let common = br.bit().ok_or(())?;
                    let mut ms_mask = 0u8;
                    let mut ms_used = vec![false; 8 * 64];
                    let info = if common {
                        let info = self.ics_info(&mut br).ok_or(())?;
                        ms_mask = br.get(2).ok_or(())? as u8;
                        if ms_mask == 1 {
                            for g in 0..info.groups.len() { for s in 0..info.max_sfb { ms_used[g * 64 + s] = br.bit().ok_or(())?; } }
                        }
                        Some(info)
                    } else { None };
                    self.ics(&mut br, l, info.as_ref()).ok_or(())?;
                    self.ics(&mut br, r, info.as_ref()).ok_or(())?;
                    if common { self.ms_is(l, r, ms_mask, &ms_used); }
                    order.push(l);
                    order.push(r);
                }
                2 => return Err(()), // CCE (acoplamento): não suportado
                4 => {
                    br.get(4).ok_or(())?;
                    let align = br.bit().ok_or(())?;
                    let mut cnt = br.get(8).ok_or(())? as usize;
                    if cnt == 255 { cnt += br.get(8).ok_or(())? as usize; }
                    if align { br.align(); }
                    br.skip(cnt * 8).ok_or(())?;
                }
                5 => self.skip_pce(&mut br).ok_or(())?,
                6 => {
                    let mut cnt = br.get(4).ok_or(())? as usize;
                    if cnt == 15 { cnt += br.get(8).ok_or(())? as usize - 1; }
                    br.skip(cnt * 8).ok_or(())?; // extensões (SBR etc.) ignoradas
                }
                _ => break, // END
            }
        }
        if order.is_empty() { return Err(()); }
        self.out.resize(order.len(), Vec::new());
        for (k, &ci) in order.iter().enumerate() {
            self.apply_tns(ci);
            let mut o = core::mem::take(&mut self.out[k]);
            o.resize(1024, 0.0);
            self.synth(ci, &mut o);
            self.out[k] = o;
        }
        Ok(order.len())
    }

    fn chan(&mut self, i: usize) -> usize {
        while self.chans.len() <= i { self.chans.push(Chan::new()); }
        i
    }

    fn skip_pce(&self, br: &mut Bits) -> Option<()> {
        br.get(4 + 2 + 4)?;
        let (nf, ns, nb, nl, na, nc) = (br.get(4)?, br.get(4)?, br.get(4)?, br.get(2)?, br.get(3)?, br.get(4)?);
        if br.bit()? { br.get(4)?; }
        if br.bit()? { br.get(4)?; }
        if br.bit()? { br.get(3)?; }
        br.skip(((nf + ns + nb) * 5 + nl * 4 + na * 4 + nc * 5) as usize)?;
        br.align();
        let n = br.get(8)? as usize;
        br.skip(n * 8)
    }
}

// ───────────────────────── fluxos para o player ─────────────────────────
fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}

/// Cabeçalho ADTS: (config, tamanho do quadro, tamanho do cabeçalho).
pub fn parse_adts(h: &[u8]) -> Option<(Config, usize, usize)> {
    if h.len() < 7 || h[0] != 0xFF || h[1] & 0xF6 != 0xF0 { return None; }
    let crc = h[1] & 1 == 0;
    let profile = (h[2] >> 6) + 1;
    let sf_index = (h[2] >> 2) & 15;
    let channels = ((h[2] & 1) << 2) | (h[3] >> 6);
    let len = (((h[3] & 3) as usize) << 11) | ((h[4] as usize) << 3) | ((h[5] >> 5) as usize);
    let hl = if crc { 9 } else { 7 };
    if profile != 2 && profile != 1 && profile != 4 { return None; }
    let rate = rate_of(sf_index)?;
    if len < hl || h[6] & 3 != 0 { return None; } // um raw_data_block por quadro (o comum)
    Some((Config { object_type: profile, sf_index, rate, channels, sbr: false }, len, hl))
}

/// Um quadro AAC: onde está no arquivo e quanto mede.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame { pub off: u64, pub len: u32 }

pub struct AacStream {
    dec: Decoder,
    frames: Vec<Frame>,
    /// Próximo quadro, amostras a pular (atraso do codificador / seek) e total de amostras (fim exato).
    next: usize,
    skip: u64,
    played: u64,
    total: u64,
    priming: u64,
    pending: Vec<i16>,
    pending_at: usize,
    au: Vec<u8>,
    pub rate: u32,
    pub channels: u8,
    pub secs: f32,
    pub errors: u32,
    want_seek: Option<f32>,
    /// C27.7: mistura de cinema (só com mais de 2 canais).
    cinema: crate::cinema::Cinema,
}

/// `.aac` com cabeçalhos ADTS.
pub fn open_adts(s: &mut dyn Source) -> Option<(Meta, AacStream)> {
    let len = s.len();
    let mut off = 0u64;
    // ID3v2 na frente (comum em .aac de rádio)
    let mut id3 = [0u8; 10];
    if rd(s, 0, &mut id3) == 10 && &id3[..3] == b"ID3" {
        off = 10 + ((id3[6] as u64 & 0x7F) << 21 | (id3[7] as u64 & 0x7F) << 14 | (id3[8] as u64 & 0x7F) << 7 | id3[9] as u64 & 0x7F);
    }
    let mut h = [0u8; 9];
    if rd(s, off, &mut h) < 7 { return None; }
    let (cfg, _, _) = parse_adts(&h)?;
    let mut frames = Vec::new();
    while off + 7 <= len {
        if rd(s, off, &mut h) < 7 { break; }
        let Some((c, flen, hl)) = parse_adts(&h) else { break };
        if c.sf_index != cfg.sf_index { break; }
        frames.push(Frame { off: off + hl as u64, len: (flen - hl) as u32 });
        off += flen as u64;
    }
    if frames.len() < 2 { return None; }
    let total = frames.len() as u64 * 1024;
    let mut m = Meta { sample_rate: cfg.rate, channels: cfg.channels.clamp(1, 2), ..Default::default() };
    m.secs = total as f32 / cfg.rate as f32;
    Some((m, AacStream::new(cfg, frames, 0, total)))
}

/// `.m4a`/`.mp4` (faixa de áudio AAC).
pub fn open_mp4(s: &mut dyn Source) -> Option<(Meta, AacStream)> {
    let t = crate::mp4::open(s)?;
    let cfg = parse_asc(&t.asc)?;
    let mut m = t.meta.clone();
    m.sample_rate = cfg.rate;
    m.channels = cfg.channels.clamp(1, 2);
    let total = if t.duration > 0 { t.duration } else { (t.frames.len() as u64 * 1024).saturating_sub(t.priming) };
    m.secs = total as f32 / cfg.rate as f32;
    Some((m, AacStream::new(cfg, t.frames, t.priming, total)))
}

impl AacStream {
    fn new(cfg: Config, frames: Vec<Frame>, priming: u64, total: u64) -> AacStream {
        AacStream {
            dec: Decoder::new(cfg), frames, next: 0, skip: priming, played: 0, total, priming, pending: Vec::new(), pending_at: 0, au: Vec::new(),
            rate: cfg.rate, channels: 2, secs: total as f32 / cfg.rate as f32, errors: 0, want_seek: None, cinema: crate::cinema::Cinema::nova(),
        }
    }

    fn next_frame(&mut self, s: &mut dyn Source) -> bool {
        while self.next < self.frames.len() {
            if self.total > 0 && self.played >= self.total { return false; }
            let f = self.frames[self.next];
            self.next += 1;
            self.au.resize(f.len as usize, 0);
            if rd(s, f.off, &mut self.au) < f.len as usize { self.errors += 1; return false; }
            let au = core::mem::take(&mut self.au);
            let r = self.dec.decode(&au);
            self.au = au;
            let n = match r {
                Ok(n) => n,
                Err(_) => {
                    // quadro estragado: silêncio no lugar (mantém o tempo)
                    self.errors += 1;
                    self.dec.out.iter_mut().for_each(|o| o.fill(0.0));
                    self.dec.out.len()
                }
            };
            if n == 0 { continue; }
            let start = self.skip.min(1024);
            self.skip -= start;
            let mut take = 1024 - start;
            if self.total > 0 { take = take.min(self.total.saturating_sub(self.played)); }
            self.pending.clear();
            self.pending_at = 0;
            let o = &self.dec.out;
            for i in start as usize..(start + take) as usize {
                let (l, r) = match o.len() {
                    1 => (to16(o[0][i]), to16(o[0][i])),
                    2 => (to16(o[0][i]), to16(o[1][i])),
                    // ordem dos elementos AAC: C, L, R, (Ls, Rs), LFE. C27.7: mistura de cinema (fala inteira + nivelador)
                    n => {
                        let (ls, rs) = match n { 3 => (0.0, 0.0), 4 => (o[3][i] * 0.5, o[3][i] * 0.5), _ => (o[3][i], o[4][i]) };
                        let (l, r) = crate::cinema::de_51(o[1][i], o[2][i], o[0][i], ls, rs);
                        self.cinema.sai(l, r)
                    }
                };
                self.pending.push(l);
                self.pending.push(r);
            }
            self.played += take;
            if take > 0 { return true; }
        }
        false
    }

    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        if let Some(t) = self.want_seek.take() { self.seek(t); }
        let mut got = 0;
        while got < want {
            if self.pending_at >= self.pending.len() && !self.next_frame(s) { break; }
            let avail = (self.pending.len() - self.pending_at) / 2;
            let take = avail.min(want - got);
            out.extend_from_slice(&self.pending[self.pending_at..self.pending_at + take * 2]);
            self.pending_at += take * 2;
            got += take;
        }
        got
    }
    pub fn request_seek(&mut self, secs: f32) { self.want_seek = Some(secs); }
    /// Vai para `secs`: recomeça um quadro antes (a sobreposição da IMDCT precisa dele) e descarta até a amostra.
    pub fn seek(&mut self, secs: f32) {
        let target = (secs.max(0.0) as f64 * self.rate as f64) as u64 + self.priming;
        let fi = (target / 1024) as usize;
        let start = fi.saturating_sub(1).min(self.frames.len());
        self.dec.reset();
        self.next = start;
        // o quadro `start` só aquece a sobreposição: tudo dele e o começo do seguinte são pulados
        self.skip = target - start as u64 * 1024;
        // amostras já "entregues" (sem o atraso do codificador) quando a próxima sair: exatamente o alvo
        self.played = target - self.priming;
        self.pending.clear();
        self.pending_at = 0;
    }
    fn fresh(&self) -> AacStream { AacStream::new(self.dec.cfg, self.frames.clone(), self.priming, self.total) }
}

fn to16(v: f32) -> i16 { libm::roundf(v * 32768.0).clamp(-32768.0, 32767.0) as i16 }

fn peak_of(t: &mut AacStream, s: &mut dyn Source, secs: f32) -> u8 {
    t.seek(secs);
    let mut pcm = Vec::new();
    t.read(s, &mut pcm, 2048);
    let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
}
pub fn peak_at(s: &mut dyn Source, st: &AacStream, i: usize, n: usize) -> u8 { let mut t = st.fresh(); peak_of(&mut t, s, st.secs * i as f32 / n.max(1) as f32) }
pub fn peaks(s: &mut dyn Source, st: &AacStream, n: usize) -> Vec<u8> {
    let mut t = st.fresh();
    (0..n).map(|i| peak_of(&mut t, s, st.secs * i as f32 / n.max(1) as f32)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;

    #[test]
    #[ignore]
    fn debug_frames() {
        let name = std::env::var("AACDBG").unwrap_or("aac_stereo.m4a".into());
        let f = file(&name);
        let want = as_i16(&file(&std::format!("{name}.s16")));
        let t = crate::mp4::open(&mut Mem(&f)).unwrap();
        let mut d = Decoder::new(parse_asc(&t.asc).unwrap());
        let mut pcm: Vec<i16> = Vec::new();
        let mut info = Vec::new();
        let mut nb = 0usize;
        for fr in &t.frames {
            let au = &f[fr.off as usize..fr.off as usize + fr.len as usize];
            d.decode(au).unwrap();
            let c0 = &d.chans[0]; let c1 = d.chans.get(1).unwrap_or(c0);
            nb += d.chans.iter().map(|c| c.cb.iter().filter(|&&x| x == NOISE_HCB).count()).sum::<usize>();
            info.push(std::format!("seq {} {} shape {} {} tns {} {} is {}", c0.info.seq, c1.info.seq, c0.info.shape, c1.info.shape, c0.tns.is_some(), c1.tns.is_some(), c1.cb.iter().any(|&c| c == 14 || c == 15)));
            let o1 = d.out.len().min(2) - 1;
            for i in 0..1024 { pcm.push(to16(d.out[0][i])); if o1 == 1 { pcm.push(to16(d.out[1][i])); } }
        }
        std::eprintln!("bandas de ruído: {nb}");
        let pcm = &pcm[2048..];
        let raw: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write("/tmp/ours.s16", &raw).unwrap();
        for k in 0..60 {
            let a = &pcm[k * 2048..(k + 1) * 2048]; let b = &want[k * 2048..(k + 1) * 2048];
            let w = a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap();
            std::eprintln!("quadro {k}: dif {w}  [{}]", info[k + 1]);
        }
    }

    #[test]
    fn codebooks_are_complete() {
        for (n, t) in [(0usize, &tb::SCALEFACTOR[..]), (1, &tb::SPECTRUM_1[..]), (2, &tb::SPECTRUM_2[..]), (3, &tb::SPECTRUM_3[..]), (4, &tb::SPECTRUM_4[..]), (5, &tb::SPECTRUM_5[..]),
            (6, &tb::SPECTRUM_6[..]), (7, &tb::SPECTRUM_7[..]), (8, &tb::SPECTRUM_8[..]), (9, &tb::SPECTRUM_9[..]), (10, &tb::SPECTRUM_10[..]), (11, &tb::SPECTRUM_11[..])] {
            let kraft: f64 = t.iter().map(|&(_, l)| libm::pow(2.0, -(l as f64))).sum();
            assert!((kraft - 1.0).abs() < 1e-12, "codebook {n}: Kraft {kraft}");
            let h = Huff::new(t);
            for (idx, &(code, len)) in t.iter().enumerate() {
                let v = (code as u64) << (32 - len as u32);
                let bytes = [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8, 0, 0];
                let mut br = Bits::new(&bytes);
                assert_eq!(h.decode(&mut br), Some(idx), "codebook {n} índice {idx}");
                assert_eq!(br.pos, len as usize);
            }
        }
    }
    #[test]
    fn config_parsing() {
        assert_eq!(parse_asc(&[0x12, 0x10]), Some(Config { object_type: 2, sf_index: 4, rate: 44100, channels: 2, sbr: false }));
        // HE-AAC explícito (AOT 5): 22,05 kHz de núcleo, 44,1 de extensão
        let he = parse_asc(&[0x2B, 0x92, 0x08, 0x00]).unwrap();
        assert!(he.sbr && he.object_type == 2 && he.rate == 22050, "{he:?}");
        assert_eq!(parse_asc(&[0x12, 0x14]), None, "quadros de 960");
        assert!(parse_adts(&[0xFF, 0xF1, 0x50, 0x80, 0x2E, 0x7F, 0xFC]).is_some());
    }

    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn as_i16(b: &[u8]) -> Vec<i16> { b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() }
    fn decode_all(f: &[u8], mp4: bool) -> (Meta, Vec<i16>, u32) {
        let mut src = Mem(f);
        let (m, mut st) = if mp4 { open_mp4(&mut src) } else { open_adts(&mut src) }.expect("abre");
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
    fn decodes_like_ffmpeg() {
        // sem PNS (ruído aleatório não se compara amostra a amostra): M/S, intensity, TNS e janelas curtas
        for (name, ch, mp4) in [("aac_stereo.m4a", 2, true), ("aac_mono22.m4a", 1, true), ("aac_adts.aac", 2, false), ("aac_frag.m4a", 2, true), ("aac_48k_96.m4a", 2, true)] {
            let (m, out, errors) = decode_all(&file(name), mp4);
            let want = as_i16(&file(&std::format!("{name}.s16")));
            let want: Vec<i16> = if ch == 1 { want.iter().flat_map(|&v| [v, v]).collect() } else { want };
            assert_eq!(errors, 0, "{name}");
            // MP4: o Fer corta o fim exato da lista de edição; o ffmpeg 6.1 entrega o último quadro inteiro
            assert!(want.len() >= out.len() && want.len() - out.len() < 1024 * 2, "{name}: {} vs {}", out.len(), want.len());
            let want = &want[..out.len()];
            let worst = out.iter().zip(want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            let s = snr(&out, want);
            assert!(worst <= 2 && s > 80.0, "{name}: diferença máxima {worst}, SNR {s:.1} dB");
            assert_eq!(m.channels as usize, ch);
        }
        let (m, _, _) = decode_all(&file("aac_stereo.m4a"), true);
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.album.as_str()), ("Faixa AAC", "Fer", "Testes"));
        assert!((m.secs - 3.0).abs() < 0.03, "{}", m.secs);
    }
    #[test]
    fn pns_noise_has_the_right_energy() {
        let (_, out, errors) = decode_all(&file("aac_pns.m4a"), true);
        let want = as_i16(&file("aac_pns.m4a.s16"));
        assert_eq!(errors, 0);
        assert!(want.len() - out.len() < 2048);
        let want = &want[..out.len()];
        // o arquivo usa mesmo PNS (bandas de ruído)
        let t = crate::mp4::open(&mut Mem(&file("aac_pns.m4a"))).unwrap();
        let mut d = Decoder::new(parse_asc(&t.asc).unwrap());
        let f = file("aac_pns.m4a");
        let mut noise_bands = 0;
        for fr in &t.frames { let _ = d.decode(&f[fr.off as usize..fr.off as usize + fr.len as usize]); noise_bands += d.chans.iter().map(|c| c.cb.iter().filter(|&&x| x == NOISE_HCB).count()).sum::<usize>(); }
        // o codificador AAC do ffmpeg quase não usa PNS: este arquivo (ruído rosa, codificador "fast") tem poucas bandas
        assert!(noise_bands >= 4, "{noise_bands} bandas de ruído");
        // o ruído é aleatório nos dois decodificadores: a energia por trecho tem de bater
        for (a, b) in out.chunks(4096).zip(want.chunks(4096)) {
            let ea: f64 = a.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / a.len() as f64;
            let eb: f64 = b.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / b.len() as f64;
            if eb > 1e4 { assert!((ea / eb - 1.0).abs() < 0.25, "energia {ea:.0} vs {eb:.0}"); }
        }
    }
    #[test]
    fn surround_5_1_is_mixed_down() {
        let (_, out, errors) = decode_all(&file("aac51.m4a"), true);
        let want = crate::cinema::pela_cinema(&as_i16(&file("aac51_cinema.s16"))); // C27.7: a mistura de cinema
        assert_eq!(errors, 0);
        assert_eq!(out.len(), 48000 * 2, "1 s exato pela lista de edição");
        assert!(snr(&out, &want[..out.len()]) > 30.0, "SNR {:.1}", snr(&out, &want[..out.len()]));
    }
    /// C27.7: filme 5.1 com a fala só no central a −31 dBFS (o nível de um filme de verdade). Na C27.6 ela saía a ~−37 dBFS
    /// (baixa mesmo com o volume em 200 %); agora sai a ~−20 dBFS, 9 dB acima (acima de −22 dBFS), sem passar do teto.
    #[test]
    fn fala_de_filme_5_1_sai_alta() {
        let (_, out, errors) = decode_all(&file("filme51_fala.m4a"), true);
        assert_eq!(errors, 0);
        let fim = &out[out.len() - 48000 * 2 * 2..];
        let rms = (fim.iter().map(|&v| (v as f64 / 32768.0).powi(2)).sum::<f64>() / fim.len() as f64).sqrt();
        let db = 20.0 * rms.log10();
        assert!(db > -22.0, "fala a {db:.1} dBFS");
        assert!(db < -12.0, "alto demais: {db:.1} dBFS");
        assert!(out.iter().all(|&v| v > -32768 && v < 32767), "estourou");
    }
    #[test]
    fn seek_lands_on_the_right_sample() {
        let f = file("aac_stereo.m4a");
        let want = as_i16(&file("aac_stereo.m4a.s16"));
        let mut src = Mem(&f);
        let (_, mut st) = open_mp4(&mut src).unwrap();
        for t in [0.0f32, 0.5, 1.37, 2.9, 1.0] {
            st.request_seek(t);
            let mut out = Vec::new();
            assert_eq!(st.read(&mut src, &mut out, 300), 300, "t={t}");
            let at = (t as f64 * 44100.0) as usize * 2;
            let worst = out.iter().zip(&want[at..at + 600]).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            assert!(worst <= 2, "t={t}: diferença {worst}");
        }
        let p = peaks(&mut src, &st, 30);
        assert!(p.iter().all(|&v| v > 20), "{p:?}");
    }
    #[test]
    fn damaged_and_truncated_files_do_not_panic() {
        let f = file("aac_stereo.m4a");
        let mut bad = f.clone();
        let mid = bad.len() / 2;
        for b in &mut bad[mid..mid + 60] { *b ^= 0x5A; }
        let (_, out, _) = decode_all(&bad, true);
        assert!(out.len() > 44100 * 2);
        let _ = open_mp4(&mut Mem(&f[..f.len() * 2 / 3]));
        for cut in [0usize, 8, 40, 200, 1000] { let _ = open_mp4(&mut Mem(&f[..cut.min(f.len())])); let _ = open_adts(&mut Mem(&f[..cut.min(f.len())])); }
        let a = file("aac_adts.aac");
        let (_, out, _) = decode_all(&a[..a.len() / 2], false);
        assert!(out.len() > 22050);
    }
    #[test]
    fn music_app_path_through_open_audio() {
        let f = file("aac_stereo.m4a");
        let mut src = Mem(&f);
        let (m, mut a) = crate::open_audio(&mut src).expect("abre pela fachada");
        assert_eq!((a.format(), a.rate(), a.channels()), ("AAC", 44100, 2));
        assert_eq!(m.title, "Faixa AAC");
        a.seek(1.0);
        let mut out = Vec::new();
        assert_eq!(a.read(&mut src, &mut out, 100), 100);
        let adts = file("aac_adts.aac");
        assert_eq!(crate::open_audio(&mut Mem(&adts)).unwrap().1.format(), "AAC");
    }
}
#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn speed() {
        let f = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/aac_stereo.m4a")).unwrap();
        let t = std::time::Instant::now();
        for _ in 0..20 {
            let mut src = crate::Mem(&f);
            let (_, mut st) = super::open_mp4(&mut src).unwrap();
            let mut out = alloc::vec::Vec::new();
            while st.read(&mut src, &mut out, 4096) > 0 {}
        }
        let s = t.elapsed().as_secs_f64();
        std::println!("60 s de AAC 128k em {:.3} s = {:.0}x tempo real", s, 60.0 / s);
    }
}
