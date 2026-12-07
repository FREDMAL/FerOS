//! Decodificador **Vorbis I** próprio (especificação da Xiph.org), dentro de Ogg (`.ogg`/`.oga`).
//!
//! Implementa os três cabeçalhos (identificação, comentários, setup), codebooks Huffman com quantização vetorial
//! (lookup 1 e 2), floor 1, residue 0/1/2, acoplamento quadrado polar, IMDCT rápida (DCT-IV por FFT complexa de N/4),
//! janelas Vorbis com troca de bloco curto/longo e overlap-add. Saída: PCM 16 bits estéreo (mono duplicado; 3 a 8
//! canais mixados como no ffmpeg). Floor 0 (só usado por codificadores anteriores ao libvorbis 1.0) não é suportado.
//!
//! Conferido contra o PCM que o ffmpeg decodifica dos mesmos arquivos (`tools/vectors/audio-vectors.sh`).
use crate::ogg::{self, PageHeader, FLAG_CONTINUED};
use crate::{Meta, Source};
use alloc::vec;
use alloc::vec::Vec;

// ───────────────────────── bits (LSB primeiro) ─────────────────────────
pub(crate) struct Br<'a> { d: &'a [u8], pos: usize }
impl<'a> Br<'a> {
    pub(crate) fn new(d: &'a [u8]) -> Br<'a> { Br { d, pos: 0 } }
    #[inline]
    fn bits(&mut self, n: u32) -> Option<u32> {
        if n == 0 { return Some(0); }
        if self.pos + n as usize > self.d.len() * 8 { self.pos = self.d.len() * 8; return None; }
        let mut v: u64 = 0;
        let mut got = 0u32;
        while got < n {
            let (byte, bit) = (self.pos >> 3, (self.pos & 7) as u32);
            let take = (8 - bit).min(n - got);
            v |= (((self.d[byte] >> bit) as u64) & ((1u64 << take) - 1)) << got;
            got += take;
            self.pos += take as usize;
        }
        Some(v as u32)
    }
    #[inline]
    fn flag(&mut self) -> Option<bool> { self.bits(1).map(|b| b == 1) }
    /// Até 16 bits seguintes sem consumir (zeros depois do fim) e quantos existem de verdade.
    #[inline]
    fn peek16(&self) -> (u32, usize) {
        let (byte, bit) = (self.pos >> 3, self.pos & 7);
        let mut v: u32 = 0;
        for i in 0..3 { if let Some(&b) = self.d.get(byte + i) { v |= (b as u32) << (8 * i); } }
        ((v >> bit) & 0xFFFF, (self.d.len() * 8).saturating_sub(self.pos).min(16))
    }
}

fn ilog(x: u32) -> u32 { 32 - x.leading_zeros() }

fn float32_unpack(x: u32) -> f32 {
    let mut m = (x & 0x1f_ffff) as f64;
    if x & 0x8000_0000 != 0 { m = -m; }
    let e = ((x & 0x7fe0_0000) >> 21) as i32;
    (m * libm::pow(2.0, (e - 788) as f64)) as f32
}

fn lookup1_values(entries: u32, dims: u32) -> u32 {
    // maior r com r^dims <= entries
    let mut r = libm::floor(libm::pow(entries as f64, 1.0 / dims as f64)) as u32;
    let pow = |b: u32| (0..dims).try_fold(1u64, |a, _| a.checked_mul(b as u64)).unwrap_or(u64::MAX);
    while pow(r + 1) <= entries as u64 { r += 1; }
    while r > 0 && pow(r) > entries as u64 { r -= 1; }
    r
}

// ───────────────────────── codebooks ─────────────────────────
const NONE: i32 = i32::MIN;
const FAST: u32 = 10;

struct Book {
    dims: usize,
    /// Árvore: filhos (>= 0 nó, < 0 folha `-(entrada+1)`, `NONE` vazio).
    tree: Vec<[i32; 2]>,
    /// Atalho para códigos de até `FAST` bits: índice = próximos bits (LSB primeiro); (entrada+1, tamanho) ou 0.
    fast: Vec<(u32, u8)>,
    single: Option<u32>,
    /// Vetores já calculados (`entradas * dims`) quando o livro tem lookup.
    vq: Vec<f32>,
}

impl Book {
    fn parse(br: &mut Br) -> Option<Book> {
        if br.bits(24)? != 0x56_4342 { return None; }
        let dims = br.bits(16)? as usize;
        let entries = br.bits(24)? as usize;
        if dims == 0 || entries == 0 || entries > 1 << 20 { return None; }
        let mut lens = vec![0u8; entries];
        if !br.flag()? {
            let sparse = br.flag()?;
            for l in lens.iter_mut() {
                if !sparse || br.flag()? { *l = br.bits(5)? as u8 + 1; }
            }
        } else {
            let mut cur = 0usize;
            let mut len = br.bits(5)? + 1;
            while cur < entries {
                let n = br.bits(ilog((entries - cur) as u32))? as usize;
                if cur + n > entries || len > 32 { return None; }
                lens[cur..cur + n].fill(len as u8);
                cur += n;
                len += 1;
            }
        }
        let lookup = br.bits(4)?;
        let mut vq = Vec::new();
        match lookup {
            0 => {}
            1 | 2 => {
                let min = float32_unpack(br.bits(32)?);
                let delta = float32_unpack(br.bits(32)?);
                let vbits = br.bits(4)? + 1;
                let seq = br.flag()?;
                let nvals = if lookup == 1 { lookup1_values(entries as u32, dims as u32) as usize } else { entries.checked_mul(dims)? };
                if nvals > 1 << 22 { return None; }
                let mut mult = Vec::with_capacity(nvals);
                for _ in 0..nvals { mult.push(br.bits(vbits)?); }
                if entries.checked_mul(dims)? > 1 << 22 { return None; }
                vq = vec![0f32; entries * dims];
                for e in 0..entries {
                    let mut last = 0f32;
                    let mut div = 1usize;
                    for i in 0..dims {
                        let off = if lookup == 1 { (e / div) % nvals.max(1) } else { e * dims + i };
                        let v = *mult.get(off)? as f32 * delta + min + last;
                        vq[e * dims + i] = v;
                        if seq { last = v; }
                        if lookup == 1 { div = div.saturating_mul(nvals.max(1)); }
                    }
                }
            }
            _ => return None,
        }
        let mut b = Book { dims, tree: vec![[NONE, NONE]], fast: vec![(0, 0); 1 << FAST], single: None, vq };
        b.build(&lens)?;
        Some(b)
    }

