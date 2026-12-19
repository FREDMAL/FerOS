//! Motor gráfico por software: canvas ARGB opaco, formas com anti-aliasing
//! baseadas em campos de distância (SDF), sombras suaves, gradientes e texto.

use alloc::{format, string::{String, ToString}, vec, vec::Vec};
#[allow(unused_imports)]
use crate::fmath::F32Ext;
use fontdue::{Font, FontSettings, Metrics};
use hashbrown::HashMap;

pub type Color = u32;

pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> Color {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}
pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    argb(255, r, g, b)
}
pub const BLACK: Color = rgb(0, 0, 0);
pub const WHITE: Color = rgb(255, 255, 255);

/// Multiplica o alpha da cor por `k` (0..1).
pub fn fade(c: Color, k: f32) -> Color {
    let a = ((c >> 24) as f32 * k.clamp(0.0, 1.0)).round() as u32;
    (a << 24) | (c & 0x00FF_FFFF)
}
/// Matriz de Bayer 4x4 (limiares 0..16) para o pontilhado dos gradientes.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Canais (A, R, G, B) de um gradiente vertical na altura `t`, ainda com a fração (sem arredondar).
#[inline]
fn grad_row(a: Color, b: Color, t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| { let x = ((a >> s) & 255) as f32; let y = ((b >> s) & 255) as f32; x + (y - x) * t };
    [ch(24), ch(16), ch(8), ch(0)]
}

/// Cor de um pixel do gradiente com pontilhado ordenado. Um gradiente escuro e suave (a barra das janelas vai de
/// #141418 a #1c1c22) tem só 8 a 10 tons inteiros na altura toda: com um tom por linha apareciam faixas, e como R, G e
/// B mudam em linhas diferentes, as faixas alternavam cinza e azulado ("riscos" na tela). Cada pixel agora escolhe um
/// dos dois tons vizinhos pelo padrão de Bayer, e o olho vê a transição contínua.
#[inline]
pub fn grad_px(row: &[f32; 4], x: i32, y: i32) -> Color {
    let th = (BAYER[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0;
    let q = |v: f32| { let i = v as u32; (if v - i as f32 > th { i + 1 } else { i }).min(255) };
    q(row[0]) << 24 | q(row[1]) << 16 | q(row[2]) << 8 | q(row[3])
}

pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let x = ((a >> s) & 255) as f32;
        let y = ((b >> s) & 255) as f32;
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
        Rect {
            x: a.x + (b.x - a.x) * t,
            y: a.y + (b.y - a.y) * t,
            w: a.w + (b.w - a.w) * t,
            h: a.h + (b.h - a.h) * t,
        }
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

#[derive(Clone, Copy)]
pub enum Paint {
    Solid(Color),
    /// Gradiente vertical (topo, base) ao longo da altura da forma.
    VGrad(Color, Color),
}

/// Fonte de um texto. As fontes do Fer (C3.195):
/// - **FerUi** (interface): `Light`, `Regular`, `Semi` e `Bold`;
/// - **Ferlibri** (documentos, sites com Calibri/Arial/Helvetica): `Doc` e `DocBold`;
/// - **FerCon** (código e terminal, zero cortado): `Mono` e `MonoBold`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Weight {
    Light,
    Regular,
    Semi,
    Mono,
    Bold,
    Doc,
    DocBold,
    MonoBold,
}

/// Arquivos das fontes, na ordem de `Fonts::idx` (ver `assets/README.md` e `tools/generators/make-fer-fonts.py`).
const FONT_FILES: [&[u8]; 12] = [
    include_bytes!("../assets/FerUi-Light.ttf"),
    include_bytes!("../assets/FerUi-Regular.ttf"),
    include_bytes!("../assets/FerUi-Semibold.ttf"),
    include_bytes!("../assets/FerCon-Regular.ttf"),
    include_bytes!("../assets/FerUi-Bold.ttf"),
    include_bytes!("../assets/Ferlibri-Regular.ttf"),
    include_bytes!("../assets/Ferlibri-Bold.ttf"),
    include_bytes!("../assets/FerCon-Bold.ttf"),
    // C32: FerStyle Sans (o estilo FerStyle troca a FerUi por ela; `theme::font_index`)
    include_bytes!("../assets/FerStyleSans-Light.ttf"),
    include_bytes!("../assets/FerStyleSans-Regular.ttf"),
    include_bytes!("../assets/FerStyleSans-Medium.ttf"),
    include_bytes!("../assets/FerStyleSans-Bold.ttf"),
];

pub struct Fonts {
    /// Cada fonte só é lida na primeira vez que alguém escreve com ela (a Ferlibri, por exemplo, só nas páginas que a
    /// pedem): o `fontdue` expande os glifos na memória ao ler.
    fonts: [core::cell::OnceCell<Font>; 12],
    cache: HashMap<(u8, char, u32), (Metrics, Vec<u8>)>,
    /// C32: texto de conteúdo (páginas da web): fica fora do estilo do sistema.
    pub raw: bool,
}

impl Fonts {
    pub fn new() -> Fonts {
        Fonts { fonts: Default::default(), cache: HashMap::new(), raw: false }
    }
    fn font(&self, i: usize) -> &Font {
        self.fonts[i].get_or_init(|| Font::from_bytes(FONT_FILES[i], FontSettings::default()).expect("fonte invalida"))
    }
    /// Arquivo da fonte para o peso, no estilo do sistema (FerStyle Sans no lugar da FerUi).
    fn file(&self, w: Weight) -> usize {
        if !self.raw { if let Some(i) = crate::theme::font_index(w) { return i; } }
        Self::idx(w)
    }
    fn idx(w: Weight) -> usize {
        match w {
            Weight::Light => 0,
            Weight::Regular => 1,
            Weight::Semi => 2,
            Weight::Mono => 3,
            Weight::Bold => 4,
            Weight::Doc => 5,
            Weight::DocBold => 6,
            Weight::MonoBold => 7,
        }
    }
    fn glyph(&mut self, w: Weight, ch: char, px: f32) -> &(Metrics, Vec<u8>) {
        let key = (self.file(w) as u8, ch, px.round().max(1.0) as u32);
        if !self.cache.contains_key(&key) {
            let g = self.font(key.0 as usize).rasterize(ch, key.2 as f32);
            self.cache.insert(key, g);
        }
        &self.cache[&key]
    }
    /// Altura da linha de base. A FerStyle Sans usa a da FerUi do mesmo peso: o texto fica na mesma linha nos dois
    /// estilos e o que foi centralizado para um continua centralizado no outro.
    pub fn ascent(&self, w: Weight, px: f32) -> f32 {
        self.font(Self::idx(w))
            .horizontal_line_metrics(px.round().max(1.0))
            .map(|m| m.ascent)
            .unwrap_or(px * 0.9)
    }
    pub fn width(&mut self, w: Weight, px: f32, s: &str) -> f32 {
        s.chars().map(|c| self.glyph(w, c, px).0.advance_width).sum()
    }
    /// Corta o texto com reticências para caber em `max` pixels.
    pub fn fit(&mut self, w: Weight, px: f32, s: &str, max: f32) -> String {
        if self.width(w, px, s) <= max {
            return s.to_string();
        }
        let mut out = String::new();
        for ch in s.chars() {
            let trial = format!("{out}{ch}…");
            if self.width(w, px, &trial) > max {
                break;
            }
            out.push(ch);
        }
        out.push('…');
        out
    }
    /// Quebra o texto em linhas de no máximo `max_w` pixels.
    pub fn wrap(&mut self, w: Weight, px: f32, s: &str, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut cur = String::new();
        for word in s.split_whitespace() {
            let trial = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if self.width(w, px, &trial) > max_w && !cur.is_empty() {
                lines.push(core::mem::take(&mut cur));
                cur = word.to_string();
            } else {
                cur = trial;
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Alfa inteiro (0..=255+) que `blend` usa para `src` com cobertura `cov`.
#[inline(always)]
fn alpha_of(src: u32, cov: f32) -> u32 {
    (((src >> 24) as f32) * cov + 0.5) as u32
}

/// Mistura `src` sobre `dst` (opaco) com alfa inteiro `a`. Aritmética inteira.
#[inline(always)]
fn blend_a(dst: u32, src: u32, a: u32) -> u32 {
    if a == 0 {
        return dst;
    }
    if a >= 255 {
        return 0xFF00_0000 | (src & 0x00FF_FFFF);
    }
    let ia = 255 - a;
    let ch = |sh: u32| {
        let v = ((src >> sh) & 255) * a + ((dst >> sh) & 255) * ia;
        ((v + 128 + (v >> 8)) >> 8).min(255)
    };
    0xFF00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Mistura `src` sobre `dst` (opaco) com cobertura extra `cov` (0..1). Aritmética inteira.
#[inline]
fn blend(dst: u32, src: u32, cov: f32) -> u32 {
    blend_a(dst, src, alpha_of(src, cov))
}

/// `blend_a` sobre um trecho inteiro com o MESMO `src` e `a` (cobertura constante): SSE2, 4 pixels por vez, resultado idêntico ao escalar.
pub fn blend_span(span: &mut [u32], src: u32, a: u32) {
    if a == 0 {
        return;
    }
    if a >= 255 {
        span.fill(0xFF00_0000 | (src & 0x00FF_FFFF));
        return;
    }
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use core::arch::x86_64::*;
        let z = _mm_setzero_si128();
        let ia = _mm_set1_epi16((255 - a) as i16);
        // src*a por canal, para 2 pixels (lanes de 16 bits): [B G R A B G R A]
        let s8 = _mm_unpacklo_epi8(_mm_set1_epi32(src as i32), z);
        let sa = _mm_mullo_epi16(s8, _mm_set1_epi16(a as i16));
        let (c128, alpha) = (_mm_set1_epi16(128), _mm_set1_epi32(0xFF00_0000u32 as i32));
        let mix = |d: __m128i| -> __m128i {
            let v = _mm_add_epi16(sa, _mm_mullo_epi16(d, ia));
            _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(v, c128), _mm_srli_epi16(v, 8)), 8)
        };
        while i + 4 <= span.len() {
            let ptr = span.as_mut_ptr().add(i) as *mut __m128i;
            let x = _mm_loadu_si128(ptr);
            let lo = mix(_mm_unpacklo_epi8(x, z));
            let hi = mix(_mm_unpackhi_epi8(x, z));
            _mm_storeu_si128(ptr, _mm_or_si128(_mm_packus_epi16(lo, hi), alpha));
            i += 4;
        }
    }
    for p in &mut span[i..] {
        *p = blend_a(*p, src, a);
    }
}

/// C27.6: como `blend_span`, com 4 cores que se repetem a cada 4 pixels (a linha de um gradiente pontilhado). Enquanto um
/// painel abre ele é translúcido, e cada pixel refazia a conta em `f32`. Resultado idêntico ao escalar.
pub fn blend_pat(span: &mut [u32], pat: [u32; 4], a: [u32; 4]) {
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    if a.iter().all(|&a| a <= 255) {
        unsafe {
            use core::arch::x86_64::*;
            let z = _mm_setzero_si128();
            let w = |v: u32| v as i16;
            let (a0, a1) = (_mm_setr_epi16(w(a[0]), w(a[0]), w(a[0]), w(a[0]), w(a[1]), w(a[1]), w(a[1]), w(a[1])), _mm_setr_epi16(w(a[2]), w(a[2]), w(a[2]), w(a[2]), w(a[3]), w(a[3]), w(a[3]), w(a[3])));
            let c255 = _mm_set1_epi16(255);
            let (i0, i1) = (_mm_sub_epi16(c255, a0), _mm_sub_epi16(c255, a1));
            let sp = _mm_loadu_si128(pat.as_ptr() as *const __m128i);
            let (s0, s1) = (_mm_mullo_epi16(_mm_unpacklo_epi8(sp, z), a0), _mm_mullo_epi16(_mm_unpackhi_epi8(sp, z), a1));
            let (c128, alpha) = (_mm_set1_epi16(128), _mm_set1_epi32(0xFF00_0000u32 as i32));
            let mix = |d: __m128i, s: __m128i, ia: __m128i| -> __m128i {
                let v = _mm_add_epi16(s, _mm_mullo_epi16(d, ia));
                _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(v, c128), _mm_srli_epi16(v, 8)), 8)
            };
            while i + 4 <= span.len() {
                let ptr = span.as_mut_ptr().add(i) as *mut __m128i;
                let x = _mm_loadu_si128(ptr);
                let (lo, hi) = (mix(_mm_unpacklo_epi8(x, z), s0, i0), mix(_mm_unpackhi_epi8(x, z), s1, i1));
                _mm_storeu_si128(ptr, _mm_or_si128(_mm_packus_epi16(lo, hi), alpha));
                i += 4;
            }
        }
    }
    for (k, p) in span.iter_mut().enumerate().skip(i) { *p = blend_a(*p, pat[k & 3], a[k & 3]); }
}

/// C27.6: um pixel pré-multiplicado sobre o fundo opaco (a conta de `blit_sprite`).
#[inline(always)]
fn over_px(d: u32, p: u32) -> u32 {
    let a = p >> 24;
    if a == 0 { return d; }
    if a == 255 { return p; }
    let inv = 255 - a;
    let ch = |sh: u32| (((p >> sh) & 255) + (((d >> sh) & 255) * inv + 127) / 255).min(255);
    0xFF00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}
/// C27.6: uma linha de ícone (pré-multiplicada) sobre o fundo, 4 pixels por vez. Idêntico a `over_px` pixel a pixel:
/// `(x + 127) / 255` é o arredondamento ao mais próximo, que em 16 bits é `t = x + 128; (t + (t >> 8)) >> 8`.
pub fn over_row(dst: &mut [u32], src: &[u32]) {
    let n = dst.len().min(src.len());
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use core::arch::x86_64::*;
        let z = _mm_setzero_si128();
        let (c255, c128, am) = (_mm_set1_epi16(255), _mm_set1_epi16(128), _mm_set1_epi32(0xFF00_0000u32 as i32));
        while i + 4 <= n {
            let s = _mm_loadu_si128(src.as_ptr().add(i) as *const __m128i);
            let a = _mm_and_si128(s, am);
            let dp = dst.as_mut_ptr().add(i) as *mut __m128i;
            if _mm_movemask_epi8(_mm_cmpeq_epi32(a, z)) == 0xFFFF { i += 4; continue; }
            if _mm_movemask_epi8(_mm_cmpeq_epi32(a, am)) == 0xFFFF { _mm_storeu_si128(dp, s); i += 4; continue; }
            let d = _mm_loadu_si128(dp);
            let inv = |v: __m128i| _mm_sub_epi16(c255, _mm_shufflehi_epi16(_mm_shufflelo_epi16(v, 0xFF), 0xFF));
            let div = |v: __m128i| { let t = _mm_add_epi16(v, c128); _mm_srli_epi16(_mm_add_epi16(t, _mm_srli_epi16(t, 8)), 8) };
            let lo = div(_mm_mullo_epi16(_mm_unpacklo_epi8(d, z), inv(_mm_unpacklo_epi8(s, z))));
            let hi = div(_mm_mullo_epi16(_mm_unpackhi_epi8(d, z), inv(_mm_unpackhi_epi8(s, z))));
            let mixed = _mm_or_si128(_mm_adds_epu8(_mm_packus_epi16(lo, hi), s), am);
            // onde o ícone é transparente o fundo fica como estava
            let keep = _mm_cmpeq_epi32(a, z);
            _mm_storeu_si128(dp, _mm_or_si128(_mm_and_si128(keep, d), _mm_andnot_si128(keep, mixed)));
            i += 4;
        }
    }
    for (d, &p) in dst[i..n].iter_mut().zip(&src[i..n]) { *d = over_px(*d, p); }
}

