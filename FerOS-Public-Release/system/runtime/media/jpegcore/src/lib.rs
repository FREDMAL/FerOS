//! Decodificador JPEG para o Fer: **baseline e progressivo** (Huffman, 8 bits, cinza e YCbCr/RGB), com
//! - **reducao 1/2, 1/4 e 1/8 feita na propria IDCT** (uma foto de 12 Mpx vira miniatura sem nunca existir inteira na memoria),
//! - **rotacao EXIF** (fotos de celular em pe) e **miniatura EXIF** embutida (as fotos de camera ja trazem uma pronta),
//! - recusa o que nao sabe (aritmetico, 12 bits, CMYK) em vez de mostrar lixo.
//! `no_std` (usa `alloc`). Os pixels saem como `0xFFRRGGBB`.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::{vec, vec::Vec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NotJpeg,
    Corrupt,
    Unsupported,
    TooBig,
}

#[derive(Debug, Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub w: u32,
    pub h: u32,
    pub comps: u8,
    pub progressive: bool,
    /// 1..=8 como no EXIF (1 = normal)
    pub orientation: u8,
    /// (inicio, tamanho) da miniatura JPEG embutida no EXIF, em bytes do arquivo
    pub thumb: Option<(usize, usize)>,
}

const ZZ: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44,
    51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

fn be16(b: &[u8], o: usize) -> Option<usize> { Some((*b.get(o)? as usize) << 8 | *b.get(o + 1)? as usize) }

// ───────────────────────── EXIF ─────────────────────────

struct Exif { orientation: u8, thumb: Option<(usize, usize)> }

fn parse_exif(b: &[u8], seg: usize, len: usize) -> Option<Exif> {
    // b[seg..seg+len] = "Exif\0\0" + TIFF
    let t0 = seg + 6;
    let end = seg + len;
    if len < 14 || b.get(seg..seg + 6)? != b"Exif\0\0" { return None; }
    let le = match b.get(t0..t0 + 2)? { b"II" => true, b"MM" => false, _ => return None };
    let r16 = |o: usize| -> Option<usize> { let x = b.get(t0 + o..t0 + o + 2)?; Some(if le { u16::from_le_bytes([x[0], x[1]]) } else { u16::from_be_bytes([x[0], x[1]]) } as usize) };
    let r32 = |o: usize| -> Option<usize> { let x = b.get(t0 + o..t0 + o + 4)?; Some(if le { u32::from_le_bytes([x[0], x[1], x[2], x[3]]) } else { u32::from_be_bytes([x[0], x[1], x[2], x[3]]) } as usize) };
    if r16(2)? != 42 { return None; }
    let ifd0 = r32(4)?;
    let mut orientation = 1u8;
    let n = r16(ifd0)?;
    for i in 0..n.min(64) {
        let e = ifd0 + 2 + i * 12;
        if r16(e)? == 0x0112 { let v = r16(e + 8)?; if (1..=8).contains(&v) { orientation = v as u8; } }
    }
    let next = r32(ifd0 + 2 + n * 12).unwrap_or(0);
    let mut thumb = None;
    if next != 0 {
        if let Some(m) = r16(next) {
            let (mut off, mut size) = (None, None);
            for i in 0..m.min(64) {
                let e = next + 2 + i * 12;
                match r16(e) { Some(0x0201) => off = r32(e + 8), Some(0x0202) => size = r32(e + 8), _ => {} }
            }
            if let (Some(o), Some(s)) = (off, size) {
                let (a, z) = (t0 + o, t0 + o + s);
                if s > 4 && z <= end.min(b.len()) && b.get(a..a + 2) == Some(&[0xFF, 0xD8]) { thumb = Some((a, s)); }
            }
        }
    }
    Some(Exif { orientation, thumb })
}

// ───────────────────────── tabelas de Huffman e bits ─────────────────────────