    /// Códigos de Huffman canônicos do Vorbis (algoritmo `_make_words` do libvorbis).
    fn build(&mut self, lens: &[u8]) -> Option<()> {
        let used: Vec<usize> = (0..lens.len()).filter(|&i| lens[i] > 0).collect();
        if used.len() == 1 { self.single = Some(used[0] as u32); }
        let mut marker = [0u32; 33];
        for &i in &used {
            let len = lens[i] as usize;
            let entry = marker[len];
            if len < 32 && (entry >> len) != 0 { return None; } // códigos demais para os tamanhos
            self.insert(entry, len, i as u32)?;
            for j in (1..=len).rev() {
                if marker[j] & 1 != 0 {
                    if j == 1 { marker[1] += 1; } else { marker[j] = marker[j - 1] << 1; }
                    break;
                }
                marker[j] += 1;
            }
            let mut e = entry;
            for j in len + 1..33 {
                if (marker[j] >> 1) == e { e = marker[j]; marker[j] = marker[j - 1] << 1; } else { break; }
            }
        }
        Some(())
    }
    fn insert(&mut self, code: u32, len: usize, entry: u32) -> Option<()> {
        let mut node = 0usize;
        for k in (0..len).rev() {
            let bit = ((code >> k) & 1) as usize;
            if k == 0 {
                if self.tree[node][bit] != NONE { return None; }
                self.tree[node][bit] = -(entry as i32 + 1);
            } else {
                let c = self.tree[node][bit];
                if c == NONE {
                    self.tree.push([NONE, NONE]);
                    let n = self.tree.len() as i32 - 1;
                    self.tree[node][bit] = n;
                    node = n as usize;
                } else if c < 0 { return None; } else { node = c as usize; }
            }
        }
        if len as u32 <= FAST {
            // bits lidos em ordem = código do bit mais alto ao mais baixo: no "peek" (LSB primeiro) ficam invertidos
            let mut rev = 0u32;
            for k in 0..len { rev |= ((code >> (len - 1 - k)) & 1) << k; }
            let step = 1usize << len;
            let mut i = rev as usize;
            while i < 1 << FAST { self.fast[i] = (entry + 1, len as u8); i += step; }
        }
        Some(())
    }

    #[inline]
    fn scalar(&self, br: &mut Br) -> Option<u32> {
        let (v, avail) = br.peek16();
        let (e, l) = self.fast[(v & ((1 << FAST) - 1)) as usize];
        if e != 0 && l as usize <= avail { br.pos += l as usize; return Some(e - 1); }
        let mut node = 0usize;
        loop {
            let bit = br.bits(1)? as usize;
            let c = self.tree[node][bit];
            if c == NONE { return self.single; }
            if c < 0 { return Some((-c - 1) as u32); }
            node = c as usize;
        }
    }
    #[inline]
    fn vector(&self, br: &mut Br) -> Option<&[f32]> {
        let e = self.scalar(br)? as usize;
        self.vq.get(e * self.dims..(e + 1) * self.dims)
    }
}

// ───────────────────────── floor 1, residue, mapping, mode ─────────────────────────
struct Floor1 {
    partition_class: Vec<u8>,
    class_dims: [u8; 16],
    class_sub: [u8; 16],
    class_master: [u8; 16],
    sub_books: [[i16; 8]; 16],
    mult: u8,
    x: Vec<u16>,
    /// Vizinhos (baixo, alto) de cada ponto a partir do 2 e a ordem crescente de `x`.
    neigh: Vec<(u8, u8)>,
    order: Vec<u8>,
}

impl Floor1 {
    fn parse(br: &mut Br) -> Option<Floor1> {
        let parts = br.bits(5)? as usize;
        let mut partition_class = Vec::with_capacity(parts);
        for _ in 0..parts { partition_class.push(br.bits(4)? as u8); }
        let maxc = partition_class.iter().copied().max().map_or(-1, |m| m as i32);
        let mut f = Floor1 { partition_class, class_dims: [0; 16], class_sub: [0; 16], class_master: [0; 16], sub_books: [[-1; 8]; 16], mult: 0, x: Vec::new(), neigh: Vec::new(), order: Vec::new() };
        for c in 0..(maxc + 1) as usize {
            f.class_dims[c] = br.bits(3)? as u8 + 1;
            f.class_sub[c] = br.bits(2)? as u8;
            if f.class_sub[c] > 0 { f.class_master[c] = br.bits(8)? as u8; }
            for j in 0..(1usize << f.class_sub[c]) { f.sub_books[c][j] = br.bits(8)? as i16 - 1; }
        }
        f.mult = br.bits(2)? as u8 + 1;
        let rb = br.bits(4)?;
        f.x.push(0);
        f.x.push(1 << rb);
        for i in 0..parts {
            let c = f.partition_class[i] as usize;
            for _ in 0..f.class_dims[c] { f.x.push(br.bits(rb)? as u16); }
        }
        if f.x.len() > 65 { return None; }
        let n = f.x.len();
        // x repetido deixaria a curva indefinida: o libvorbis também recusa
        for i in 0..n { for j in 0..i { if f.x[i] == f.x[j] { return None; } } }
        f.neigh = (0..n).map(|i| {
            if i < 2 { return (0, 0); }
            let (mut lo, mut hi) = (0usize, 1usize);
            for j in 0..i {
                if f.x[j] < f.x[i] && f.x[j] > f.x[lo] { lo = j; }
                if f.x[j] > f.x[i] && f.x[j] < f.x[hi] { hi = j; }
            }
            (lo as u8, hi as u8)
        }).collect();
        let mut order: Vec<u8> = (0..n as u8).collect();
        order.sort_by_key(|&i| f.x[i as usize]);
        f.order = order;
        Some(f)
    }

    fn decode(&self, br: &mut Br, books: &[Book]) -> Option<Option<Vec<i32>>> {
        if !br.flag()? { return Some(None); }
        let range = [256, 128, 86, 64][self.mult as usize - 1];
        let rbits = ilog(range - 1);
        let mut y = Vec::with_capacity(self.x.len());
        y.push(br.bits(rbits)? as i32);
        y.push(br.bits(rbits)? as i32);
        for &c in &self.partition_class {
            let c = c as usize;
            let (cdim, cbits) = (self.class_dims[c] as usize, self.class_sub[c] as u32);
            let csub = (1u32 << cbits) - 1;
            let mut cval = if cbits > 0 { books.get(self.class_master[c] as usize)?.scalar(br)? } else { 0 };
            for _ in 0..cdim {
                let b = self.sub_books[c][(cval & csub) as usize];
                cval >>= cbits;
                y.push(if b >= 0 { books.get(b as usize)?.scalar(br)? as i32 } else { 0 });
            }
        }
        Some(Some(y))
    }