/// C27.6: na linha `py`, até onde (distância de `cx`) um retângulo de cantos redondos chega com o contorno deslocado `d`
/// para fora (`d` < 0: para dentro). `None` = a linha não passa por ele. Serve para não calcular a distância pixel a pixel
/// onde a cobertura já se sabe: fora é 0, no miolo é 1; só o fio da borda sobra (1 a 3 pixels por linha de canto).
#[inline]
fn meia_largura(hw: f32, rc: f32, qy: f32, d: f32) -> Option<f32> {
    let (r, y) = (rc + d, qy.max(0.0));
    if r < y || r < 0.0 { None } else { Some(hw + (r * r - y * y).max(0.0).sqrt()) }
}

#[inline]
fn sdf_rrect(px: f32, py: f32, r: Rect, rad: f32) -> f32 {
    let rad = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    let qx = (px - r.cx()).abs() - (r.w * 0.5 - rad);
    let qy = (py - r.cy()).abs() - (r.h * 0.5 - rad);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad
}

#[inline]
fn sdf_seg(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-6 { 0.0 } else { (((px - x0) * dx + (py - y0) * dy) / l2).clamp(0.0, 1.0) };
    let (qx, qy) = (x0 + dx * t - px, y0 + dy * t - py);
    (qx * qx + qy * qy).sqrt()
}

#[inline]
fn coverage(d: f32, edge: f32) -> f32 {
    let s = (0.5 - d / (2.0 * edge)).clamp(0.0, 1.0);
    if edge > 1.0 {
        s * s * (3.0 - 2.0 * s)
    } else {
        s
    }
}