#[derive(Clone)]
struct Huff {
    lut: [u16; 512],
    maxcode: [i32; 18],
    valptr: [i32; 17],
    mincode: [i32; 17],
    vals: [u8; 256],
    ok: bool,
}
impl Huff {
    fn empty() -> Huff { Huff { lut: [0; 512], maxcode: [-1; 18], valptr: [0; 17], mincode: [0; 17], vals: [0; 256], ok: false } }
    fn build(counts: &[u8], vals: &[u8]) -> Result<Huff, Error> {
        let mut h = Huff::empty();
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        if total > 256 || vals.len() < total { return Err(Error::Corrupt); }
        h.vals[..total].copy_from_slice(&vals[..total]);
        let (mut code, mut k) = (0i32, 0usize);
        for l in 1..=16usize {
            let c = counts[l - 1] as usize;
            h.valptr[l] = k as i32;
            h.mincode[l] = code;
            if c > 0 {
                if code + c as i32 > 1 << l { return Err(Error::Corrupt); }
                for i in 0..c {
                    if l <= 9 {
                        let base = ((code + i as i32) as usize) << (9 - l);
                        for f in 0..1usize << (9 - l) { h.lut[base + f] = ((l as u16) << 8) | h.vals[k + i] as u16; }
                    }
                }
                code += c as i32;
                k += c;
                h.maxcode[l] = code - 1;
            } else { h.maxcode[l] = -1; }
            code <<= 1;
        }
        h.ok = true;
        Ok(h)
    }
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    buf: u64,
    cnt: u32,
    /// achou um marcador (FF xx): daqui para frente so entram zeros
    marker: bool,
}
impl<'a> Bits<'a> {
    fn new(d: &'a [u8], pos: usize) -> Bits<'a> { Bits { d, pos, buf: 0, cnt: 0, marker: false } }
    fn fill(&mut self) {
        while self.cnt <= 48 {
            let mut byte = 0u8;
            if !self.marker {
                match self.d.get(self.pos) {
                    None => self.marker = true,
                    Some(&0xFF) => match self.d.get(self.pos + 1) {
                        Some(0) => { byte = 0xFF; self.pos += 2; }
                        Some(0xFF) => { self.pos += 1; continue; }
                        _ => self.marker = true,
                    },
                    Some(&b) => { byte = b; self.pos += 1; }
                }
            }
            self.buf |= (byte as u64) << (56 - self.cnt);
            self.cnt += 8;
        }
    }
    fn peek(&mut self, n: u32) -> u32 { if self.cnt < n { self.fill(); } (self.buf >> (64 - n)) as u32 }
    fn eat(&mut self, n: u32) { self.buf <<= n; self.cnt -= n; }
    fn bits(&mut self, n: u32) -> u32 { if n == 0 { return 0; } let v = self.peek(n); self.eat(n); v }
    fn bit(&mut self) -> bool { self.bits(1) != 0 }
    fn sym(&mut self, h: &Huff) -> Result<u8, Error> {
        let p = self.peek(16);
        let e = h.lut[(p >> 7) as usize];
        if e != 0 { self.eat((e >> 8) as u32); return Ok(e as u8); }
        for l in 10..=16usize {
            let c = (p >> (16 - l)) as i32;
            if h.maxcode[l] >= 0 && c <= h.maxcode[l] && c >= h.mincode[l] {
                self.eat(l as u32);
                return h.vals.get((h.valptr[l] + c - h.mincode[l]) as usize).copied().ok_or(Error::Corrupt);
            }
        }
        Err(Error::Corrupt)
    }
    fn extend(&mut self, s: u32) -> i32 {
        if s == 0 { return 0; }
        let v = self.bits(s) as i32;
        if v < 1 << (s - 1) { v - (1 << s) + 1 } else { v }
    }
    /// Descarta os bits que sobraram e passa por cima do RSTn.
    fn restart(&mut self) {
        self.buf = 0;
        self.cnt = 0;
        // o marcador pode ja ter sido visto (self.marker) ou ainda estar adiante
        let mut p = self.pos;
        while p + 1 < self.d.len() {
            if self.d[p] == 0xFF && (0xD0..=0xD7).contains(&self.d[p + 1]) { p += 2; break; }
            if self.d[p] == 0xFF && self.d[p + 1] != 0 && self.d[p + 1] != 0xFF { break; } // outro marcador: nao anda
            p += 1;
        }
        self.pos = p;
        self.marker = false;
    }
}

// ───────────────────────── estruturas do quadro ─────────────────────────

#[derive(Clone)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// lado do bloco reduzido (1, 2, 4 ou 8): componentes subamostrados usam o dobro para nao perder cor
    n: usize,
    bw: usize,
    bh: usize,
    /// blocos que realmente existem (sem o enchimento do MCU), para varreduras nao entrelacadas
    rw: usize,
    rh: usize,
    plane: Vec<u8>,
    coefs: Vec<i16>,
    nz: Vec<u64>,
    pred: i32,
    td: usize,
    ta: usize,
}

struct Frame {
    w: usize,
    h: usize,
    progressive: bool,
    comps: Vec<Comp>,
    hmax: usize,
    vmax: usize,
    mx: usize,
    my: usize,
}