    /// Curva do floor (valores do `INV_DB`) nos `n2` primeiros coeficientes, multiplicando `v`.
    fn apply(&self, y: &[i32], v: &mut [f32], inv_db: &[f32; 256]) {
        let n = self.x.len();
        let range = [256, 128, 86, 64][self.mult as usize - 1];
        let mut fy = vec![0i32; n];
        let mut flag = vec![false; n];
        fy[0] = y[0];
        fy[1] = y[1];
        flag[0] = true;
        flag[1] = true;
        for i in 2..n {
            let (lo, hi) = (self.neigh[i].0 as usize, self.neigh[i].1 as usize);
            let pred = render_point(self.x[lo] as i32, fy[lo], self.x[hi] as i32, fy[hi], self.x[i] as i32);
            let val = y[i];
            let highroom = range - pred;
            let lowroom = pred;
            let room = if highroom < lowroom { highroom * 2 } else { lowroom * 2 };
            if val != 0 {
                flag[lo] = true;
                flag[hi] = true;
                flag[i] = true;
                fy[i] = if val >= room {
                    if highroom > lowroom { val - lowroom + pred } else { pred - val + highroom - 1 }
                } else if val & 1 == 1 { pred - (val + 1) / 2 } else { pred + val / 2 };
            } else {
                flag[i] = false;
                fy[i] = pred;
            }
        }
        let n2 = v.len();
        let m = self.mult as i32;
        let (mut lx, mut ly) = (0i32, fy[self.order[0] as usize] * m);
        let mut hx = 0i32;
        let mut hy = ly;
        for &oi in &self.order[1..] {
            let i = oi as usize;
            if flag[i] {
                hy = fy[i] * m;
                hx = self.x[i] as i32;
                render_line(lx, ly, hx, hy, v, inv_db);
                lx = hx;
                ly = hy;
            }
        }
        if (hx as usize) < n2 { render_line(hx, hy, n2 as i32, hy, v, inv_db); }
    }
}

fn render_point(x0: i32, y0: i32, x1: i32, y1: i32, x: i32) -> i32 {
    let dy = y1 - y0;
    let adx = x1 - x0;
    let err = dy.abs() * (x - x0);
    let off = if adx != 0 { err / adx } else { 0 };
    if dy < 0 { y0 - off } else { y0 + off }
}

/// Linha de Bresenham do floor 1, multiplicando `v[x]` pelo valor da tabela.
fn render_line(x0: i32, y0: i32, x1: i32, y1: i32, v: &mut [f32], inv_db: &[f32; 256]) {
    let n = v.len() as i32;
    let dy = y1 - y0;
    let adx = x1 - x0;
    if adx <= 0 { return; }
    let base = dy / adx;
    let sy = if dy < 0 { base - 1 } else { base + 1 };
    let ady = dy.abs() - base.abs() * adx;
    let (mut x, mut y, mut err) = (x0, y0, 0i32);
    let put = |v: &mut [f32], x: i32, y: i32| { if x < n { v[x as usize] *= inv_db[y.clamp(0, 255) as usize]; } };
    put(v, x, y);
    x += 1;
    while x < x1 {
        err += ady;
        if err >= adx { err -= adx; y += sy; } else { y += base; }
        put(v, x, y);
        x += 1;
    }
}

struct Residue { kind: u16, begin: usize, end: usize, psize: usize, classes: usize, classbook: u8, books: Vec<[i16; 8]> }
impl Residue {
    fn parse(br: &mut Br) -> Option<Residue> {
        let kind = br.bits(16)? as u16;
        if kind > 2 { return None; }
        let begin = br.bits(24)? as usize;
        let end = br.bits(24)? as usize;
        let psize = br.bits(24)? as usize + 1;
        let classes = br.bits(6)? as usize + 1;
        let classbook = br.bits(8)? as u8;
        let mut cascade = Vec::with_capacity(classes);
        for _ in 0..classes {
            let low = br.bits(3)?;
            let high = if br.flag()? { br.bits(5)? } else { 0 };
            cascade.push(high * 8 + low);
        }
        let mut books = Vec::with_capacity(classes);
        for c in cascade {
            let mut b = [-1i16; 8];
            for (j, bj) in b.iter_mut().enumerate() { if c & (1 << j) != 0 { *bj = br.bits(8)? as i16; } }
            books.push(b);
        }
        Some(Residue { kind, begin, end, psize, classes, classbook, books })
    }