#[derive(Clone, Default)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    clip: (i32, i32, i32, i32),
    /// C22.9: limite do quadro (redesenho parcial): nenhum clip passa daqui, nem o `set_clip(None)` de quem desenha.
    limit: (i32, i32, i32, i32),
    /// C32: desenho de conteúdo (página da web, ícone já pintado no estilo): cores e cantos ficam como pedidos.
    pub raw: bool,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![0xFF00_0000; w * h], clip: (0, 0, w as i32, h as i32), limit: (0, 0, w as i32, h as i32), raw: false }
    }
    /// Tela sobre pixels já prontos (`px.len()` deve ser `w * h`), sem alocar nem preencher outro buffer.
    pub fn from_px(w: usize, h: usize, px: Vec<u32>) -> Canvas {
        debug_assert_eq!(px.len(), w * h);
        Canvas { w, h, px, clip: (0, 0, w as i32, h as i32), limit: (0, 0, w as i32, h as i32), raw: false }
    }
    /// C32: a cor no estilo do sistema (o FerStyle troca a paleta; conteúdo `raw` fica).
    #[inline]
    pub fn tc(&self, c: Color) -> Color { if self.raw || !crate::theme::ferstyle() { c } else { crate::theme::map(c) } }
    #[inline]
    fn tp(&self, p: Paint) -> Paint { match p { Paint::Solid(c) => Paint::Solid(self.tc(c)), Paint::VGrad(a, b) => Paint::VGrad(self.tc(a), self.tc(b)) } }
    #[inline]
    fn tr(&self, rad: f32, r: Rect) -> f32 { if self.raw { rad } else { crate::theme::radius(rad, r.w, r.h) } }
    /// C27.6: o quadro inteiro está liberado (não é o redesenho de um pedaço).
    pub(crate) fn sem_limite(&self) -> bool { self.limit == (0, 0, self.w as i32, self.h as i32) }
    /// C22.9: só a área `(x0, y0, x1, y1)` (pixels) muda até `set_limit(None)`: tudo o que se desenha fica dentro dela.
    pub fn set_limit(&mut self, r: Option<(i32, i32, i32, i32)>) {
        let full = (0, 0, self.w as i32, self.h as i32);
        self.limit = match r { None => full, Some(c) => (c.0.max(0), c.1.max(0), c.2.min(full.2), c.3.min(full.3)) };
        self.clip = self.limit;
    }
    fn lim(&self, c: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
        (c.0.max(self.limit.0), c.1.max(self.limit.1), c.2.min(self.limit.2), c.3.min(self.limit.3))
    }
    /// Retângulo do clip em índices (x0, y0, x1, y1), vazio se não houver nada.
    fn clip_ix(&self) -> Option<(usize, usize, usize, usize)> {
        let c = self.clip;
        let (x0, y0, x1, y1) = (c.0.max(0), c.1.max(0), c.2.min(self.w as i32), c.3.min(self.h as i32));
        (x0 < x1 && y0 < y1).then_some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
    }
    fn is_full_clip(&self) -> bool { self.clip == (0, 0, self.w as i32, self.h as i32) }
    /// Sem clip nenhum (nem redesenho parcial): o quadro inteiro está sendo desenhado.
    pub fn is_unclipped(&self) -> bool { self.is_full_clip() }
    pub fn fill(&mut self, c: Color) {
        let c = self.tc(c) | 0xFF00_0000;
        if self.is_full_clip() { self.px.iter_mut().for_each(|p| *p = c); return; }
        let Some((x0, y0, x1, y1)) = self.clip_ix() else { return };
        for y in y0..y1 { self.px[y * self.w + x0..y * self.w + x1].fill(c); }
    }
    pub fn get_clip(&self) -> (i32, i32, i32, i32) {
        self.clip
    }
    pub fn set_clip_raw(&mut self, c: (i32, i32, i32, i32)) {
        self.clip = self.lim(c);
    }
    /// Restringe o clip atual à interseção com `r`.
    pub fn clip_intersect(&mut self, r: Rect) {
        let c = self.clip;
        self.clip = (
            c.0.max(r.x.floor() as i32),
            c.1.max(r.y.floor() as i32),
            c.2.min((r.x + r.w).ceil() as i32),
            c.3.min((r.y + r.h).ceil() as i32),
        );
    }
    pub fn set_clip(&mut self, r: Option<Rect>) {
        let c = match r {
            None => (0, 0, self.w as i32, self.h as i32),
            Some(r) => (
                (r.x.floor() as i32).max(0),
                (r.y.floor() as i32).max(0),
                ((r.x + r.w).ceil() as i32).min(self.w as i32),
                ((r.y + r.h).ceil() as i32).min(self.h as i32),
            ),
        };
        self.clip = self.lim(c);
    }
    fn bounds(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Option<(i32, i32, i32, i32)> {
        let b = (
            (x0.floor() as i32).max(self.clip.0),
            (y0.floor() as i32).max(self.clip.1),
            (x1.ceil() as i32).min(self.clip.2),
            (y1.ceil() as i32).min(self.clip.3),
        );
        if b.0 < b.2 && b.1 < b.3 {
            Some(b)
        } else {
            None
        }
    }

    /// Preenche uma região definida por um SDF.
    #[allow(clippy::too_many_arguments)]
    fn shape<F: Fn(f32, f32) -> f32>(
        &mut self,
        bb: (f32, f32, f32, f32),
        grad: (f32, f32),
        sdf: F,
        edge: f32,
        paint: Paint,
        alpha: f32,
    ) {
        let Some((x0, y0, x1, y1)) = self.bounds(bb.0, bb.1, bb.2, bb.3) else { return };
        let gh = (grad.1 - grad.0).max(1.0);
        for y in y0..y1 {
            let grow = match paint { Paint::VGrad(a, b) => Some(grad_row(a, b, (y as f32 + 0.5 - grad.0) / gh)), Paint::Solid(_) => None };
            let row = y as usize * self.w;
            for x in x0..x1 {
                let cov = coverage(sdf(x as f32 + 0.5, y as f32 + 0.5), edge) * alpha;
                if cov > 0.003 {
                    let col = match (&grow, paint) { (Some(g), _) => grad_px(g, x, y), (None, Paint::Solid(c)) => c, (None, _) => 0 };
                    let p = &mut self.px[row + x as usize];
                    *p = blend(*p, col, cov);
                }
            }
        }
    }

    pub fn rrect(&mut self, r: Rect, rad: f32, paint: Paint, alpha: f32) {
        let (rad, paint) = (self.tr(rad, r), self.tp(paint));
        let Some((x0, y0, x1, y1)) = self.bounds(r.x - 1.0, r.y - 1.0, r.x + r.w + 1.0, r.y + r.h + 1.0) else { return };
        let rc = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
        let (hw, hh) = (r.w * 0.5 - rc, r.h * 0.5 - rc);
        let (cx, cy) = (r.cx(), r.cy());
        let l = hw - 0.5;
        let gh = r.h.max(1.0);
        let (bx0, bx1) = (x0, x1);
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            // C27.6: só o trecho da linha que a forma alcança (+1 pixel de folga)
            let Some(ow) = meia_largura(hw, rc, (py - cy).abs() - hh, 0.52) else { continue };
            let x0 = ((cx - ow - 1.5).floor() as i32).clamp(bx0, bx1);
            let x1 = ((cx + ow + 1.5).ceil() as i32).clamp(x0, bx1);
            let grow = match paint { Paint::VGrad(a, b) => Some(grad_row(a, b, (py - r.y) / gh)), Paint::Solid(_) => None };
            let solid = match paint { Paint::Solid(c) => c, Paint::VGrad(..) => 0 };
            let col_at = |x: i32| -> Color { match &grow { Some(g) => grad_px(g, x, y), None => solid } };
            let qy = (py - cy).abs() - hh;
            let (mut ia, mut ib) = (x1, x1);
            if qy < -0.5 && l > 0.0 {
                ia = (((cx - l - 0.5).ceil() as i32).max(x0)).min(x1);
                ib = (((cx + l - 0.5).floor() as i32 + 1).min(x1)).max(ia);
            }
            // C27.6: o miolo dos cantos (cobertura 1) entra no trecho copiado de uma vez
            if alpha > 0.003 && (alpha < 0.995 || alpha >= 1.0) && rc >= 1.0 {
                if let Some(iw) = meia_largura(hw, rc, qy, -0.52).map(|v| v - 1.0).filter(|&v| v > 0.0) {
                    let a = ((cx - iw - 0.5).ceil() as i32).clamp(x0, x1);
                    let b = ((cx + iw - 0.5).floor() as i32 + 1).clamp(a, x1);
                    if ib <= ia { (ia, ib) = (a, b); } else if b > a { (ia, ib) = (ia.min(a), ib.max(b)); }
                }
            }
            let row = y as usize * self.w;
            let edge = |x: i32| coverage(sdf_rrect(x as f32 + 0.5, py, r, rad), 0.5) * alpha;
            // linhas de topo/base/pilula (qy >= 0): no trecho central (qx <= 0) o SDF so depende de y -> cobertura constante na linha
            if qy >= 0.0 && ib <= ia {
                let flat = |x: i32| ((x as f32 + 0.5) - cx).abs() - hw <= 0.0;
                let mut fl = (((cx - hw - 0.5).ceil() as i32).max(x0)).min(x1);
                let mut fr = (((cx + hw - 0.5).floor() as i32 + 1).min(x1)).max(fl);
                while fl > x0 && flat(fl - 1) { fl -= 1; }
                while fl < fr && !flat(fl) { fl += 1; }
                while fr < x1 && flat(fr) { fr += 1; }
                while fr > fl && !flat(fr - 1) { fr -= 1; }
                for x in x0..fl {
                    let cov = edge(x);
                    if cov > 0.003 {
                        let p = &mut self.px[row + x as usize];
                        *p = blend(*p, col_at(x), cov);
                    }
                }
                if fr > fl {
                    let cov = edge(fl);
                    if cov > 0.003 {
                        if grow.is_some() {
                            for x in fl..fr { let p = &mut self.px[row + x as usize]; *p = blend(*p, col_at(x), cov); }
                        } else {
                            blend_span(&mut self.px[row + fl as usize..row + fr as usize], solid, alpha_of(solid, cov));
                        }
                    }
                }
                for x in fr..x1 {
                    let cov = edge(x);
                    if cov > 0.003 {
                        let p = &mut self.px[row + x as usize];
                        *p = blend(*p, col_at(x), cov);
                    }
                }
                continue;
            }
            for x in x0..ia {
                let cov = edge(x);
                if cov > 0.003 {
                    let p = &mut self.px[row + x as usize];
                    *p = blend(*p, col_at(x), cov);
                }
            }
            if ib > ia {
                if let Some(g) = &grow {
                    // gradiente com o pontilhado: o padrão de Bayer se repete a cada 4 pixels, então a linha tem só 4
                    // cores (C22.9: antes cada pixel refazia a conta; era quase metade do quadro de uma janela aberta)
                    let pat = [grad_px(g, 0, y), grad_px(g, 1, y), grad_px(g, 2, y), grad_px(g, 3, y)];
                    if alpha >= 0.995 && pat.iter().all(|c| c >> 24 == 255) {
                        let span = &mut self.px[row + ia as usize..row + ib as usize];
                        for (k, p) in span.iter_mut().enumerate() { *p = pat[(ia as usize + k) & 3]; }
                    } else {
                        // o padrão alinhado ao começo do trecho (C27.6)
                        let pat: [u32; 4] = core::array::from_fn(|k| pat[(ia as usize + k) & 3]);
                        let a = pat.map(|c| if alpha >= 0.995 && (c >> 24) == 255 { 255 } else { alpha_of(c, alpha) });
                        blend_pat(&mut self.px[row + ia as usize..row + ib as usize], pat, a);
                    }
                } else {
                    let span = &mut self.px[row + ia as usize..row + ib as usize];
                    if alpha >= 0.995 && (solid >> 24) == 255 {
                        span.fill(solid);
                    } else {
                        blend_span(span, solid, alpha_of(solid, alpha));
                    }
                }
            }
            for x in ib..x1 {
                let cov = edge(x);
                if cov > 0.003 {
                    let p = &mut self.px[row + x as usize];
                    *p = blend(*p, col_at(x), cov);
                }
            }
        }
    }
    pub fn rrect_stroke(&mut self, r: Rect, rad: f32, thick: f32, c: Color) {
        let (rad, c) = (self.tr(rad, r), self.tc(c));
        let Some((x0, y0, x1, y1)) = self.bounds(r.x - 1.0, r.y - 1.0, r.x + r.w + 1.0, r.y + r.h + 1.0) else { return };
        let rc = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
        let (hw, hh) = (r.w * 0.5 - rc, r.h * 0.5 - rc);
        let (cx, cy) = (r.cx(), r.cy());
        let band = thick + 1.5;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            // nas linhas retas só as bordas esquerda/direita têm traço; nos cantos/topo/base a linha toda
            let mut spans: [(i32, i32); 2];
            if (py - cy).abs() <= hh {
                let l0 = ((r.x - band).floor() as i32).max(x0);
                let l1 = ((r.x + band).ceil() as i32).min(x1);
                let r0 = (((r.x + r.w) - band).floor() as i32).max(x0).max(l1);
                let r1 = (((r.x + r.w) + band).ceil() as i32).min(x1);
                spans = [(l0, l1.max(l0)), (r0, r1.max(r0))];
            } else {
                // C27.6: nos cantos, só entre o contorno de fora e o de dentro do traço
                let qy = (py - cy).abs() - hh;
                let Some(ow) = meia_largura(hw, rc, qy, 0.52) else { continue };
                let (a, b) = (((cx - ow - 1.5).floor() as i32).clamp(x0, x1), ((cx + ow + 1.5).ceil() as i32).clamp(x0, x1));
                spans = [(a, b), (b, b)];
                if let Some(iw) = meia_largura(hw, rc, qy, -thick - 0.52).map(|v| v - 1.0).filter(|&v| v > 0.0) {
                    let (c, d) = (((cx - iw - 0.5).ceil() as i32).clamp(a, b), ((cx + iw - 0.5).floor() as i32 + 1).clamp(a, b));
                    if d > c { spans = [(a, c), (d, b)]; }
                }
            }
            let row = y as usize * self.w;
            for (a, b) in spans {
                for x in a..b {
                    let d = (sdf_rrect(x as f32 + 0.5, py, r, rad) + thick * 0.5).abs() - thick * 0.5;
                    let cov = coverage(d, 0.5);
                    if cov > 0.003 {
                        let p = &mut self.px[row + x as usize];
                        *p = blend(*p, c, cov);
                    }
                }
            }
        }
    }
    /// Sombra suave. Assume que a forma opaca é desenhada em seguida por cima: o miolo da forma
    /// (recuado pelo raio) é pulado, então o custo é proporcional ao contorno e não à área.
    pub fn shadow(&mut self, r: Rect, rad: f32, blur: f32, dy: f32, c: Color) {
        let rad = self.tr(rad, r);
        let s = Rect::new(r.x, r.y + dy, r.w, r.h);
        // a cobertura é 0 a partir de d >= edge (= blur): uma margem de blur+1 já cobre tudo
        let m = blur.max(1.01) + 1.0;
        let Some((x0, y0, x1, y1)) = self.bounds(s.x - m, s.y - m, s.x + s.w + m, s.y + s.h + m) else { return };
        let rc = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
        // miolo coberto: retângulo original (sem deslocamento) recuado pelo raio
        let (ix0, ix1) = ((r.x + rc).ceil() as i32, (r.x + r.w - rc).floor() as i32);
        let (iy0, iy1) = ((r.y + rc).ceil() as i32, (r.y + r.h - rc).floor() as i32);
        let edge = blur.max(1.01);
        // Fora dos cantos o SDF so depende de UMA coordenada: nas linhas de topo/base (qy >= 0) e no trecho central (qx <= 0)
        // a cobertura e constante na linha; nas linhas retas (qy < 0) e fora do trecho central (qx >= 0) ela so depende de x
        // (tabela por coluna, calculada uma vez). So os cantos (e o raro miolo fora do retangulo pulado) chamam o SDF por pixel.
        let rad_c = rad.min(s.w * 0.5).min(s.h * 0.5).max(0.0);
        let (hwx, hhy, (scx, scy)) = (s.w * 0.5 - rad_c, s.h * 0.5 - rad_c, (s.cx(), s.cy()));
        let qx_of = |x: i32| ((x as f32 + 0.5) - scx).abs() - hwx;
        let mut fl = (((scx - hwx - 0.5).ceil() as i32).max(x0)).min(x1);
        let mut fr = (((scx + hwx - 0.5).floor() as i32 + 1).min(x1)).max(fl);
        while fl > x0 && qx_of(fl - 1) <= 0.0 { fl -= 1; }
        while fl < fr && qx_of(fl) > 0.0 { fl += 1; }
        while fr < x1 && qx_of(fr) <= 0.0 { fr += 1; }
        while fr > fl && qx_of(fr - 1) > 0.0 { fr -= 1; }
        // [fl, fr) = pixels com qx <= 0. Para linhas retas o "miolo" estrito (qx < 0) e [sl, sr) dentro dele.
        let (mut sl, mut sr) = (fl, fr);
        while sl < sr && qx_of(sl) >= 0.0 { sl += 1; }
        while sr > sl && qx_of(sr - 1) >= 0.0 { sr -= 1; }
        let mut col_a: Vec<u32> = Vec::new(); // alfa inteiro por coluna (so para qx >= 0), preenchida na 1a linha reta
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let row = y as usize * self.w;
            let inner = y >= iy0 && y < iy1 && ix1 > ix0;
            let qy = (py - scy).abs() - hhy;
            // aplica f(x) em [a, b) sem o miolo pulado
            let (gap0, gap1) = if inner { (ix0, ix1) } else { (x1, x1) };
            // C27.6: fora do alcance do borrão (no canto) não há nada a somar
            let (va, vb) = match meia_largura(hwx, rad_c, qy, edge + 0.02) {
                Some(v) => (((scx - v - 1.5).floor() as i32), ((scx + v + 1.5).ceil() as i32)),
                None => (x1, x0),
            };
            let slow = |px: &mut [u32], a: i32, b: i32| {
                for x in a.max(va)..b.min(vb) {
                    if x >= gap0 && x < gap1 { continue; }
                    let cov = coverage(sdf_rrect(x as f32 + 0.5, py, s, rad), edge);
                    if cov > 0.003 {
                        let p = &mut px[row + x as usize];
                        *p = blend(*p, c, cov);
                    }
                }
            };
            if qy >= 0.0 {
                slow(&mut self.px, x0, fl);
                if fr > fl {
                    let cov = coverage(sdf_rrect(fl as f32 + 0.5, py, s, rad), edge);
                    if cov > 0.003 {
                        let a = alpha_of(c, cov);
                        // [fl, fr) menos o miolo pulado [gap0, gap1)
                        for (u, v) in [(fl, gap0.clamp(fl, fr)), (gap1.clamp(fl, fr), fr)] {
                            if v > u { blend_span(&mut self.px[row + u as usize..row + v as usize], c, a); }
                        }
                    }
                }
                slow(&mut self.px, fr.max(x0), x1);
            } else {
                if col_a.is_empty() {
                    col_a = (x0..x1)
                        .map(|x| {
                            if qx_of(x) >= 0.0 {
                                let cov = coverage(sdf_rrect(x as f32 + 0.5, py, s, rad), edge);
                                if cov > 0.003 { alpha_of(c, cov) } else { 0 }
                            } else {
                                0
                            }
                        })
                        .collect();
                }
                // [x0, x1) menos o miolo pulado: so as faixas das bordas (o miolo nao e visitado)
                let (g0, g1) = (gap0.clamp(x0, x1), gap1.clamp(x0, x1));
                for (u, v) in [(x0, g0), (g1, x1)] {
                    for x in u..v {
                        if x >= sl && x < sr {
                            let cov = coverage(sdf_rrect(x as f32 + 0.5, py, s, rad), edge);
                            if cov > 0.003 {
                                let p = &mut self.px[row + x as usize];
                                *p = blend(*p, c, cov);
                            }
                        } else {
                            let a = col_a[(x - x0) as usize];
                            if a != 0 {
                                let p = &mut self.px[row + x as usize];
                                *p = blend_a(*p, c, a);
                            }
                        }
                    }
                }
            }
        }
    }
    /// Escurece a região multiplicando os canais (inteiro empacotado; SSE2 quando houver: 4 pixels por vez).
    pub fn darken(&mut self, r: Rect, a: f32) {
        let Some((x0, y0, x1, y1)) = self.bounds(r.x, r.y, r.x + r.w, r.y + r.h) else { return };
        let k = ((1.0 - a.clamp(0.0, 1.0)) * 256.0) as u32;
        for y in y0..y1 {
            let row = y as usize * self.w;
            darken_in_place(&mut self.px[row + x0 as usize..row + x1 as usize], k);
        }
    }

    /// Copia `src` para o canvas inteiro ja escurecido por `a` (0 = igual, 1 = preto) numa so passada (copia + escurece).
    /// Mesmo resultado de `copy_from` + `darken` do quadro todo, com metade do trafego de memoria.
    pub fn copy_darkened_from(&mut self, src: &Canvas, a: f32) {
        if src.w != self.w || src.h != self.h { return; }
        let k = ((1.0 - a.clamp(0.0, 1.0)) * 256.0) as u32;
        if self.is_full_clip() { darken_copy(&mut self.px, &src.px, k); return; }
        let Some((x0, y0, x1, y1)) = self.clip_ix() else { return };
        for y in y0..y1 { let o = y * self.w; darken_copy(&mut self.px[o + x0..o + x1], &src.px[o + x0..o + x1], k); }
    }
    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, paint: Paint, alpha: f32) {
        let paint = self.tp(paint);
        self.shape(
            (cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0),
            (cy - r, cy + r),
            |x, y| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r,
            0.5,
            paint,
            alpha,
        );
    }
    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, thick: f32, c: Color) {
        let c = self.tc(c);
        let m = r + thick;
        self.shape(
            (cx - m, cy - m, cx + m, cy + m),
            (cy - r, cy + r),
            |x, y| (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r).abs() - thick * 0.5,
            0.5,
            Paint::Solid(c),
            1.0,
        );
    }
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, c: Color) {
        let c = self.tc(c);
        let m = thick * 0.5 + 1.0;
        self.shape(
            (x0.min(x1) - m, y0.min(y1) - m, x0.max(x1) + m, y0.max(y1) + m),
            (0.0, 1.0),
            |x, y| sdf_seg(x, y, x0, y0, x1, y1) - thick * 0.5,
            0.5,
            Paint::Solid(c),
            1.0,
        );
    }
    pub fn polyline(&mut self, pts: &[(f32, f32)], thick: f32, c: Color) {
        for w in pts.windows(2) {
            self.line(w[0].0, w[0].1, w[1].0, w[1].1, thick, c);
        }
    }
    /// Arco com pontas arredondadas. Ângulos em radianos (0 = direita, sentido horário na tela).
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, thick: f32, c: Color) {
        let c = self.tc(c);
        let mid = (a0 + a1) * 0.5;
        let half = (a1 - a0) * 0.5;
        let m = r + thick;
        self.shape(
            (cx - m, cy - m, cx + m, cy + m),
            (0.0, 1.0),
            move |x, y| {
                let ang = (y - cy).atan2(x - cx);
                let mut da = ang - mid;
                while da > core::f32::consts::PI {
                    da -= core::f32::consts::TAU;
                }
                while da < -core::f32::consts::PI {
                    da += core::f32::consts::TAU;
                }
                let da = da.clamp(-half, half);
                let (qx, qy) = (cx + r * (mid + da).cos(), cy + r * (mid + da).sin());
                ((x - qx).powi(2) + (y - qy).powi(2)).sqrt() - thick * 0.5
            },
            0.5,
            Paint::Solid(c),
            1.0,
        );
    }
    /// União de polígonos convexos (vértices em sentido horário na tela).
    pub fn polys(&mut self, polys: &[Vec<(f32, f32)>], c: Color, alpha: f32) {
        let c = self.tc(c);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in polys.iter().flatten() {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        self.shape(
            (x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0),
            (0.0, 1.0),
            |x, y| {
                let mut best = f32::MAX;
                for poly in polys {
                    let n = poly.len();
                    let mut d = f32::MIN;
                    for i in 0..n {
                        let (a, b) = (poly[i], poly[(i + 1) % n]);
                        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                        let l = (ex * ex + ey * ey).sqrt().max(1e-6);
                        d = d.max(((x - a.0) * ey - (y - a.1) * ex) / l);
                    }
                    best = best.min(d);
                }
                best
            },
            0.5,
            Paint::Solid(c),
            alpha,
        );
    }
    pub fn tri(&mut self, a: (f32, f32), b: (f32, f32), c2: (f32, f32), col: Color) {
        // garante orientação horária na tela (área com sinal positiva)
        let area = (b.0 - a.0) * (c2.1 - a.1) - (b.1 - a.1) * (c2.0 - a.0);
        let poly = if area > 0.0 { vec![a, b, c2] } else { vec![a, c2, b] };
        self.polys(&[poly], col, 1.0);
    }
    /// Brilho radial suave.
    pub fn glow(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: Color) {
        let c = self.tc(c);
        let Some((x0, y0, x1, y1)) = self.bounds(cx - rx, cy - ry, cx + rx, cy + ry) else { return };
        for y in y0..y1 {
            let row = y as usize * self.w;
            for x in x0..x1 {
                let dx = (x as f32 + 0.5 - cx) / rx;
                let dy = (y as f32 + 0.5 - cy) / ry;
                let d2 = dx * dx + dy * dy;
                if d2 < 1.0 {
                    let k = (1.0 - d2).powi(2);
                    let p = &mut self.px[row + x as usize];
                    *p = blend(*p, c, k);
                }
            }
        }
    }

    /// Escreve texto; `y` é o topo da linha. Retorna a largura.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, f: &mut Fonts, w: Weight, size: f32, s: &str, x: f32, y: f32, align: Align, c: Color) -> f32 {
        let c = self.tc(c);
        let tw = f.width(w, size, s);
        let mut pen = match align {
            Align::Left => x,
            Align::Center => x - tw * 0.5,
            Align::Right => x - tw,
        };
        let base = (y + f.ascent(w, size)).round();
        // C22.9: linha inteira fora do clip (redesenho parcial): só a largura importa
        if base + size * 0.5 < self.clip.1 as f32 || base - size * 1.3 >= self.clip.3 as f32 || pen > self.clip.2 as f32 || pen + tw < self.clip.0 as f32 { return tw; }
        for ch in s.chars() {
            let g = f.glyph(w, ch, size);
            let m = g.0;
            let bmp = &g.1;
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = base as i32 - m.ymin - m.height as i32;
            for row in 0..m.height {
                let py = gy + row as i32;
                if py < self.clip.1 || py >= self.clip.3 {
                    continue;
                }
                for col in 0..m.width {
                    let pxx = gx + col as i32;
                    if pxx < self.clip.0 || pxx >= self.clip.2 {
                        continue;
                    }
                    let cov = bmp[row * m.width + col];
                    if cov > 0 {
                        let p = &mut self.px[py as usize * self.w + pxx as usize];
                        *p = blend(*p, c, cov as f32 / 255.0);
                    }
                }
            }
            pen += m.advance_width;
        }
        tw
    }

    /// C3.121: pinta o retângulo inteiro `(x, y, w, h)` (pixels exatos, sem antisserrilhado) com `c`, respeitando o clip.
    /// Devolve o retângulo que de fato foi pintado (`None` se o clip o escondeu por inteiro).
    pub fn fill_ix(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) -> Option<(usize, usize, usize, usize)> {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let (x0, y0) = (x.max(cx0).max(0), y.max(cy0).max(0));
        let (x1, y1) = ((x + w).min(cx1).min(self.w as i32), (y + h).min(cy1).min(self.h as i32));
        if x1 <= x0 || y1 <= y0 { return None; }
        for yy in y0..y1 {
            let o = yy as usize * self.w;
            self.px[o + x0 as usize..o + x1 as usize].fill(c);
        }
        Some((x0 as usize, y0 as usize, (x1 - x0) as usize, (y1 - y0) as usize))
    }
    /// C3.121: todos os pixels do retângulo `(x, y, w, h)` valem `c`? (Falso se o retângulo sai do canvas.)
    pub fn all_eq(&self, r: (usize, usize, usize, usize), c: u32) -> bool {
        let (x, y, w, h) = r;
        if w == 0 || h == 0 || x + w > self.w || y + h > self.h { return false; }
        (y..y + h).all(|yy| self.px[yy * self.w + x..yy * self.w + x + w].iter().all(|&p| p == c))
    }

    /// Copia (opaco, 1:1) o trecho de `src` que começa em (sx, sy) para (dx, dy), respeitando o clip.
    pub fn blit_region(&mut self, src: &Canvas, sx: i32, sy: i32, dx: i32, dy: i32, w: i32, h: i32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let x0 = dx.max(cx0).max(0);
        let y0 = dy.max(cy0).max(0);
        let x1 = (dx + w).min(cx1).min(self.w as i32);
        let y1 = (dy + h).min(cy1).min(self.h as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        for y in y0..y1 {
            let syy = sy + (y - dy);
            if syy < 0 || syy >= src.h as i32 {
                continue;
            }
            let sxx0 = sx + (x0 - dx);
            let n = (x1 - x0).min(src.w as i32 - sxx0).min(src.w as i32);
            if sxx0 < 0 || n <= 0 {
                continue;
            }
            let s0 = syy as usize * src.w + sxx0 as usize;
            let d0 = y as usize * self.w + x0 as usize;
            self.px[d0..d0 + n as usize].copy_from_slice(&src.px[s0..s0 + n as usize]);
        }
    }
    /// Cola outro canvas escalado dentro de um retângulo arredondado.
    pub fn blit_scaled(&mut self, src: &Canvas, dst: Rect, rad: f32, alpha: f32) {
        let rad = self.tr(rad, dst);
        if src.w == 0 || src.h == 0 || dst.w < 1.0 || dst.h < 1.0 || alpha <= 0.0 {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.bounds(dst.x - 1.0, dst.y - 1.0, dst.x + dst.w + 1.0, dst.y + dst.h + 1.0) else {
            return;
        };
        let sx = src.w as f32 / dst.w;
        let sy = src.h as f32 / dst.h;
        let down = sx > 2.0;
        let sample = |u: f32, v: f32| -> [f32; 3] {
            // fonte de 1 px: o limite fica em 0 (antes o clamp entrava em panic com min > max)
            let max_u = (src.w as f32 - 1.0).max(0.0);
            let max_v = (src.h as f32 - 1.0).max(0.0);
            let u = (u - 0.5).clamp(0.0, max_u);
            let v = (v - 0.5).clamp(0.0, max_v);
            let (iu, iv) = (u as usize, v as usize);
            let (iu1, iv1) = ((iu + 1).min(src.w - 1), (iv + 1).min(src.h - 1));
            let (fu, fv) = (u - iu as f32, v - iv as f32);
            let g = |x: usize, y: usize| src.px[y * src.w + x];
            let (p00, p10, p01, p11) = (g(iu, iv), g(iu1, iv), g(iu, iv1), g(iu1, iv1));
            let mut out = [0.0; 3];
            for (i, s) in [16u32, 8, 0].iter().enumerate() {
                let c = |p: u32| ((p >> s) & 255) as f32;
                let top = c(p00) * (1.0 - fu) + c(p10) * fu;
                let bot = c(p01) * (1.0 - fu) + c(p11) * fu;
                out[i] = top * (1.0 - fv) + bot * fv;
            }
            out
        };
        for y in y0..y1 {
            let row = y as usize * self.w;
            for x in x0..x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let cov = coverage(sdf_rrect(fx, fy, dst, rad), 0.5) * alpha;
                if cov <= 0.003 {
                    continue;
                }
                let (u, v) = ((fx - dst.x) * sx, (fy - dst.y) * sy);
                let col = if down {
                    let (du, dv) = (sx * 0.25, sy * 0.25);
                    let mut acc = [0.0f32; 3];
                    for (ou, ov) in [(-du, -dv), (du, -dv), (-du, dv), (du, dv)] {
                        let s = sample(u + ou, v + ov);
                        for i in 0..3 {
                            acc[i] += s[i] * 0.25;
                        }
                    }
                    acc
                } else {
                    sample(u, v)
                };
                let c = 0xFF00_0000 | ((col[0] as u32) << 16) | ((col[1] as u32) << 8) | col[2] as u32;
                let p = &mut self.px[row + x as usize];
                *p = blend(*p, c, cov);
            }
        }
    }

    /// Versão rápida de `blit_scaled` para animações: amostragem pelo vizinho mais próximo, miolo
    /// do retângulo copiado sem calcular cobertura. Ideal enquanto a imagem está em movimento.
    pub fn blit_scaled_nearest(&mut self, src: &Canvas, dst: Rect, rad: f32, alpha: f32) {
        let rad = self.tr(rad, dst);
        if dst.w < 1.0 || dst.h < 1.0 || alpha <= 0.0 {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.bounds(dst.x - 1.0, dst.y - 1.0, dst.x + dst.w + 1.0, dst.y + dst.h + 1.0) else { return };
        let (sx, sy) = (src.w as f32 / dst.w, src.h as f32 / dst.h);
        let xmap: Vec<usize> = (x0..x1).map(|x| (((x as f32 + 0.5 - dst.x) * sx) as i32).clamp(0, src.w as i32 - 1) as usize).collect();
        let rc = rad.min(dst.w * 0.5).min(dst.h * 0.5).max(0.0);
        let (hw, hh) = (dst.w * 0.5 - rc, dst.h * 0.5 - rc);
        let l = hw - 0.5;
        let (cx, cy) = (dst.cx(), dst.cy());
        let ia_f = if l > 0.0 { Some(((cx - l - 0.5).ceil() as i32, (cx + l - 0.5).floor() as i32 + 1)) } else { None };
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let srow = (((py - dst.y) * sy) as i32).clamp(0, src.h as i32 - 1) as usize * src.w;
            let row = y as usize * self.w;
            let (ia, ib) = match ia_f {
                Some((a, b)) if (py - cy).abs() - hh < -0.5 => (a.clamp(x0, x1), b.clamp(x0, x1)),
                _ => (x1, x1),
            };
            let (ia, ib) = (ia, ib.max(ia));
            for x in x0..ia {
                let cov = coverage(sdf_rrect(x as f32 + 0.5, py, dst, rad), 0.5) * alpha;
                if cov > 0.003 {
                    let p = &mut self.px[row + x as usize];
                    *p = blend(*p, src.px[srow + xmap[(x - x0) as usize]], cov);
                }
            }
            if ib > ia {
                // C27.6: os trechos já fatiados (sem conferir limite a cada pixel)
                let (line, map) = (&src.px[srow..srow + src.w], &xmap[(ia - x0) as usize..(ib - x0) as usize]);
                let out = &mut self.px[row + ia as usize..row + ib as usize];
                if alpha >= 0.995 {
                    for (p, &m) in out.iter_mut().zip(map) { *p = line[m]; }
                } else {
                    let opaque = alpha_of(0xFF00_0000, alpha);
                    for (p, &m) in out.iter_mut().zip(map) {
                        let c = line[m];
                        *p = blend_a(*p, c, if c >> 24 == 255 { opaque } else { alpha_of(c, alpha) });
                    }
                }
            }
            for x in ib..x1 {
                let cov = coverage(sdf_rrect(x as f32 + 0.5, py, dst, rad), 0.5) * alpha;
                if cov > 0.003 {
                    let p = &mut self.px[row + x as usize];
                    *p = blend(*p, src.px[srow + xmap[(x - x0) as usize]], cov);
                }
            }
        }
    }

    /// Escolhe o custo pela situação: em movimento (rolagem, gesto, animação) usa o vizinho mais próximo, bem mais
    /// barato; parado, a reamostragem bilinear com filtro (melhor qualidade).
    pub fn blit_scaled_auto(&mut self, src: &Canvas, dst: Rect, rad: f32, alpha: f32, moving: bool) {
        if moving {
            self.blit_scaled_nearest(src, dst, rad, alpha);
        } else {
            self.blit_scaled(src, dst, rad, alpha);
        }
    }

    /// Copia `src` esticando para `dst` (vizinho mais próximo; rápido, sem cantos arredondados): para vídeo.
    pub fn blit_stretch(&mut self, src: &Canvas, dst: Rect) {
        let Some((x0, y0, x1, y1)) = self.bounds(dst.x, dst.y, dst.x + dst.w, dst.y + dst.h) else { return };
        if src.w == 0 || src.h == 0 || dst.w < 1.0 || dst.h < 1.0 {
            return;
        }
        let (sx, sy) = (src.w as f32 / dst.w, src.h as f32 / dst.h);
        let xmap: Vec<usize> = (x0..x1).map(|x| (((x as f32 + 0.5 - dst.x) * sx) as usize).min(src.w - 1)).collect();
        let identity = (sx - 1.0).abs() < 1e-4 && (sy - 1.0).abs() < 1e-4;
        for y in y0..y1 {
            let syy = (((y as f32 + 0.5 - dst.y) * sy) as usize).min(src.h - 1);
            let drow = y as usize * self.w + x0 as usize;
            let srow = syy * src.w;
            if identity {
                let off = (x0 as f32 - dst.x).round().max(0.0) as usize;
                let n = (x1 - x0) as usize;
                if off + n <= src.w {
                    self.px[drow..drow + n].copy_from_slice(&src.px[srow + off..srow + off + n]);
                    continue;
                }
            }
            for (i, &xm) in xmap.iter().enumerate() {
                self.px[drow + i] = src.px[srow + xm];
            }
        }
    }

    pub fn copy_from(&mut self, src: &Canvas) {
        if src.w != self.w || src.h != self.h { return; }
        if self.is_full_clip() { self.px.copy_from_slice(&src.px); return; }
        let Some((x0, y0, x1, y1)) = self.clip_ix() else { return };
        for y in y0..y1 { let o = y * self.w; self.px[o + x0..o + x1].copy_from_slice(&src.px[o + x0..o + x1]); }
    }
    /// C22.9: copia as linhas de `src` deslocadas de `dy` (linha `y` do destino = linha `y + dy` da origem), dentro do
    /// clip; linhas sem origem ficam como estão.
    pub fn copy_rows_from(&mut self, src: &Canvas, dy: i32) {
        if src.w != self.w { return; }
        let Some((x0, y0, x1, y1)) = self.clip_ix() else { return };
        for y in y0..y1 {
            let ty = y as i32 + dy;
            if ty < 0 || ty >= src.h as i32 { continue; }
            let (d, s) = (y * self.w, ty as usize * src.w);
            self.px[d + x0..d + x1].copy_from_slice(&src.px[s + x0..s + x1]);
        }
    }
}