struct Idct { n: usize, c: [[f32; 8]; 8] }
impl Idct {
    fn new(n: usize) -> Idct {
        let mut c = [[0f32; 8]; 8];
        let (nf, s) = (n as f32, libm::sqrtf(n as f32 / 8.0));
        for k in 0..n {
            for u in 0..n {
                let cu = if u == 0 { core::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
                c[k][u] = libm::sqrtf(2.0 / nf) * cu * libm::cosf((2 * k + 1) as f32 * u as f32 * core::f32::consts::PI / (2.0 * nf)) * s;
            }
        }
        Idct { n, c }
    }
    /// `f` = coeficientes ja multiplicados pela quantizacao (n x n, linha a linha). Escreve n x n bytes em `out` (passo `stride`).
    fn run(&self, f: &[f32; 64], rows: usize, cols: usize, out: &mut [u8], stride: usize) {
        let n = self.n;
        let mut tmp = [[0f32; 8]; 8];
        for u in 0..rows {
            for l in 0..n {
                let mut s = 0.0;
                for v in 0..cols { s += f[u * n + v] * self.c[l][v]; }
                tmp[u][l] = s;
            }
        }
        for k in 0..n {
            for l in 0..n {
                let mut s = 128.5;
                for u in 0..rows { s += self.c[k][u] * tmp[u][l]; }
                out[k * stride + l] = s.clamp(0.0, 255.0) as u8;
            }
        }
    }
}

struct Dec<'a> {
    b: &'a [u8],
    scale: usize,
    n: usize,
    q: [[u16; 64]; 4],
    dc: [Huff; 4],
    ac: [Huff; 4],
    dri: usize,
    adobe: Option<u8>,
    exif: Option<Exif>,
    frame: Option<Frame>,
    coef_mode: bool,
    idcts: [Idct; 4],
}