    /// Decodifica os vetores dos canais `v` (cada um com `n2` coeficientes) que não estão em `dnd`.
    fn decode(&self, br: &mut Br, books: &[Book], v: &mut [Vec<f32>], dnd: &[bool], n2: usize) {
        if self.kind == 2 {
            if dnd.iter().all(|&d| d) { return; }
            let ch = v.len();
            let mut inter = vec![vec![0f32; n2 * ch]];
            self.decode_inner(br, books, &mut inter, &[false], n2 * ch, 1);
            for (i, s) in inter[0].iter().enumerate() { v[i % ch][i / ch] += *s; }
        } else {
            self.decode_inner(br, books, v, dnd, n2, self.kind);
        }
    }
    fn decode_inner(&self, br: &mut Br, books: &[Book], v: &mut [Vec<f32>], dnd: &[bool], size: usize, fmt: u16) {
        let Some(cb) = books.get(self.classbook as usize) else { return };
        let (begin, end) = (self.begin.min(size), self.end.min(size));
        if end <= begin || cb.dims == 0 { return; }
        let cpc = cb.dims;
        let parts = (end - begin) / self.psize;
        let mut cls = vec![vec![0u8; parts + cpc]; v.len()];
        for pass in 0..8 {
            let mut pc = 0usize;
            while pc < parts {
                if pass == 0 {
                    for (j, c) in cls.iter_mut().enumerate() {
                        if dnd[j] { continue; }
                        let Some(mut t) = cb.scalar(br) else { return };
                        for i in (0..cpc).rev() { c[i + pc] = (t as usize % self.classes) as u8; t /= self.classes as u32; }
                    }
                }
                let mut i = 0;
                while i < cpc && pc < parts {
                    for j in 0..v.len() {
                        if dnd[j] { continue; }
                        let book = self.books[cls[j][pc] as usize][pass];
                        if book < 0 { continue; }
                        let Some(b) = books.get(book as usize) else { return };
                        if b.vq.is_empty() { return; }
                        let off = begin + pc * self.psize;
                        let out = &mut v[j][off..off + self.psize];
                        if fmt == 0 {
                            let step = self.psize / b.dims;
                            for s in 0..step {
                                let Some(t) = b.vector(br) else { return };
                                for (d, x) in t.iter().enumerate() { if let Some(o) = out.get_mut(s + d * step) { *o += *x; } }
                            }
                        } else {
                            let mut s = 0;
                            while s < self.psize {
                                let Some(t) = b.vector(br) else { return };
                                for x in t { if s < self.psize { out[s] += *x; } s += 1; }
                            }
                        }
                    }
                    pc += 1;
                    i += 1;
                }
            }
        }
    }
}

struct Mapping { coupling: Vec<(u8, u8)>, mux: Vec<u8>, sub_floor: Vec<u8>, sub_res: Vec<u8> }
struct Mode { long: bool, mapping: u8 }

// ───────────────────────── IMDCT ─────────────────────────
pub(crate) struct Imdct { n: usize, tw_pre: Vec<(f32, f32)>, tw_post: Vec<(f32, f32)>, fft_tw: Vec<(f32, f32)>, rev: Vec<u32> }
impl Imdct {
    pub(crate) fn new(n: usize) -> Imdct {
        let m = n / 2;
        let h = m / 2;
        let pi = core::f64::consts::PI;
        let cs = |a: f64| (libm::cos(a) as f32, libm::sin(a) as f32);
        let tw_pre = (0..h).map(|k| cs(-pi * (k as f64 + 0.25) / m as f64)).collect();
        let tw_post = (0..h).map(|j| cs(-pi * j as f64 / m as f64)).collect();
        let fft_tw = (0..h / 2).map(|k| cs(-2.0 * pi * k as f64 / h as f64)).collect();
        let bits = h.trailing_zeros();
        let rev = (0..h as u32).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect();
        Imdct { n, tw_pre, tw_post, fft_tw, rev }
    }
    /// `x` (n/2 coeficientes) → `y` (n amostras): y[i] = Σ x[k] cos(2π/n (i + 1/2 + n/4)(k + 1/2)).
    pub(crate) fn run(&self, x: &[f32], y: &mut [f32], buf: &mut Vec<(f32, f32)>) {
        let m = self.n / 2;
        let h = m / 2;
        buf.clear();
        buf.resize(h, (0.0, 0.0));
        for k in 0..h {
            let (a, b) = (x[2 * k], x[m - 1 - 2 * k]);
            let (c, s) = self.tw_pre[k];
            buf[self.rev[k] as usize] = (a * c - b * s, a * s + b * c);
        }
        // FFT radix-2 iterativa (entrada já em ordem de bits invertidos)
        let mut len = 2;
        while len <= h {
            let stride = h / len;
            for st in (0..h).step_by(len) {
                for j in 0..len / 2 {
                    let (wr, wi) = self.fft_tw[j * stride];
                    let (ur, ui) = buf[st + j];
                    let (vr0, vi0) = buf[st + j + len / 2];
                    let (vr, vi) = (vr0 * wr - vi0 * wi, vr0 * wi + vi0 * wr);
                    buf[st + j] = (ur + vr, ui + vi);
                    buf[st + j + len / 2] = (ur - vr, ui - vi);
                }
            }
            len <<= 1;
        }
        // DCT-IV de tamanho m em `u`, desdobrada para os n pontos da IMDCT
        let mut u = vec![0f32; m];
        for j in 0..h {
            let (c, s) = self.tw_post[j];
            let (r, i) = buf[j];
            let (yr, yi) = (r * c - i * s, r * s + i * c);
            u[2 * j] = yr;
            u[m - 1 - 2 * j] = -yi;
        }
        for (i, o) in y.iter_mut().enumerate().take(self.n) {
            *o = if i < m / 2 { u[i + m / 2] } else if i < 3 * m / 2 { -u[3 * m / 2 - 1 - i] } else { -u[i - 3 * m / 2] };
        }
    }
}

// ───────────────────────── decodificador ─────────────────────────
pub struct Vorbis {
    pub channels: usize,
    pub rate: u32,
    pub(crate) bs: [usize; 2],
    books: Vec<Book>,
    floors: Vec<Floor1>,
    residues: Vec<Residue>,
    maps: Vec<Mapping>,
    modes: Vec<Mode>,
    imdct: [Imdct; 2],
    /// Meia janela (rampa) para cada tamanho de bloco: `slope[b][i]`, i em 0..bs[b]/2.
    slope: [Vec<f32>; 2],
    inv_db: [f32; 256],
    /// Segunda metade (já janelada) do bloco anterior, por canal, e o tamanho dele.
    prev: Option<(Vec<Vec<f32>>, usize)>,
    work: Vec<Vec<f32>>,
    fftbuf: Vec<(f32, f32)>,
    /// Saída do último pacote: amostras por canal (`out[c][..out_len]`).
    pub out: Vec<Vec<f32>>,
    pub out_len: usize,
}

/// Cabeçalho de identificação: (canais, taxa, blocksize 0, blocksize 1).
fn parse_ident(p: &[u8]) -> Option<(usize, u32, usize, usize)> {
    if p.len() < 30 || p[0] != 1 || &p[1..7] != b"vorbis" { return None; }
    if u32::from_le_bytes(p[7..11].try_into().ok()?) != 0 { return None; }
    let ch = p[11] as usize;
    let rate = u32::from_le_bytes(p[12..16].try_into().ok()?);
    let (b0, b1) = (1usize << (p[28] & 15), 1usize << (p[28] >> 4));
    if ch == 0 || rate == 0 || b0 < 64 || b1 < b0 || b1 > 8192 || p[29] & 1 == 0 { return None; }
    Some((ch, rate, b0, b1))
}

impl Vorbis {
    /// A partir dos três pacotes de cabeçalho. Preenche `m` (comentários, canais, taxa).
    pub fn new(ident: &[u8], comment: &[u8], setup: &[u8], m: &mut Meta) -> Option<Vorbis> {
        let (channels, rate, b0, b1) = parse_ident(ident)?;
        if comment.len() >= 7 && comment[0] == 3 && &comment[1..7] == b"vorbis" { crate::flac::parse_vorbis_comment(&comment[7..], m); }
        let nominal = i32::from_le_bytes(ident[20..24].try_into().ok()?);
        if nominal > 0 { m.bitrate_kbps = nominal as u32 / 1000; }
        m.sample_rate = rate;
        m.channels = channels.min(2) as u8;
        if setup.len() < 7 || setup[0] != 5 || &setup[1..7] != b"vorbis" { return None; }
        let mut br = Br::new(&setup[7..]);
        let nb = br.bits(8)? as usize + 1;
        let mut books = Vec::with_capacity(nb);
        for _ in 0..nb { books.push(Book::parse(&mut br)?); }
        let nt = br.bits(6)? + 1;
        for _ in 0..nt { if br.bits(16)? != 0 { return None; } }
        let nf = br.bits(6)? as usize + 1;
        let mut floors = Vec::with_capacity(nf);
        for _ in 0..nf {
            match br.bits(16)? {
                1 => floors.push(Floor1::parse(&mut br)?),
                _ => return None, // floor 0: só codificadores antigos (pré libvorbis 1.0)
            }
        }
        for f in &floors {
            for c in 0..16 {
                if f.class_sub[c] > 0 && f.class_master[c] as usize >= nb { return None; }
                if f.sub_books[c].iter().any(|&b| b >= nb as i16) { return None; }
            }
        }
        let nr = br.bits(6)? as usize + 1;
        let mut residues = Vec::with_capacity(nr);
        for _ in 0..nr {
            let r = Residue::parse(&mut br)?;
            if r.classbook as usize >= nb || r.books.iter().flatten().any(|&b| b >= nb as i16) { return None; }
            residues.push(r);
        }
        let nm = br.bits(6)? as usize + 1;
        let mut maps = Vec::with_capacity(nm);
        let cbits = ilog(channels as u32 - 1);
        for _ in 0..nm {
            if br.bits(16)? != 0 { return None; }
            let submaps = if br.flag()? { br.bits(4)? as usize + 1 } else { 1 };
            let mut coupling = Vec::new();
            if br.flag()? {
                let steps = br.bits(8)? as usize + 1;
                for _ in 0..steps {
                    let (a, b) = (br.bits(cbits)? as u8, br.bits(cbits)? as u8);
                    if a == b || a as usize >= channels || b as usize >= channels { return None; }
                    coupling.push((a, b));
                }
            }
            if br.bits(2)? != 0 { return None; }
            let mut mux = vec![0u8; channels];
            if submaps > 1 { for x in mux.iter_mut() { *x = br.bits(4)? as u8; if *x as usize >= submaps { return None; } } }
            let (mut sub_floor, mut sub_res) = (Vec::new(), Vec::new());
            for _ in 0..submaps {
                br.bits(8)?;
                let f = br.bits(8)? as u8;
                let r = br.bits(8)? as u8;
                if f as usize >= nf || r as usize >= nr { return None; }
                sub_floor.push(f);
                sub_res.push(r);
            }
            maps.push(Mapping { coupling, mux, sub_floor, sub_res });
        }
        let nmodes = br.bits(6)? as usize + 1;
        let mut modes = Vec::with_capacity(nmodes);
        for _ in 0..nmodes {
            let long = br.flag()?;
            if br.bits(16)? != 0 || br.bits(16)? != 0 { return None; }
            let mapping = br.bits(8)? as u8;
            if mapping as usize >= nm { return None; }
            modes.push(Mode { long, mapping });
        }
        if !br.flag()? { return None; }
        let slope = |n: usize| -> Vec<f32> {
            let l = n / 2;
            (0..l).map(|i| {
                let s = libm::sin((i as f64 + 0.5) / l as f64 * core::f64::consts::FRAC_PI_2);
                libm::sin(core::f64::consts::FRAC_PI_2 * s * s) as f32
            }).collect()
        };
        let mut inv_db = [0f32; 256];
        // floor1_inverse_dB_table: de 1,0649863e-07 (0) a 1,0 (255), progressão geométrica
        for (i, v) in inv_db.iter_mut().enumerate() { *v = libm::exp(libm::log(1.0649863e-07) * (255 - i) as f64 / 255.0) as f32; }
        Some(Vorbis {
            channels, rate, bs: [b0, b1], books, floors, residues, maps, modes, imdct: [Imdct::new(b0), Imdct::new(b1)], slope: [slope(b0), slope(b1)], inv_db,
            prev: None, work: vec![vec![0f32; b1]; channels], fftbuf: Vec::new(), out: vec![vec![0f32; b1]; channels], out_len: 0,
        })
    }