/// Imagem com alpha (RGB pré-multiplicado). Gerada desenhando duas vezes (fundo preto e branco),
/// o que permite reaproveitar qualquer código de desenho existente como "sprite" em cache.
pub struct Sprite {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

impl Sprite {
    pub fn capture<F: FnMut(&mut Canvas)>(w: usize, h: usize, mut draw: F) -> Sprite {
        let mut b = Canvas::new(w, h);
        b.fill(BLACK);
        draw(&mut b);
        let mut wh = Canvas::new(w, h);
        wh.fill(WHITE);
        draw(&mut wh);
        let px = b
            .px
            .iter()
            .zip(wh.px.iter())
            .map(|(&bp, &wp)| {
                let d = |s: u32| ((wp >> s) & 255) as i32 - ((bp >> s) & 255) as i32;
                let diff = (d(16) + d(8) + d(0)) / 3;
                let a = (255 - diff).clamp(0, 255) as u32;
                if a == 0 {
                    0
                } else {
                    (a << 24) | (bp & 0x00FF_FFFF)
                }
            })
            .collect();
        Sprite { w, h, px }
    }
}

impl Canvas {
    /// Desenha um sprite centrado em (cx, cy) com escala, opacidade e escurecimento (`dim` 0..1).
    pub fn blit_sprite(&mut self, s: &Sprite, cx: f32, cy: f32, scale: f32, alpha: f32, dim: f32) {
        if alpha <= 0.0 || scale <= 0.0 {
            return;
        }
        let (sw, sh) = (s.w as f32 * scale, s.h as f32 * scale);
        let (dx, dy) = (cx - sw * 0.5, cy - sh * 0.5);
        let Some((x0, y0, x1, y1)) = self.bounds(dx, dy, dx + sw, dy + sh) else { return };
        let exact = (scale - 1.0).abs() < 0.001;
        let (ox, oy) = (dx.round() as i32, dy.round() as i32);
        let k = alpha * dim;
        // caminho rápido (inteiro): posição inteira, sem escala, opacidade total
        if exact && alpha >= 0.999 && dim >= 0.999 {
            let (xa, xb) = (x0.max(ox), x1.min(ox + s.w as i32));
            if xa >= xb { return; }
            for y in y0.max(oy)..y1.min(oy + s.h as i32) {
                let sy = (y - oy) as usize;
                let srow = &s.px[sy * s.w + (xa - ox) as usize..sy * s.w + (xb - ox) as usize];
                let drow = &mut self.px[y as usize * self.w + xa as usize..y as usize * self.w + xb as usize];
                over_row(drow, srow);
            }
            return;
        }
        for y in y0..y1 {
            let row = y as usize * self.w;
            for x in x0..x1 {
                let (a, pr, pg, pb);
                if exact {
                    let (sx, sy) = (x - ox, y - oy);
                    if sx < 0 || sy < 0 || sx >= s.w as i32 || sy >= s.h as i32 {
                        continue;
                    }
                    let p = s.px[sy as usize * s.w + sx as usize];
                    a = (p >> 24) as f32;
                    pr = ((p >> 16) & 255) as f32;
                    pg = ((p >> 8) & 255) as f32;
                    pb = (p & 255) as f32;
                } else {
                    // animação de escala: vizinho mais próximo (barato; o olho não vê em movimento)
                    let u = (((x as f32 + 0.5 - dx) / scale) as i32).clamp(0, s.w as i32 - 1) as usize;
                    let v = (((y as f32 + 0.5 - dy) / scale) as i32).clamp(0, s.h as i32 - 1) as usize;
                    let p = s.px[v * s.w + u];
                    a = (p >> 24) as f32;
                    pr = ((p >> 16) & 255) as f32;
                    pg = ((p >> 8) & 255) as f32;
                    pb = (p & 255) as f32;
                }
                if a < 1.0 {
                    continue;
                }
                let d = &mut self.px[row + x as usize];
                let inv = 1.0 - a / 255.0 * alpha;
                let o = |sh: u32, pc: f32| -> u32 {
                    let dc = ((*d >> sh) & 255) as f32;
                    ((pc * k + dc * inv).round().clamp(0.0, 255.0)) as u32
                };
                *d = 0xFF00_0000 | (o(16, pr) << 16) | (o(8, pg) << 8) | o(0, pb);
            }
        }
    }
}

#[cfg(test)]
mod blit_tests {
    use super::*;