impl<'a> Dec<'a> {
    fn new(b: &'a [u8], scale: usize) -> Dec<'a> {
        let n = 8 / scale;
        Dec { b, scale, n, q: [[1; 64]; 4], dc: [Huff::empty(), Huff::empty(), Huff::empty(), Huff::empty()], ac: [Huff::empty(), Huff::empty(), Huff::empty(), Huff::empty()], dri: 0, adobe: None, exif: None, frame: None, coef_mode: false, idcts: [Idct::new(1), Idct::new(2), Idct::new(4), Idct::new(8)] }
    }

    fn sof(&mut self, seg: &[u8], progressive: bool, pixel_cap: u64) -> Result<(), Error> {
        if self.frame.is_some() { return Err(Error::Unsupported); }
        if seg.len() < 6 || seg[0] != 8 { return Err(Error::Unsupported); }
        let (h, w, nc) = (be16(seg, 1).ok_or(Error::Corrupt)?, be16(seg, 3).ok_or(Error::Corrupt)?, seg[5] as usize);
        if w == 0 || h == 0 || !(nc == 1 || nc == 3) || seg.len() < 6 + nc * 3 { return Err(if nc == 4 { Error::Unsupported } else { Error::Corrupt }); }
        if (w as u64) * (h as u64) > pixel_cap { return Err(Error::TooBig); }
        let mut comps = Vec::new();
        for i in 0..nc {
            let (id, hv, tq) = (seg[6 + i * 3], seg[7 + i * 3], seg[8 + i * 3] as usize);
            let (ch, cv) = ((hv >> 4) as usize, (hv & 15) as usize);
            if !(1..=4).contains(&ch) || !(1..=4).contains(&cv) || tq > 3 { return Err(Error::Corrupt); }
            comps.push(Comp { id, h: ch, v: cv, tq, n: 0, bw: 0, bh: 0, rw: 0, rh: 0, plane: Vec::new(), coefs: Vec::new(), nz: Vec::new(), pred: 0, td: 0, ta: 0 });
        }
        let hmax = comps.iter().map(|c| c.h).max().unwrap();
        let vmax = comps.iter().map(|c| c.v).max().unwrap();
        let (mx, my) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
        let n0 = self.n;
        for c in comps.iter_mut() {
            let (rh, rv) = (if hmax % c.h == 0 { hmax / c.h } else { 1 }, if vmax % c.v == 0 { vmax / c.v } else { 1 });
            let r = if rh == rv { rh } else { 1 };
            c.n = if matches!(n0 * r, 1 | 2 | 4 | 8) { n0 * r } else { n0 };
            c.bw = mx * c.h;
            c.bh = my * c.v;
            c.rw = (w * c.h).div_ceil(hmax).div_ceil(8);
            c.rh = (h * c.v).div_ceil(vmax).div_ceil(8);
        }
        self.frame = Some(Frame { w, h, progressive, comps, hmax, vmax, mx, my });
        Ok(())
    }

    fn alloc_planes(&mut self) -> Result<(), Error> {
        let f = self.frame.as_mut().ok_or(Error::Corrupt)?;
        for c in f.comps.iter_mut() {
            if c.plane.is_empty() { c.plane = vec![0u8; c.bw * c.n * c.bh * c.n]; }
        }
        Ok(())
    }
    fn alloc_coefs(&mut self) {
        if let Some(f) = self.frame.as_mut() {
            for c in f.comps.iter_mut() {
                if c.coefs.is_empty() { c.coefs = vec![0i16; c.bw * c.bh * c.n * c.n]; c.nz = vec![0u64; c.bw * c.bh]; }
            }
        }
    }

    fn block_to_plane(&mut self, ci: usize, bx: usize, by: usize, blk: &[i32; 64]) {
        // `blk` = coeficientes (n x n) ja DEquantizados
        let c = &mut self.frame.as_mut().unwrap().comps[ci];
        let n = c.n;
        let idct = &self.idcts[n.trailing_zeros() as usize];
        let stride = c.bw * n;
        let o = by * n * stride + bx * n;
        let mut f = [0f32; 64];
        let (mut rows, mut cols) = (0, 0);
        for u in 0..n { for v in 0..n { let x = blk[u * n + v]; if x != 0 { f[u * n + v] = x as f32; rows = rows.max(u + 1); cols = cols.max(v + 1); } } }
        if rows == 0 { for k in 0..n { for l in 0..n { c.plane[o + k * stride + l] = 128; } } return; }
        if rows == 1 && cols == 1 {
            // so o DC: bloco liso
            let v = (f[0] * idct.c[0][0] * idct.c[0][0] + 128.5).clamp(0.0, 255.0) as u8;
            for k in 0..n { for l in 0..n { c.plane[o + k * stride + l] = v; } }
            return;
        }
        idct.run(&f, rows, cols, &mut c.plane[o..], stride);
    }

    fn sos(&mut self, pos: usize, seglen: usize) -> Result<usize, Error> {
        let b = self.b;
        let seg = b.get(pos + 2..pos + seglen).ok_or(Error::Corrupt)?;
        let ns = *seg.first().ok_or(Error::Corrupt)? as usize;
        if ns == 0 || ns > 4 || seg.len() < 1 + ns * 2 + 3 { return Err(Error::Corrupt); }
        let f = self.frame.as_mut().ok_or(Error::Corrupt)?;
        let mut idx = Vec::new();
        for i in 0..ns {
            let (cid, t) = (seg[1 + i * 2], seg[2 + i * 2]);
            let ci = f.comps.iter().position(|c| c.id == cid).ok_or(Error::Corrupt)?;
            f.comps[ci].td = (t >> 4) as usize & 3;
            f.comps[ci].ta = (t & 15) as usize & 3;
            idx.push(ci);
        }
        let (ss, se, a) = (seg[1 + ns * 2] as usize, seg[2 + ns * 2] as usize, seg[3 + ns * 2]);
        let (ah, al) = ((a >> 4) as u32, (a & 15) as u32);
        let progressive = f.progressive;
        let interleaved_all = ns == f.comps.len();
        if !progressive && !self.coef_mode && !interleaved_all { self.coef_mode = true; }
        if progressive { self.coef_mode = true; }
        if self.coef_mode { self.alloc_coefs(); } else { self.alloc_planes()?; }
        if progressive { if se > 63 || ss > se || (ss == 0 && se != 0) || (ss > 0 && ns != 1) { return Err(Error::Corrupt); } }
        let mut br = Bits::new(b, pos + seglen);
        self.scan(&mut br, &idx, ss, if progressive { se } else { 63 }, ah, al, progressive)?;
        Ok(br.pos)
    }

    fn scan(&mut self, br: &mut Bits, idx: &[usize], ss: usize, se: usize, ah: u32, al: u32, progressive: bool) -> Result<(), Error> {
        let (mx, my) = { let f = self.frame.as_ref().unwrap(); (f.mx, f.my) };
        for &ci in idx { self.frame.as_mut().unwrap().comps[ci].pred = 0; }
        let mut eobrun = 0u32;
        let (total, single) = if idx.len() == 1 {
            let c = &self.frame.as_ref().unwrap().comps[idx[0]];
            (c.rw * c.rh, true)
        } else { (mx * my, false) };
        let mut count = 0usize;
        for m in 0..total {
            if self.dri > 0 && count > 0 && count % self.dri == 0 {
                br.restart();
                for &ci in idx { self.frame.as_mut().unwrap().comps[ci].pred = 0; }
                eobrun = 0;
            }
            count += 1;
            if single {
                let ci = idx[0];
                let rw = self.frame.as_ref().unwrap().comps[ci].rw;
                self.decode_one(br, ci, m % rw, m / rw, ss, se, ah, al, progressive, &mut eobrun)?;
            } else {
                let (x, y) = (m % mx, m / mx);
                for &ci in idx {
                    let (ch, cv) = { let c = &self.frame.as_ref().unwrap().comps[ci]; (c.h, c.v) };
                    for v in 0..cv { for h in 0..ch { self.decode_one(br, ci, x * ch + h, y * cv + v, ss, se, ah, al, progressive, &mut eobrun)?; } }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_one(&mut self, br: &mut Bits, ci: usize, bx: usize, by: usize, ss: usize, se: usize, ah: u32, al: u32, progressive: bool, eobrun: &mut u32) -> Result<(), Error> {
        let (td, ta, tq, bw, n) = { let c = &self.frame.as_ref().unwrap().comps[ci]; (c.td, c.ta, c.tq, c.bw, c.n) };
        let bi = by * bw + bx;
        if !progressive {
            if !self.dc[td].ok || !self.ac[ta].ok { return Err(Error::Corrupt); }
            let mut blk = [0i32; 64];
            let t = br.sym(&self.dc[td])? as u32;
            if t > 11 { return Err(Error::Corrupt); }
            let diff = br.extend(t);
            let c = &mut self.frame.as_mut().unwrap().comps[ci];
            c.pred += diff;
            let pred = c.pred;
            let q = &self.q[tq];
            blk[0] = pred * q[0] as i32;
            let mut k = 1;
            while k < 64 {
                let rs = br.sym(&self.ac[ta])?;
                let (r, s) = ((rs >> 4) as usize, (rs & 15) as u32);
                if s == 0 { if r == 15 { k += 16; continue; } break; }
                k += r;
                if k > 63 { return Err(Error::Corrupt); }
                let v = br.extend(s);
                let pos = ZZ[k] as usize;
                if (pos >> 3) < n && (pos & 7) < n { blk[(pos >> 3) * n + (pos & 7)] = v * q[k] as i32; }
                k += 1;
            }
            if self.coef_mode {
                let c = &mut self.frame.as_mut().unwrap().comps[ci];
                for i in 0..n * n { c.coefs[bi * n * n + i] = blk[i].clamp(-32768, 32767) as i16; }
                // (baseline em varias varreduras: ja vem dequantizado)
            } else if bx < bw && by < self.frame.as_ref().unwrap().comps[ci].bh { self.block_to_plane(ci, bx, by, &blk); }
            return Ok(());
        }
        // ---- progressivo ----
        let c = &mut self.frame.as_mut().unwrap().comps[ci];
        let base = bi * n * n;
        if ss == 0 {
            if ah == 0 {
                if !self.dc[td].ok { return Err(Error::Corrupt); }
                let t = br.sym(&self.dc[td])? as u32;
                if t > 11 { return Err(Error::Corrupt); }
                c.pred += br.extend(t);
                c.coefs[base] = ((c.pred << al).clamp(-32768, 32767)) as i16;
            } else if br.bit() {
                c.coefs[base] |= (1 << al) as i16;
            }
            return Ok(());
        }
        if !self.ac[ta].ok { return Err(Error::Corrupt); }
        let nzp = &mut c.nz[bi];
        let put = |coefs: &mut [i16], pos: usize, v: i32| { if (pos >> 3) < n && (pos & 7) < n { coefs[base + (pos >> 3) * n + (pos & 7)] = v.clamp(-32768, 32767) as i16; } };
        if ah == 0 {
            if *eobrun > 0 { *eobrun -= 1; return Ok(()); }
            let mut k = ss;
            while k <= se {
                let rs = br.sym(&self.ac[ta])?;
                let (r, s) = ((rs >> 4) as usize, (rs & 15) as u32);
                if s == 0 {
                    if r < 15 { *eobrun = (1 << r) - 1; if r > 0 { *eobrun += br.bits(r as u32); } break; }
                    k += 16;
                    continue;
                }
                k += r;
                if k > 63 { return Err(Error::Corrupt); }
                let v = br.extend(s);
                let pos = ZZ[k] as usize;
                put(&mut c.coefs, pos, v << al);
                *nzp |= 1u64 << pos;
                k += 1;
            }
            return Ok(());
        }
        // refinamento de AC
        let (p1, m1) = (1i32 << al, -1i32 << al);
        let mut k = ss;
        let refine = |br: &mut Bits, coefs: &mut [i16], nzp: &u64, pos: usize| {
            if br.bit() && (pos >> 3) < n && (pos & 7) < n && nzp & (1u64 << pos) != 0 {
                let i = base + (pos >> 3) * n + (pos & 7);
                let cv = coefs[i] as i32;
                if cv & p1 == 0 { coefs[i] = (if cv >= 0 { cv + p1 } else { cv + m1 }) as i16; }
            }
        };
        if *eobrun == 0 {
            while k <= se {
                let rs = br.sym(&self.ac[ta])?;
                let (mut r, s) = ((rs >> 4) as i32, (rs & 15) as u32);
                let mut val = 0;
                if s != 0 { val = if br.bit() { p1 } else { m1 }; } else if r != 15 {
                    *eobrun = 1 << r;
                    if r > 0 { *eobrun += br.bits(r as u32); }
                    break;
                }
                while k <= se {
                    let pos = ZZ[k] as usize;
                    if *nzp & (1u64 << pos) != 0 { refine(br, &mut c.coefs, nzp, pos); } else { r -= 1; if r < 0 { break; } }
                    k += 1;
                }
                if s != 0 && k <= se { let pos = ZZ[k] as usize; put(&mut c.coefs, pos, val); *nzp |= 1u64 << pos; }
                k += 1;
            }
        }
        if *eobrun > 0 {
            while k <= se { let pos = ZZ[k] as usize; if *nzp & (1u64 << pos) != 0 { refine(br, &mut c.coefs, nzp, pos); } k += 1; }
            *eobrun -= 1;
        }
        Ok(())
    }

    /// Passa os coeficientes guardados (progressivo / varreduras separadas) para os planos.
    fn finish_coefs(&mut self) -> Result<(), Error> {
        self.alloc_planes()?;
        let progressive = self.frame.as_ref().unwrap().progressive;
        let ncomp = self.frame.as_ref().unwrap().comps.len();
        for ci in 0..ncomp {
            let (bw, bh, tq, n) = { let c = &self.frame.as_ref().unwrap().comps[ci]; (c.bw, c.bh, c.tq, c.n) };
            let mut qn = [1i32; 64];
            for k in 0..64 { let p = ZZ[k] as usize; if (p >> 3) < n && (p & 7) < n { qn[(p >> 3) * n + (p & 7)] = self.q[tq][k] as i32; } }
            for by in 0..bh {
                for bx in 0..bw {
                    let mut blk = [0i32; 64];
                    {
                        let c = &self.frame.as_ref().unwrap().comps[ci];
                        let o = (by * bw + bx) * n * n;
                        for i in 0..n * n { blk[i] = c.coefs[o + i] as i32 * if progressive { qn[i] } else { 1 }; }
                    }
                    self.block_to_plane(ci, bx, by, &blk);
                }
            }
            let c = &mut self.frame.as_mut().unwrap().comps[ci];
            c.coefs = Vec::new();
            c.nz = Vec::new();
        }
        Ok(())
    }

    fn run(&mut self, pixel_cap: u64) -> Result<(), Error> {
        let b = self.b;
        if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 { return Err(Error::NotJpeg); }
        let mut p = 2usize;
        let mut scans = 0;
        loop {
            // acha o proximo marcador
            while p < b.len() && b[p] != 0xFF { p += 1; }
            while p < b.len() && b[p] == 0xFF { p += 1; }
            if p >= b.len() { break; }
            let m = b[p];
            p += 1;
            if m == 0xD9 { break; }
            if m == 0 || (0xD0..=0xD8).contains(&m) || m == 0x01 { continue; }
            let len = be16(b, p).ok_or(Error::Corrupt)?;
            if len < 2 || p + len > b.len() { if m == 0xDA { return Err(Error::Corrupt); } break; }
            let seg = &b[p + 2..p + len];
            match m {
                0xDB => {
                    let mut i = 0;
                    while i < seg.len() {
                        let (pq, t) = (seg[i] >> 4, (seg[i] & 15) as usize);
                        i += 1;
                        if t > 3 { return Err(Error::Corrupt); }
                        for k in 0..64 {
                            let v = if pq == 0 { *seg.get(i).ok_or(Error::Corrupt)? as u16 } else { be16(seg, i).ok_or(Error::Corrupt)? as u16 };
                            i += if pq == 0 { 1 } else { 2 };
                            self.q[t][k] = v;
                        }
                    }
                }
                0xC4 => {
                    let mut i = 0;
                    while i + 17 <= seg.len() {
                        let (tc, th) = (seg[i] >> 4, (seg[i] & 15) as usize);
                        if th > 3 || tc > 1 { return Err(Error::Corrupt); }
                        let counts = &seg[i + 1..i + 17];
                        let total: usize = counts.iter().map(|&c| c as usize).sum();
                        let vals = seg.get(i + 17..i + 17 + total).ok_or(Error::Corrupt)?;
                        let h = Huff::build(counts, vals)?;
                        if tc == 0 { self.dc[th] = h; } else { self.ac[th] = h; }
                        i += 17 + total;
                    }
                }
                0xDD => { self.dri = be16(seg, 0).ok_or(Error::Corrupt)?; }
                0xC0 | 0xC1 => self.sof(seg, false, pixel_cap)?,
                0xC2 => self.sof(seg, true, pixel_cap)?,
                0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(Error::Unsupported),
                0xE1 => { if self.exif.is_none() { self.exif = parse_exif(b, p + 2, seg.len()); } }
                0xEE => { if seg.len() >= 12 && &seg[0..5] == b"Adobe" { self.adobe = Some(seg[11]); } }
                0xDA => {
                    let end = self.sos(p, len)?;
                    scans += 1;
                    p = end;
                    continue;
                }
                _ => {}
            }
            p += len;
        }
        if self.frame.is_none() || scans == 0 { return Err(Error::Corrupt); }
        if self.coef_mode { self.finish_coefs()?; }
        Ok(())
    }

    fn to_rgb(&self) -> Result<Image, Error> {
        let f = self.frame.as_ref().ok_or(Error::Corrupt)?;
        let s = self.scale;
        let (ow, oh) = (f.w.div_ceil(s), f.h.div_ceil(s));
        let n = self.n;
        let mut px = vec![0u32; ow * oh];
        let _ = n;
        let ncomp = f.comps.len();
        let rgb_direct = ncomp == 3 && (self.adobe == Some(0) || (self.adobe.is_none() && f.comps[0].id == b'R' && f.comps[1].id == b'G' && f.comps[2].id == b'B'));
        // amostragem com interpolacao linear (equivale ao "fancy upsampling" do libjpeg nos casos 2x1 e 2x2)
        let axis = |len: usize, num: usize, den: usize, inl: usize| -> Vec<(usize, usize, i32)> {
            (0..len).map(|x| {
                if num == den { return (x.min(inl - 1), x.min(inl - 1), 0); }
                let fx = ((2 * x + 1) * num) as f32 / (2 * den) as f32 - 0.5;
                if fx <= 0.0 { return (0, 0, 0); }
                let x0 = (fx as usize).min(inl - 1);
                (x0, (x0 + 1).min(inl - 1), (((fx - x0 as f32) * 256.0) as i32).clamp(0, 256))
            }).collect()
        };
        let maps: Vec<(Vec<(usize, usize, i32)>, Vec<(usize, usize, i32)>, usize)> = f.comps.iter().map(|c| {
            let (num_x, den_x, num_y, den_y) = (c.n * c.h, n * f.hmax, c.n * c.v, n * f.vmax);
            let (iw, ih) = ((ow * num_x).div_ceil(den_x).min(c.bw * c.n), (oh * num_y).div_ceil(den_y).min(c.bh * c.n));
            (axis(ow, num_x, den_x, iw.max(1)), axis(oh, num_y, den_y, ih.max(1)), c.bw * c.n)
        }).collect();
        let samp = |ci: usize, x: usize, y: usize| -> i32 {
            let (ax, ay, stride) = &maps[ci];
            let ((x0, x1, wx), (y0, y1, wy)) = (ax[x], ay[y]);
            let pl = &f.comps[ci].plane;
            let top = pl[y0 * stride + x0] as i32 * (256 - wx) + pl[y0 * stride + x1] as i32 * wx;
            if wy == 0 { return (top + 128) >> 8; }
            let bot = pl[y1 * stride + x0] as i32 * (256 - wx) + pl[y1 * stride + x1] as i32 * wx;
            ((top * (256 - wy) + bot * wy) + 32768) >> 16
        };
        for y in 0..oh {
            for x in 0..ow {
                let v = if ncomp == 1 {
                    let g = samp(0, x, y) as u32;
                    g * 0x0001_0101
                } else {
                    let (a, b, c) = (samp(0, x, y), samp(1, x, y), samp(2, x, y));
                    let (r, g, bl) = if rgb_direct { (a, b, c) } else {
                        let (cb, cr) = (b - 128, c - 128);
                        (a + ((91881 * cr + 32768) >> 16), a - ((22554 * cb + 46802 * cr + 32768) >> 16), a + ((116130 * cb + 32768) >> 16))
                    };
                    (r.clamp(0, 255) as u32) << 16 | (g.clamp(0, 255) as u32) << 8 | bl.clamp(0, 255) as u32
                };
                px[y * ow + x] = 0xFF00_0000 | v;
            }
        }
        Ok(Image { w: ow as u32, h: oh as u32, px })
    }
}

/// Aplica a orientacao EXIF (1..=8) e devolve a imagem ja "em pe".
pub fn orient(img: Image, o: u8) -> Image {
    if !(2..=8).contains(&o) { return img; }
    let (w, h) = (img.w as usize, img.h as usize);
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                _ => (y, w - 1 - x),
            };
            out[dy * nw + dx] = img.px[y * w + x];
        }
    }
    Image { w: nw as u32, h: nh as u32, px: out }
}

/// Reduz por media de area para caber em `max_w` x `max_h` (nunca amplia).
pub fn fit_down(img: Image, max_w: u32, max_h: u32) -> Image {
    let (w, h) = (img.w as usize, img.h as usize);
    let k = (max_w as f32 / w as f32).min(max_h as f32 / h as f32);
    if k >= 1.0 || w == 0 || h == 0 { return img; }
    let nw = ((w as f32 * k) as usize).max(1);
    let nh = ((h as f32 * k) as usize).max(1);
    let mut out = vec![0u32; nw * nh];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1).min(h));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1).min(w));
            let (mut r, mut g, mut b, mut c) = (0u32, 0u32, 0u32, 0u32);
            for yy in y0..y1 { for xx in x0..x1 { let p = img.px[yy * w + xx]; r += p >> 16 & 255; g += p >> 8 & 255; b += p & 255; c += 1; } }
            out[y * nw + x] = 0xFF00_0000 | (r / c) << 16 | (g / c) << 8 | b / c;
        }
    }
    Image { w: nw as u32, h: nh as u32, px: out }
}