    /// Esquece o bloco anterior (depois de um seek): o próximo pacote não produz saída.
    pub fn reset(&mut self) { self.prev = None; self.out_len = 0; }

    /// Tamanho do bloco de um pacote de áudio (sem decodificar), ou `None` se não for de áudio.
    pub fn packet_blocksize(&self, p: &[u8]) -> Option<usize> {
        let mut br = Br::new(p);
        if br.flag()? { return None; }
        let mode = self.modes.get(br.bits(ilog(self.modes.len() as u32 - 1))? as usize)?;
        Some(self.bs[mode.long as usize])
    }

    /// Decodifica um pacote de áudio. Depois, `out[c][..out_len]` tem as amostras novas (0 no primeiro pacote).
    pub fn decode(&mut self, p: &[u8]) -> Result<usize, ()> {
        self.out_len = 0;
        let mut br = Br::new(p);
        if br.flag().ok_or(())? { return Err(()); }
        let mi = br.bits(ilog(self.modes.len() as u32 - 1)).ok_or(())? as usize;
        let mode = self.modes.get(mi).ok_or(())?;
        let long = mode.long;
        let n = self.bs[long as usize];
        let (prev_flag, next_flag) = if long { (br.flag().unwrap_or(false), br.flag().unwrap_or(false)) } else { (false, false) };
        let map = &self.maps[mode.mapping as usize];
        let n2 = n / 2;
        let ch = self.channels;
        // floors
        let mut fys: Vec<Option<Vec<i32>>> = Vec::with_capacity(ch);
        for c in 0..ch {
            let f = &self.floors[map.sub_floor[map.mux[c] as usize] as usize];
            // fim do pacote no meio do floor: canal sem sinal neste bloco (como manda a especificação)
            fys.push(f.decode(&mut br, &self.books).unwrap_or(None));
        }
        let mut dnd: Vec<bool> = fys.iter().map(|f| f.is_none()).collect();
        for &(a, b) in &map.coupling {
            if !dnd[a as usize] || !dnd[b as usize] { dnd[a as usize] = false; dnd[b as usize] = false; }
        }
        for w in self.work.iter_mut() { w[..n2].fill(0.0); }
        for (s, &ri) in map.sub_res.iter().enumerate() {
            let chans: Vec<usize> = (0..ch).filter(|&c| map.mux[c] as usize == s).collect();
            let mut vs: Vec<Vec<f32>> = chans.iter().map(|_| vec![0f32; n2]).collect();
            let d: Vec<bool> = chans.iter().map(|&c| dnd[c]).collect();
            self.residues[ri as usize].decode(&mut br, &self.books, &mut vs, &d, n2);
            for (k, &c) in chans.iter().enumerate() { self.work[c][..n2].copy_from_slice(&vs[k]); }
        }
        // desacoplamento (quadrado polar), na ordem inversa
        for &(mg, an) in map.coupling.iter().rev() {
            let (mg, an) = (mg as usize, an as usize);
            for j in 0..n2 {
                let (m, a) = (self.work[mg][j], self.work[an][j]);
                let (nm, na) = if m > 0.0 { if a > 0.0 { (m, m - a) } else { (m + a, m) } } else if a > 0.0 { (m, m + a) } else { (m - a, m) };
                self.work[mg][j] = nm;
                self.work[an][j] = na;
            }
        }
        // floor × residue, IMDCT e janela
        let mut cur: Vec<Vec<f32>> = Vec::with_capacity(ch);
        for (c, fy) in fys.iter().enumerate() {
            let mut y = vec![0f32; n];
            if let Some(fy) = fy {
                let f = &self.floors[map.sub_floor[map.mux[c] as usize] as usize];
                f.apply(fy, &mut self.work[c][..n2], &self.inv_db);
                self.imdct[long as usize].run(&self.work[c][..n2], &mut y, &mut self.fftbuf);
                self.window(&mut y, long, prev_flag, next_flag);
            }
            cur.push(y);
        }
        // overlap-add: do centro do bloco anterior ao centro deste
        let res = if let Some((tail, pn)) = self.prev.take() {
            let len = pn / 4 + n / 4;
            for c in 0..ch {
                let o = &mut self.out[c];
                if o.len() < len { o.resize(len, 0.0); }
                for i in 0..len {
                    let a = if i < pn / 2 { tail[c][i] } else { 0.0 };
                    let j = i as isize - (pn / 4) as isize + (n / 4) as isize;
                    let b = if j >= 0 && (j as usize) < n { cur[c][j as usize] } else { 0.0 };
                    o[i] = a + b;
                }
            }
            len
        } else { 0 };
        let tails: Vec<Vec<f32>> = cur.into_iter().map(|mut v| v.split_off(n2)).collect();
        self.prev = Some((tails, n));
        self.out_len = res;
        Ok(res)
    }

    fn window(&self, y: &mut [f32], long: bool, prev: bool, next: bool) {
        let n = y.len();
        let b0 = self.bs[0];
        let (ls, ln, lb) = if long && !prev { (n / 4 - b0 / 4, b0 / 2, 0) } else { (0, n / 2, long as usize) };
        let (rs, rn, rb) = if long && !next { (n * 3 / 4 - b0 / 4, b0 / 2, 0) } else { (n / 2, n / 2, long as usize) };
        for (i, s) in y.iter_mut().enumerate() {
            let w = if i < ls { 0.0 } else if i < ls + ln { self.slope[lb][i - ls] } else if i < rs { 1.0 } else if i < rs + rn { self.slope[rb][rn - 1 - (i - rs)] } else { 0.0 };
            *s *= w;
        }
    }
}

// ───────────────────────── fluxo Ogg Vorbis (para o player) ─────────────────────────
fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}

/// Lê e confere a página em `off` (até 64 KiB + cabeçalho).
fn read_page(s: &mut dyn Source, off: u64) -> Option<(PageHeader, Vec<u8>)> {
    let mut hd = [0u8; 27];
    if rd(s, off, &mut hd) < 27 || &hd[..4] != b"OggS" { return None; }
    let nseg = hd[26] as usize;
    let mut segs = vec![0u8; nseg];
    if rd(s, off + 27, &mut segs) < nseg { return None; }
    let total = 27 + nseg + segs.iter().map(|&x| x as usize).sum::<usize>();
    let mut buf = vec![0u8; total];
    if rd(s, off, &mut buf) < total { return None; }
    let h = ogg::page(&buf)?;
    Some((h, buf))
}

/// Próxima página válida a partir de `off` (procura o `OggS`). Devolve o offset dela.
fn sync(s: &mut dyn Source, mut off: u64, serial: u32, len: u64) -> Option<(u64, PageHeader, Vec<u8>)> {
    let mut buf = vec![0u8; 8192];
    while off < len {
        let n = rd(s, off, &mut buf);
        if n < 4 { return None; }
        let last = off + n as u64 >= len;
        let scan = if last { n - 3 } else { n - 3 };
        for i in 0..scan {
            if &buf[i..i + 4] == b"OggS" {
                if let Some((h, d)) = read_page(s, off + i as u64) { if h.serial == serial { return Some((off + i as u64, h, d)); } }
            }
        }
        if last { return None; }
        off += scan as u64;
    }
    None
}