    #[test]
    fn blit_scaled_aceita_fonte_de_1_pixel() {
        let mut src = Canvas::new(1, 1);
        src.px[0] = 0xFF30_60C0;
        let mut dst = Canvas::new(20, 20);
        dst.blit_scaled(&src, Rect::new(2.0, 2.0, 16.0, 16.0), 4.0, 1.0);
        assert_eq!(dst.px[10 * 20 + 10] & 0xFFFFFF, 0x3060C0, "cor da fonte no meio");
        let mut wide = Canvas::new(1, 5);
        wide.blit_scaled(&src, Rect::new(0.0, 0.0, 1.0, 5.0), 0.0, 1.0);
        // em movimento escolhe o vizinho mais próximo; parado, o bilinear
        let mut grad = Canvas::new(8, 8);
        for (i, p) in grad.px.iter_mut().enumerate() {
            *p = 0xFF00_0000 | ((i as u32 * 4) << 16) | ((i as u32 * 3) << 8) | i as u32;
        }
        let (mut fast, mut fast_ref, mut slow, mut slow_ref) = (Canvas::new(30, 30), Canvas::new(30, 30), Canvas::new(30, 30), Canvas::new(30, 30));
        let r = Rect::new(1.0, 1.0, 28.0, 28.0);
        fast.blit_scaled_auto(&grad, r, 3.0, 1.0, true);
        fast_ref.blit_scaled_nearest(&grad, r, 3.0, 1.0);
        slow.blit_scaled_auto(&grad, r, 3.0, 1.0, false);
        slow_ref.blit_scaled(&grad, r, 3.0, 1.0);
        assert_eq!(fast.px, fast_ref.px, "movendo: vizinho mais próximo");
        assert_eq!(slow.px, slow_ref.px, "parado: bilinear");
        assert_ne!(fast.px, slow.px, "os dois caminhos de fato diferem");
        // fonte vazia não faz nada nem entra em panic
        let empty = Canvas::new(0, 0);
        dst.blit_scaled(&empty, Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, 1.0);
    }
}

#[inline(always)]
fn dk(p: u32, k: u32) -> u32 {
    let rb = (((p & 0x00FF_00FF) * k) >> 8) & 0x00FF_00FF;
    let g = (((p & 0x0000_FF00) * k) >> 8) & 0x0000_FF00;
    0xFF00_0000 | rb | g
}

/// Escurece `px` (0xAARRGGBB) por `k` (0..=256) no lugar.
pub fn darken_in_place(px: &mut [u32], k: u32) {
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use core::arch::x86_64::*;
        let (m, kk, al) = (_mm_set1_epi32(0x00FF_00FF), _mm_set1_epi16(k as i16), _mm_set1_epi32(0xFF00_0000u32 as i32));
        while i + 4 <= px.len() {
            let ptr = px.as_mut_ptr().add(i) as *mut __m128i;
            let x = _mm_loadu_si128(ptr);
            let rb = _mm_and_si128(_mm_srli_epi16(_mm_mullo_epi16(_mm_and_si128(x, m), kk), 8), m);
            let g = _mm_and_si128(_mm_srli_epi16(_mm_mullo_epi16(_mm_and_si128(_mm_srli_epi16(x, 8), m), kk), 8), m);
            _mm_storeu_si128(ptr, _mm_or_si128(_mm_or_si128(rb, _mm_slli_epi16(g, 8)), al));
            i += 4;
        }
    }
    for p in &mut px[i..] { *p = dk(*p, k); }
}