fn scan_headers(b: &[u8]) -> Result<Info, Error> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 { return Err(Error::NotJpeg); }
    let mut p = 2usize;
    let (mut orientation, mut thumb) = (1u8, None);
    // arquivo cortado antes do SOF: se ja achamos a miniatura EXIF, devolvemos so ela (largura/altura 0 = desconhecidas)
    let partial = |orientation: u8, thumb: Option<(usize, usize)>| if thumb.is_some() { Ok(Info { w: 0, h: 0, comps: 0, progressive: false, orientation, thumb }) } else { Err(Error::Corrupt) };
    while p + 4 <= b.len() {
        if b[p] != 0xFF { p += 1; continue; }
        let m = b[p + 1];
        if m == 0xFF || m == 0 || (0xD0..=0xD8).contains(&m) || m == 0x01 { p += if m == 0xFF { 1 } else { 2 }; continue; }
        if m == 0xD9 || m == 0xDA { break; }
        let Some(len) = be16(b, p + 2).filter(|&l| l >= 2) else { return partial(orientation, thumb) };
        let Some(seg) = b.get(p + 4..p + 2 + len) else { return partial(orientation, thumb) };
        match m {
            0xE1 => { if let Some(e) = parse_exif(b, p + 4, seg.len()) { orientation = e.orientation; thumb = e.thumb; } }
            0xC0..=0xC2 => {
                if seg.len() < 6 { return Err(Error::Corrupt); }
                return Ok(Info { h: be16(seg, 1).unwrap() as u32, w: be16(seg, 3).unwrap() as u32, comps: seg[5], progressive: m == 0xC2, orientation, thumb });
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(Error::Unsupported),
            _ => {}
        }
        p += 2 + len;
    }
    partial(orientation, thumb)
}