pub struct OggVorbis {
    dec: Vorbis,
    serial: u32,
    /// Onde começam as páginas de áudio, tamanho do arquivo e próxima página a ler.
    first: u64,
    len: u64,
    pos: u64,
    /// Pacotes já remontados esperando decodificação e a remontagem do pacote que atravessa páginas.
    queue: Vec<(Vec<u8>, u64)>,
    partial: Vec<u8>,
    /// Descarta o começo da próxima página se ela continua um pacote que não vimos (logo depois de um seek).
    skip_cont: bool,
    pending: Vec<i16>,
    pending_at: usize,
    /// Amostras (por canal) já entregues desde o começo do arquivo; total pelo último granule.
    played: u64,
    total: u64,
    /// Amostras a jogar fora antes de entregar (seek fino dentro da página).
    skip: u64,
    pub rate: u32,
    pub channels: u8,
    pub secs: f32,
    pub errors: u32,
    want_seek: Option<f32>,
    done: bool,
}

/// Abre um `.ogg` com Vorbis (primeiro fluxo lógico Vorbis do arquivo).
pub fn open(s: &mut dyn Source) -> Option<(Meta, OggVorbis)> {
    let len = s.len();
    let (h0, d0) = read_page(s, 0)?;
    if h0.flags & ogg::FLAG_BOS == 0 { return None; }
    let mut pk = ogg::Packets::default();
    pk.push(&d0, &h0);
    let ident = pk.out.first()?.0.clone();
    parse_ident(&ident)?;
    let serial = h0.serial;
    let mut off = h0.len as u64;
    // comentários e setup podem ocupar várias páginas
    while pk.out.len() < 3 {
        let (h, d) = read_page(s, off)?;
        off += h.len as u64;
        if h.serial != serial { continue; }
        pk.push(&d, &h);
        if off > 4 << 20 { return None; }
    }
    let mut m = Meta::default();
    let dec = Vorbis::new(&pk.out[0].0, &pk.out[1].0, &pk.out[2].0, &mut m)?;
    // pacotes de áudio que já vieram na última página de cabeçalho (raro)
    let queue: Vec<(Vec<u8>, u64)> = pk.out.split_off(3);
    // duração: maior granule das últimas páginas deste fluxo
    let mut total = 0u64;
    let tail_from = len.saturating_sub(96 * 1024).max(off);
    let mut p = tail_from;
    while let Some((o, h, _)) = sync(s, p, serial, len) {
        if h.granule != u64::MAX { total = total.max(h.granule); }
        p = o + h.len as u64;
    }
    let rate = dec.rate;
    let secs = total as f32 / rate as f32;
    m.secs = secs;
    let channels = 2u8;
    let st = OggVorbis {
        dec, serial, first: off, len, pos: off, queue, partial: Vec::new(), skip_cont: false, pending: Vec::new(), pending_at: 0,
        played: 0, total, skip: 0, rate, channels, secs, errors: 0, want_seek: None, done: false,
    };
    Some((m, st))
}

impl OggVorbis {
    /// Lê a próxima página deste fluxo e remonta os pacotes. `false` = fim do arquivo.
    fn next_page(&mut self, s: &mut dyn Source) -> bool {
        let page = match read_page(s, self.pos) {
            Some((h, d)) => Some((self.pos, h, d)),
            None if self.pos + 27 >= self.len => None,
            None => { self.errors += 1; sync(s, self.pos + 1, self.serial, self.len) }
        };
        let Some((o, h, d)) = page else { return false };
        self.pos = o + h.len as u64;
        if h.serial != self.serial { return true; }
        let segs = &d[27..h.header_len];
        let mut at = h.header_len;
        let mut first = true;
        if h.flags & FLAG_CONTINUED == 0 { self.partial.clear(); self.skip_cont = false; }
        let lastend = segs.iter().rposition(|&x| x < 255);
        for (i, &l) in segs.iter().enumerate() {
            let chunk = &d[at..at + l as usize];
            at += l as usize;
            if !(first && self.skip_cont) { self.partial.extend_from_slice(chunk); }
            if l < 255 {
                if first && self.skip_cont { self.skip_cont = false; } else {
                    let g = if Some(i) == lastend { h.granule } else { u64::MAX };
                    self.queue.push((core::mem::take(&mut self.partial), g));
                }
                first = false;
            }
        }
        if self.skip_cont && lastend.is_none() { /* página inteira é continuação: segue descartando */ }
        true
    }