/// `dst = escurece(src, k)` (mesmos tamanhos).
pub fn darken_copy(dst: &mut [u32], src: &[u32], k: u32) {
    let n = dst.len().min(src.len());
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use core::arch::x86_64::*;
        let (m, kk, al) = (_mm_set1_epi32(0x00FF_00FF), _mm_set1_epi16(k as i16), _mm_set1_epi32(0xFF00_0000u32 as i32));
        while i + 4 <= n {
            let x = _mm_loadu_si128(src.as_ptr().add(i) as *const __m128i);
            let rb = _mm_and_si128(_mm_srli_epi16(_mm_mullo_epi16(_mm_and_si128(x, m), kk), 8), m);
            let g = _mm_and_si128(_mm_srli_epi16(_mm_mullo_epi16(_mm_and_si128(_mm_srli_epi16(x, 8), m), kk), 8), m);
            _mm_storeu_si128(dst.as_mut_ptr().add(i) as *mut __m128i, _mm_or_si128(_mm_or_si128(rb, _mm_slli_epi16(g, 8)), al));
            i += 4;
        }
    }
    for j in i..n { dst[j] = dk(src[j], k); }
}

#[cfg(test)]
mod darken_tests {
    use super::*;
    #[test]
    fn simd_matches_scalar_for_all_levels_and_odd_lengths() {
        let src: Vec<u32> = (0..37u32).map(|i| 0xFF00_0000 | i.wrapping_mul(0x0123_4567) & 0x00FF_FFFF).collect();
        for k in [0u32, 1, 77, 128, 200, 255, 256] {
            let mut a = src.clone();
            darken_in_place(&mut a, k);
            let mut b = vec![0u32; src.len()];
            darken_copy(&mut b, &src, k);
            let want: Vec<u32> = src.iter().map(|&p| dk(p, k)).collect();
            assert_eq!(a, want, "in_place k={k}");
            assert_eq!(b, want, "copy k={k}");
        }
    }
}