/// Tamanho, orientacao e miniatura EXIF, lendo so os cabecalhos (o arquivo pode ser so o comeco: ~64 KiB bastam).
pub fn info(b: &[u8]) -> Result<Info, Error> { scan_headers(b) }

/// Decodifica com reducao `scale` (1, 2, 4 ou 8) e SEM aplicar a orientacao. `pixel_cap` = limite de pixels da imagem de entrada.
pub fn decode_scaled(b: &[u8], scale: usize, pixel_cap: u64) -> Result<(Image, u8), Error> {
    if !matches!(scale, 1 | 2 | 4 | 8) { return Err(Error::Unsupported); }
    let mut d = Dec::new(b, scale);
    d.run(pixel_cap)?;
    let img = d.to_rgb()?;
    let o = d.exif.as_ref().map_or(1, |e| e.orientation);
    Ok((img, o))
}

/// Maior reducao (1/2/4/8) que ainda deixa a imagem com pelo menos o tamanho final (`k` = fator de encolhimento desejado, 0..1).
pub fn best_scale(w: u32, h: u32, max_w: u32, max_h: u32) -> usize {
    let k = (max_w as f32 / w.max(1) as f32).min(max_h as f32 / h.max(1) as f32);
    let mut s = 1;
    while s < 8 && k * (2 * s) as f32 <= 1.0 { s *= 2; }
    s
}