    /// Decodifica o próximo pacote para `pending`. `false` = acabou.
    fn next_packet(&mut self, s: &mut dyn Source) -> bool {
        loop {
            if self.done { return false; }
            if self.queue.is_empty() {
                if !self.next_page(s) { self.done = true; return false; }
                continue;
            }
            let (p, g) = self.queue.remove(0);
            if self.dec.decode(&p).is_err() { self.errors += 1; continue; }
            let mut n = self.dec.out_len as u64;
            // o último pacote pode ser cortado pelo granule final
            if self.total > 0 && self.played + n > self.total { n = self.total.saturating_sub(self.played); }
            if g != u64::MAX && g > 0 && g < self.played { /* granule para trás: ignora */ }
            let start = self.skip.min(n);
            self.skip -= start;
            self.pending.clear();
            self.pending_at = 0;
            let ch = self.dec.channels;
            if start < n {
                let o = &self.dec.out;
                let (wl, wr) = downmix(ch);
                for i in start as usize..n as usize {
                    let (l, r) = match ch {
                        1 => (o[0][i], o[0][i]),
                        2 => (o[0][i], o[1][i]),
                        _ => {
                            let (mut l, mut r) = (0f32, 0f32);
                            for c in 0..ch.min(8) { l += o[c][i] * wl[c]; r += o[c][i] * wr[c]; }
                            (l, r)
                        }
                    };
                    self.pending.push(to16(l));
                    self.pending.push(to16(r));
                }
            }
            self.played += n;
            if n > 0 && start < n { return true; }
            if self.total > 0 && self.played >= self.total { self.done = true; return false; }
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

    fn restart_at(&mut self, pos: u64) {
        self.pos = pos;
        self.queue.clear();
        self.partial.clear();
        self.pending.clear();
        self.pending_at = 0;
        self.dec.reset();
        self.done = false;
        self.skip = 0;
    }

    /// Vai para `secs`: busca binária pelas páginas (granule), "esquenta" o decodificador numa página e descarta até a amostra.
    pub fn seek(&mut self, s: &mut dyn Source, secs: f32) {
        let target = (secs.max(0.0) as f64 * self.rate as f64) as u64;
        if target == 0 || self.total == 0 {
            self.restart_at(self.first);
            self.played = 0;
            self.skip = target;
            return;
        }
        // última página com granule bem antes do alvo (folga de um bloco longo para a página seguinte ainda servir)
        let want = target.saturating_sub(self.dec.bs[1] as u64 * 2);
        let (mut lo, mut hi) = (self.first, self.len);
        let mut best: Option<(u64, PageHeader)> = None;
        for _ in 0..32 {
            if hi <= lo + 1 { break; }
            let mid = lo + (hi - lo) / 2;
            match sync(s, mid, self.serial, self.len) {
                Some((o, h, _)) if h.granule != u64::MAX && h.granule <= want => { best = Some((o, h)); lo = mid; }
                Some((o, h, _)) if h.granule == u64::MAX => { lo = o + 1; let _ = h; }
                _ => hi = mid,
            }
        }
        let Some((o, h)) = best else {
            self.restart_at(self.first);
            self.played = 0;
            self.skip = target;
            return;
        };
        // recomeça NA página escolhida (descartando o pedaço de pacote que ela continua). O granule dela marca o fim do
        // último pacote completo nela; voltando pelos tamanhos de bloco (cada pacote rende bloco_anterior/4 + bloco/4
        // amostras) sabemos a posição exata em que começa a saída do 2º pacote (o 1º só aquece a sobreposição).
        self.restart_at(o);
        self.skip_cont = true;
        if !self.next_page(s) { self.done = true; return; }
        let g = h.granule;
        let q = core::mem::take(&mut self.queue);
        if q.is_empty() { self.restart_at(self.first); self.played = 0; self.skip = target; return; }
        let bs: Vec<u64> = q.iter().map(|(p, _)| self.dec.packet_blocksize(p).unwrap_or(0) as u64).collect();
        let back: u64 = (1..bs.len()).map(|j| bs[j - 1] / 4 + bs[j] / 4).sum();
        let start = g.saturating_sub(back);
        let _ = self.dec.decode(&q[0].0);
        self.dec.out_len = 0;
        self.queue = q.into_iter().skip(1).collect();
        self.played = start;
        self.skip = target.saturating_sub(start);
    }

    fn clone_fresh(&self) -> OggVorbis {
        // o decodificador é recriado só com a parte de estado (as tabelas do setup são grandes: reaproveita por cópia rasa)
        OggVorbis {
            dec: Vorbis { prev: None, out_len: 0, ..self.dec.clone_tables() },
            serial: self.serial, first: self.first, len: self.len, pos: self.first, queue: Vec::new(), partial: Vec::new(), skip_cont: false,
            pending: Vec::new(), pending_at: 0, played: 0, total: self.total, skip: 0, rate: self.rate, channels: self.channels, secs: self.secs,
            errors: 0, want_seek: None, done: false,
        }
    }
}

impl Vorbis {
    pub(crate) fn clone_tables(&self) -> Vorbis {
        Vorbis {
            channels: self.channels, rate: self.rate, bs: self.bs,
            books: self.books.iter().map(|b| Book { dims: b.dims, tree: b.tree.clone(), fast: b.fast.clone(), single: b.single, vq: b.vq.clone() }).collect(),
            floors: self.floors.iter().map(|f| Floor1 { partition_class: f.partition_class.clone(), class_dims: f.class_dims, class_sub: f.class_sub, class_master: f.class_master, sub_books: f.sub_books, mult: f.mult, x: f.x.clone(), neigh: f.neigh.clone(), order: f.order.clone() }).collect(),
            residues: self.residues.iter().map(|r| Residue { kind: r.kind, begin: r.begin, end: r.end, psize: r.psize, classes: r.classes, classbook: r.classbook, books: r.books.clone() }).collect(),
            maps: self.maps.iter().map(|m| Mapping { coupling: m.coupling.clone(), mux: m.mux.clone(), sub_floor: m.sub_floor.clone(), sub_res: m.sub_res.clone() }).collect(),
            modes: self.modes.iter().map(|m| Mode { long: m.long, mapping: m.mapping }).collect(),
            imdct: [Imdct::new(self.bs[0]), Imdct::new(self.bs[1])], slope: self.slope.clone(), inv_db: self.inv_db,
            prev: None, work: vec![vec![0f32; self.bs[1]]; self.channels], fftbuf: Vec::new(), out: vec![vec![0f32; self.bs[1]]; self.channels], out_len: 0,
        }
    }
}

fn to16(v: f32) -> i16 { libm::roundf(v * 32768.0).clamp(-32768.0, 32767.0) as i16 }

/// Pesos de mixagem para estéreo na ordem de canais do Vorbis (central e surrounds a -3 dB, LFE fora, normalizado).
/// 3 = L C R; 4 = FL FR RL RR; 5 = FL C FR RL RR; 6 = FL C FR RL RR LFE; 7 = FL C FR SL SR RC LFE; 8 = FL C FR SL SR RL RR LFE.
pub(crate) fn downmix_weights(n: usize) -> ([f32; 8], [f32; 8]) { downmix(n) }
fn downmix(n: usize) -> ([f32; 8], [f32; 8]) {
    const H: f32 = core::f32::consts::FRAC_1_SQRT_2;
    let (l, r): (&[f32], &[f32]) = match n {
        3 => (&[1.0, H, 0.0], &[0.0, H, 1.0]),
        4 => (&[1.0, 0.0, H, 0.0], &[0.0, 1.0, 0.0, H]),
        5 => (&[1.0, H, 0.0, H, 0.0], &[0.0, H, 1.0, 0.0, H]),
        6 => (&[1.0, H, 0.0, H, 0.0, 0.0], &[0.0, H, 1.0, 0.0, H, 0.0]),
        7 => (&[1.0, H, 0.0, H, 0.0, H, 0.0], &[0.0, H, 1.0, 0.0, H, H, 0.0]),
        _ => (&[1.0, H, 0.0, H, 0.0, H, 0.0, 0.0], &[0.0, H, 1.0, 0.0, H, 0.0, H, 0.0]),
    };
    let (sl, sr): (f32, f32) = (l.iter().sum(), r.iter().sum());
    let (mut wl, mut wr) = ([0f32; 8], [0f32; 8]);
    for (i, v) in l.iter().enumerate() { wl[i] = v / sl.max(1.0); }
    for (i, v) in r.iter().enumerate() { wr[i] = v / sr.max(1.0); }
    (wl, wr)
}

/// Pico do ponto `i` de `n` da forma de onda: decodifica um pedaço perto daquela posição.
pub fn peak_at(s: &mut dyn Source, st: &OggVorbis, i: usize, n: usize) -> u8 {
    let mut t = st.clone_fresh();
    let secs = st.secs * i as f32 / n.max(1) as f32;
    t.seek(s, secs);
    let mut pcm = Vec::new();
    t.read(s, &mut pcm, (st.rate as usize / 20).max(64));
    let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
}
pub fn peaks(s: &mut dyn Source, st: &OggVorbis, n: usize) -> Vec<u8> {
    let mut t = st.clone_fresh();
    (0..n).map(|i| {
        let secs = st.secs * i as f32 / n.max(1) as f32;
        t.seek(s, secs);
        let mut pcm = Vec::new();
        t.read(s, &mut pcm, (st.rate as usize / 20).max(64));
        let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
        (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;

    #[test]
    fn imdct_matches_the_definition() {
        for n in [64usize, 256, 2048] {
            let im = Imdct::new(n);
            let x: Vec<f32> = (0..n / 2).map(|k| libm::sinf(k as f32 * 0.37) + 0.1 * (k % 7) as f32).collect();
            let mut y = vec![0f32; n];
            let mut b = Vec::new();
            im.run(&x, &mut y, &mut b);
            let pi = core::f64::consts::PI;
            let mut worst = 0f64;
            for i in 0..n {
                let s: f64 = (0..n / 2).map(|k| x[k] as f64 * libm::cos(2.0 * pi / n as f64 * (i as f64 + 0.5 + n as f64 / 4.0) * (k as f64 + 0.5))).sum();
                worst = worst.max((s - y[i] as f64).abs());
            }
            assert!(worst < 2e-3 * (n as f64).sqrt(), "n={n}: erro {worst}");
        }
    }
    #[test]
    fn float_and_lookup_helpers() {
        assert_eq!(float32_unpack(0x6080_0000 | 1), 1.0 * libm::powf(2.0, (0x304 - 788) as f32));
        assert_eq!(lookup1_values(81, 4), 3);
        assert_eq!(lookup1_values(80, 4), 2);
        assert_eq!(lookup1_values(1000, 3), 10);
        assert_eq!(ilog(0), 0);
        assert_eq!(ilog(7), 3);
        assert_eq!(ilog(8), 4);
    }
    #[test]
    fn huffman_from_lengths_like_the_spec_example() {
        // exemplo da especificação (seção 3.2.1): tamanhos 2 4 4 4 4 2 3 3
        let mut b = Book { dims: 1, tree: vec![[NONE, NONE]], fast: vec![(0, 0); 1 << FAST], single: None, vq: Vec::new() };
        b.build(&[2, 4, 4, 4, 4, 2, 3, 3]).unwrap();
        // códigos: 0:00 1:0100 2:0101 3:0110 4:0111 5:10 6:110 7:111 — gravados MSB primeiro, lidos bit a bit
        let codes = ["00", "0100", "0101", "0110", "0111", "10", "110", "111"];
        for (e, c) in codes.iter().enumerate() {
            let mut bits = alloc::vec::Vec::new();
            let mut byte = 0u8;
            for (i, ch) in c.chars().enumerate() { if ch == '1' { byte |= 1 << i; } }
            bits.push(byte);
            bits.push(0);
            bits.push(0);
            let mut br = Br::new(&bits);
            assert_eq!(b.scalar(&mut br), Some(e as u32), "código {c}");
            assert_eq!(br.pos, c.len());
        }
    }

    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn as_i16(b: &[u8]) -> Vec<i16> { b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() }
    fn decode_all(f: &[u8]) -> (Meta, Vec<i16>, u32) {
        let mut src = Mem(f);
        let (m, mut st) = open(&mut src).expect("abre");
        let mut out = Vec::new();
        while st.read(&mut src, &mut out, 4096) > 0 {}
        (m, out, st.errors)
    }
    /// Relação sinal/erro em dB entre a nossa saída e a do ffmpeg.
    fn snr(a: &[i16], b: &[i16]) -> f64 {
        let sig: f64 = b.iter().map(|&v| (v as f64).powi(2)).sum();
        let err: f64 = a.iter().zip(b).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum();
        10.0 * libm::log10(sig / err.max(1e-9))
    }

    #[test]
    fn decodes_like_ffmpeg() {
        for (name, ch) in [("tone", 2), ("vorbis_q6", 2), ("vorbis_mono", 1), ("vorbis_48k_q0", 2)] {
            let (m, out, errors) = decode_all(&file(&std::format!("{name}.ogg")));
            let want = as_i16(&file(&std::format!("{name}_ogg.s16")));
            let want: Vec<i16> = if ch == 1 { want.iter().flat_map(|&v| [v, v]).collect() } else { want };
            assert_eq!(errors, 0, "{name}");
            assert_eq!(out.len(), want.len(), "{name}: total de amostras");
            let worst = out.iter().zip(&want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            let s = snr(&out, &want);
            assert!(worst <= 2 && s > 80.0, "{name}: diferença máxima {worst}, SNR {s:.1} dB");
            assert_eq!(m.channels as usize, ch.min(2));
        }
        let (m, _, _) = decode_all(&file("vorbis_q6.ogg"));
        assert_eq!((m.title.as_str(), m.artist.as_str()), ("Faixa Vorbis", "Fer"));
        assert!((m.secs - 3.0).abs() < 0.02, "{}", m.secs);
    }
    #[test]
    fn surround_5_1_is_mixed_down() {
        let (_, out, errors) = decode_all(&file("vorbis51.ogg"));
        let want = as_i16(&file("vorbis51_stereo.s16"));
        assert_eq!(errors, 0);
        // o arquivo declara 48000 quadros (granule final); o ffmpeg 6.1 entrega 128 a menos neste 5.1 (o mesmo sem -ac 2)
        assert_eq!(out.len(), 48000 * 2);
        assert_eq!(want.len(), (48000 - 128) * 2);
        let s = snr(&out[..want.len()], &want);
        assert!(s > 50.0, "SNR {s:.1} dB");
    }
    #[test]
    fn seek_lands_on_the_right_sample() {
        let f = file("vorbis_q6.ogg");
        let want = as_i16(&file("vorbis_q6_ogg.s16"));
        let mut src = Mem(&f);
        let (_, mut st) = open(&mut src).unwrap();
        for t in [0.0f32, 0.5, 1.37, 2.9, 1.0] {
            st.request_seek(t);
            let mut out = Vec::new();
            assert_eq!(st.read(&mut src, &mut out, 300), 300, "t={t}");
            let at = (t as f64 * 44100.0) as usize * 2;
            let worst = out.iter().zip(&want[at..at + 600]).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            assert!(worst <= 2, "t={t}: diferença {worst}");
        }
        let p = peaks(&mut src, &st, 40);
        assert_eq!(p.len(), 40);
        assert!(p.iter().all(|&v| v > 20), "{p:?}");
    }
    #[test]
    fn damaged_and_truncated_files_do_not_panic() {
        let f = file("vorbis_q6.ogg");
        // página do meio estragada: pula e continua
        let mut bad = f.clone();
        let mid = bad.len() / 2;
        for b in &mut bad[mid..mid + 40] { *b ^= 0x5A; }
        let (_, out, errors) = decode_all(&bad);
        assert!(errors > 0 && out.len() > 44100 * 2, "{} {}", errors, out.len());
        // cortado: toca o que tem
        let (_, out, _) = decode_all(&f[..f.len() * 2 / 3]);
        assert!(out.len() > 44100);
        // cabeçalhos corrompidos ou curtos não abrem nem panicam
        for cut in [0usize, 10, 27, 40, 100, 500, 3000] { let _ = open(&mut Mem(&f[..cut.min(f.len())])); }
        let mut g = f.clone();
        for i in (60..4000).step_by(97) { g[i] ^= 0xFF; }
        let _ = open(&mut Mem(&g)).map(|(_, mut st)| { let mut o = Vec::new(); let mut src = Mem(&g); while st.read(&mut src, &mut o, 4096) > 0 {} });
    }
    #[test]
    fn music_app_path_through_open_audio() {
        let f = file("vorbis_q6.ogg");
        let want = as_i16(&file("vorbis_q6_ogg.s16"));
        let mut src = Mem(&f);
        let (m, mut a) = crate::open_audio(&mut src).expect("abre pela fachada");
        assert_eq!((a.format(), a.rate(), a.channels()), ("Vorbis", 44100, 2));
        assert_eq!(m.title, "Faixa Vorbis");
        assert!((a.secs() - 3.0).abs() < 0.02);
        a.seek(2.0);
        let mut out = Vec::new();
        assert_eq!(a.read(&mut src, &mut out, 100), 100);
        let at = 88200 * 2;
        assert!(out.iter().zip(&want[at..at + 200]).all(|(x, y)| (*x as i32 - *y as i32).abs() <= 2));
        assert!(a.peak_at(&mut src, 10, 64) > 20);
        // FLAC e MP3 continuam sendo reconhecidos antes (o Ogg só é tentado depois do fLaC)
        let opus = file("tone.opus");
        assert!(crate::open_audio(&mut Mem(&opus)).is_none() || !matches!(crate::open_audio(&mut Mem(&opus)).unwrap().1, crate::Audio::Vorbis(_)), "Opus não é Vorbis");
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn speed() {
        let f = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/vorbis_q6.ogg")).unwrap();
        let t = std::time::Instant::now();
        for _ in 0..20 {
            let mut src = crate::Mem(&f);
            let (_, mut st) = super::open(&mut src).unwrap();
            let mut out = alloc::vec::Vec::new();
            while st.read(&mut src, &mut out, 4096) > 0 {}
        }
        let s = t.elapsed().as_secs_f64();
        std::println!("60 s de áudio q6 em {:.3} s = {:.0}x tempo real", s, 60.0 / s);
    }
}