#[cfg(test)]
mod fast_path_tests {
    use super::*;

    /// Referencia ingenua (um SDF por pixel, `blend` escalar): o que `shadow` fazia antes das vias rapidas.
    fn ref_shadow(cv: &mut Canvas, r: Rect, rad: f32, blur: f32, dy: f32, c: Color) {
        let s = Rect::new(r.x, r.y + dy, r.w, r.h);
        let m = blur.max(1.01) + 1.0;
        let Some((x0, y0, x1, y1)) = cv.bounds(s.x - m, s.y - m, s.x + s.w + m, s.y + s.h + m) else { return };
        let rc = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
        let (ix0, ix1) = ((r.x + rc).ceil() as i32, (r.x + r.w - rc).floor() as i32);
        let (iy0, iy1) = ((r.y + rc).ceil() as i32, (r.y + r.h - rc).floor() as i32);
        let edge = blur.max(1.01);
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let inner = y >= iy0 && y < iy1 && ix1 > ix0;
            for x in x0..x1 {
                if inner && x >= ix0 && x < ix1 { continue; }
                let cov = coverage(sdf_rrect(x as f32 + 0.5, py, s, rad), edge);
                if cov > 0.003 { let p = &mut cv.px[y as usize * cv.w + x as usize]; *p = blend(*p, c, cov); }
            }
        }
    }
    fn ref_rrect(cv: &mut Canvas, r: Rect, rad: f32, paint: Paint, alpha: f32) {
        let Some((x0, y0, x1, y1)) = cv.bounds(r.x - 1.0, r.y - 1.0, r.x + r.w + 1.0, r.y + r.h + 1.0) else { return };
        let gh = r.h.max(1.0);
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let col = match paint { Paint::Solid(c) => c, Paint::VGrad(a, b) => grad_px(&grad_row(a, b, (py - r.y) / gh), x, y) };
                let cov = coverage(sdf_rrect(x as f32 + 0.5, py, r, rad), 0.5) * alpha;
                if cov > 0.003 { let p = &mut cv.px[y as usize * cv.w + x as usize]; *p = blend(*p, col, cov); }
            }
        }
    }
    struct Rng(u64);
    impl Rng {
        fn f(&mut self, lo: f32, hi: f32) -> f32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; lo + (self.0 >> 40) as f32 / (1u64 << 24) as f32 * (hi - lo) }
    }
    fn base(w: usize, h: usize) -> Canvas {
        let mut c = Canvas::new(w, h);
        for (i, p) in c.px.iter_mut().enumerate() { *p = 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) >> 8; }
        c
    }

    #[test]
    fn c3194_dark_vertical_gradient_has_no_bands_or_tinted_rows() {
        // a barra das janelas: #141418 -> #1c1c22 em 123 px (Surface Go, u = 1.5)
        let (w, h) = (64usize, 123usize);
        let (a, b) = (rgb(0x14, 0x14, 0x18), rgb(0x1c, 0x1c, 0x22));
        let mut cv = Canvas::new(w, h);
        cv.rrect(Rect::new(0.0, 0.0, w as f32, h as f32), 0.0, Paint::VGrad(a, b), 1.0);
        let row_avg = |cv: &Canvas, y: usize| -> [f32; 3] {
            let mut sum = [0.0f32; 3];
            for x in 0..w { let p = cv.px[y * w + x]; for (i, s) in [16u32, 8, 0].iter().enumerate() { sum[i] += ((p >> s) & 255) as f32; } }
            sum.map(|v| v / w as f32)
        };
        let ideal = |y: f32| grad_row(a, b, (y + 0.5) / h as f32);
        // linha a linha: no máximo ~1/3 de tom de erro (antes: degrau de 1 tom inteiro a cada ~12 linhas, com R/G e B
        // trocando em linhas diferentes, o que dava as listras cinza/azuladas)
        for y in 0..h {
            let (avg, id) = (row_avg(&cv, y), ideal(y as f32));
            for i in 0..3 { assert!((avg[i] - id[i + 1]).abs() <= 0.38, "linha {y} canal {i}: {} vs {}", avg[i], id[i + 1]); }
        }
        // em blocos de 4 linhas (o tamanho do padrão) a média é contínua e só clareia
        let mut prev = [0.0f32; 3];
        for y0 in (0..h - 3).step_by(4) {
            let mut avg = [0.0f32; 3];
            for y in y0..y0 + 4 { let r = row_avg(&cv, y); for i in 0..3 { avg[i] += r[i] / 4.0; } }
            let id = ideal(y0 as f32 + 1.5);
            for i in 0..3 {
                assert!((avg[i] - id[i + 1]).abs() < 0.12, "bloco {y0} canal {i}: {} vs {}", avg[i], id[i + 1]);
                assert!(avg[i] + 0.02 >= prev[i], "bloco {y0} volta a escurecer");
            }
            prev = avg;
        }
        // cor sólida continua idêntica (sem ruído)
        let mut cv = Canvas::new(8, 8);
        cv.rrect(Rect::new(0.0, 0.0, 8.0, 8.0), 0.0, Paint::Solid(a), 1.0);
        assert!(cv.px.iter().all(|&p| p == a));
    }

    #[test]
    fn blend_span_matches_scalar_for_every_alpha_and_odd_lengths() {
        let src = 0xFF3C_A0E1u32;
        let dst: Vec<u32> = (0..23u32).map(|i| 0xFF00_0000 | i.wrapping_mul(0x0123_4567) & 0x00FF_FFFF).collect();
        for a in 0..=300u32 {
            let mut v = dst.clone();
            blend_span(&mut v, src, a);
            let want: Vec<u32> = dst.iter().map(|&d| blend_a(d, src, a)).collect();
            assert_eq!(v, want, "a={a}");
        }
    }

    #[test]
    fn c276_linhas_de_gradiente_e_de_icone_iguais_ao_pixel_a_pixel() {
        let mut g = Rng(0x1234_5678_9ABC_DEF1);
        let mut px = |op: bool| { let v = (g.f(0.0, 65535.0) as u32) << 16 | g.f(0.0, 65535.0) as u32; if op { v | 0xFF00_0000 } else { v } };
        for n in 0..40usize {
            for _ in 0..60 {
                let dst: Vec<u32> = (0..n).map(|_| px(true)).collect();
                let pat = [px(false), px(false), px(false), px(false)];
                let a = [pat[0] >> 24, pat[1] >> 24, 255, 0];
                let mut v = dst.clone();
                blend_pat(&mut v, pat, a);
                let want: Vec<u32> = dst.iter().enumerate().map(|(k, &d)| blend_a(d, pat[k & 3], a[k & 3])).collect();
                assert_eq!(v, want);
                // ícone: pré-multiplicado (a cor nunca passa do alfa), com trechos transparentes e opacos
                let src: Vec<u32> = (0..n).map(|k| { let p = px(false); let a = match (k / 5) % 3 { 0 => 0, 1 => 255, _ => p >> 24 };
                    let c = |sh: u32| ((p >> sh) & 255) * a / 255; a << 24 | c(16) << 16 | c(8) << 8 | c(0) }).collect();
                let mut v = dst.clone();
                over_row(&mut v, &src);
                let want: Vec<u32> = dst.iter().zip(&src).map(|(&d, &p)| over_px(d, p)).collect();
                assert_eq!(v, want);
            }
        }
    }

    #[test]
    fn shadow_fast_paths_are_pixel_identical_to_the_per_pixel_reference() {
        let mut g = Rng(0x9E37_79B9_7F4A_7C15);
        for i in 0..400 {
            let (w, h) = (220usize, 170usize);
            let r = Rect::new(g.f(-30.0, 120.0), g.f(-30.0, 100.0), g.f(1.0, 200.0), g.f(1.0, 150.0));
            let (rad, blur, dy) = (g.f(0.0, 60.0), g.f(0.0, 40.0), g.f(-8.0, 12.0));
            let col = argb(g.f(1.0, 255.0) as u8, 5, 9, 20);
            let (mut a, mut b) = (base(w, h), base(w, h));
            if i % 3 == 0 { let clip = Rect::new(g.f(0.0, 60.0), g.f(0.0, 40.0), g.f(20.0, 160.0), g.f(20.0, 120.0)); a.set_clip(Some(clip)); b.set_clip(Some(clip)); }
            a.shadow(r, rad, blur, dy, col);
            ref_shadow(&mut b, r, rad, blur, dy, col);
            assert!(a.px == b.px, "shadow {i}: r={r:?} rad={rad} blur={blur} dy={dy}");
        }
    }

    #[test]
    fn c276_contorno_igual_ao_pixel_a_pixel() {
        let mut g = Rng(0xA5A5_1234_9876_0F0F);
        for i in 0..600 {
            let (w, h) = (220usize, 170usize);
            let r = Rect::new(g.f(-30.0, 150.0), g.f(-30.0, 120.0), g.f(0.5, 200.0), g.f(0.5, 150.0));
            let rad = if i % 4 == 0 { 1000.0 } else { g.f(0.0, 70.0) };
            let thick = if i % 3 == 0 { 1.0 } else { g.f(0.3, 9.0) };
            let col = argb(g.f(1.0, 255.0) as u8, 200, 30, 90);
            let (mut a, mut b) = (base(w, h), base(w, h));
            a.rrect_stroke(r, rad, thick, col);
            if let Some((x0, y0, x1, y1)) = b.bounds(r.x - 1.0, r.y - 1.0, r.x + r.w + 1.0, r.y + r.h + 1.0) {
                for y in y0..y1 { for x in x0..x1 {
                    // nas linhas retas o código só olha as faixas laterais (traço + 1,5): com o traço mais grosso que o
                    // raio elas não veem a quina de dentro (já era assim antes)
                    let rc = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
                    let (band, xf) = (thick + 1.5, x as f32);
                    if (y as f32 + 0.5 - r.cy()).abs() <= r.h * 0.5 - rc && xf >= (r.x + band).ceil() && xf < ((r.x + r.w) - band).floor() { continue; }
                    let d = (sdf_rrect(x as f32 + 0.5, y as f32 + 0.5, r, rad) + thick * 0.5).abs() - thick * 0.5;
                    let cov = coverage(d, 0.5);
                    if cov > 0.003 { let p = &mut b.px[y as usize * w + x as usize]; *p = blend(*p, col, cov); }
                } }
            }
            let dif = a.px.iter().zip(&b.px).filter(|(p, q)| p != q).count();
            assert!(dif == 0, "contorno {i}: {dif} pixels, r={r:?} rad={rad} traço={thick}");
        }
    }

    #[test]
    fn rrect_fast_paths_are_pixel_identical_to_the_per_pixel_reference() {
        let mut g = Rng(0xD1B5_4A32_D192_ED03);
        for i in 0..600 {
            let (w, h) = (220usize, 170usize);
            let r = Rect::new(g.f(-30.0, 150.0), g.f(-30.0, 120.0), g.f(0.5, 200.0), g.f(0.5, 150.0));
            let rad = if i % 4 == 0 { 1000.0 } else { g.f(0.0, 70.0) }; // 1000 = pilula
            let alpha = if i % 5 == 0 { 1.0 } else { g.f(0.0, 1.0) };
            let paint = if i % 2 == 0 { Paint::Solid(argb(g.f(1.0, 255.0) as u8, 200, 30, 90)) } else { Paint::VGrad(argb(255, 10, 20, 30), argb(g.f(0.0, 255.0) as u8, 250, 120, 40)) };
            let (mut a, mut b) = (base(w, h), base(w, h));
            a.rrect(r, rad, paint, alpha);
            ref_rrect(&mut b, r, rad, paint, alpha);
            assert!(a.px == b.px, "rrect {i}: r={r:?} rad={rad} alpha={alpha}");
        }
    }
}