/// Decodifica ja na orientacao certa e reduzida para caber em `max_w` x `max_h`. Usa a reducao na IDCT quando ajuda.
/// `pixel_cap` limita a imagem de ENTRADA (ex.: 40_000_000 para fotos de 40 Mpx).
pub fn decode(b: &[u8], max_w: u32, max_h: u32, pixel_cap: u64) -> Result<Image, Error> {
    let inf = scan_headers(b)?;
    if inf.w == 0 || inf.h == 0 { return Err(Error::Corrupt); }
    let (ow, oh) = if inf.orientation >= 5 { (inf.h, inf.w) } else { (inf.w, inf.h) };
    let s = best_scale(ow, oh, max_w, max_h);
    let (img, o) = decode_scaled(b, s, pixel_cap)?;
    Ok(fit_down(orient(img, o), max_w, max_h))
}

/// Miniatura para o Arquivos: usa a miniatura EXIF se houver (rapida), senao reduz a foto. `b` pode ser o arquivo inteiro.
pub fn thumbnail(b: &[u8], max: u32, pixel_cap: u64) -> Result<Image, Error> {
    let inf = scan_headers(b)?;
    if let Some((o, n)) = inf.thumb {
        if let Some(t) = b.get(o..o + n) {
            if let Ok(img) = decode(t, max, max, 4_000_000) {
                // a miniatura vem na mesma posicao do sensor: aplica a orientacao da foto (a dela mesma e ignorada)
                let (img0, _) = match decode_scaled(t, best_scale_of(t, max), 4_000_000) { Ok(x) => x, Err(_) => (img, 1) };
                return Ok(fit_down(orient(img0, inf.orientation), max, max));
            }
        }
    }
    decode(b, max, max, pixel_cap)
}

fn best_scale_of(t: &[u8], max: u32) -> usize { scan_headers(t).map_or(1, |i| best_scale(i.w, i.h, max, max)) }

#[cfg(test)]
mod tests;
