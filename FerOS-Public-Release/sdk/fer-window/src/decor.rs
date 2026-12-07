//! Desenho das decorações (moldura e abas nas quatro bordas) e um "canvas" com recorte: toda escrita passa por um
//! retângulo de recorte, então o compositor pode pintar só a parte visível e danificada de cada janela.
use crate::desktop::{Desktop, Edge, Window, BORDER, CLOSE_BOX};
use crate::font;
use crate::region::Rect;

pub const DESKTOP: u32 = 0x00336698;
pub const BORDER_ACTIVE: u32 = 0x00E0B000;
pub const BORDER_IDLE: u32 = 0x009A9A9A;
pub const TAB_ACTIVE: u32 = 0x00FFCB00;
pub const TAB_FRONT: u32 = 0x00D8D8D8;
pub const TAB_BACK: u32 = 0x00A8A8A8;
pub const TEXT: u32 = 0x00000000;
pub const CLOSE: u32 = 0x00F0F0F0;

/// C3.176: formato do destino. Na tela de verdade (App Server dono da tela) os pixels saem na ordem de cor do
/// framebuffer e com o brilho por software da GUI, como o resto da tela; na superfície de aplicativo, como estão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixFmt { pub red: u8, pub green: u8, pub blue: u8, pub bright: u32 }
impl PixFmt {
    pub const NATIVE: PixFmt = PixFmt { red: 16, green: 8, blue: 0, bright: 256 };
    pub fn identity(&self) -> bool { (self.red, self.green, self.blue) == (16, 8, 0) && self.bright >= 256 }
    /// `0x00RRGGBB` → pixel do destino (mesma regra do apresentador da GUI: escurece e reordena).
    #[inline]
    pub fn pixel(&self, p: u32) -> u32 {
        let b = self.bright.min(256);
        let p = if b >= 256 { p } else { (((p & 0x00FF_00FF) * b >> 8) & 0x00FF_00FF) | (((p & 0x0000_FF00) * b >> 8) & 0x0000_FF00) };
        if (self.red, self.green, self.blue) == (16, 8, 0) { p } else { (((p >> 16) & 255) << self.red) | (((p >> 8) & 255) << self.green) | ((p & 255) << self.blue) }
    }
}
impl Default for PixFmt { fn default() -> PixFmt { PixFmt::NATIVE } }

pub struct Canvas<'a> { pub px: &'a mut [u32], pub w: i32, pub h: i32, pub stride: usize, pub fmt: PixFmt }

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], w: i32, h: i32, stride: usize) -> Canvas<'a> { Canvas { px, w, h, stride, fmt: PixFmt::NATIVE } }
}

impl Canvas<'_> {
    pub fn bounds(&self) -> Rect { Rect::new(0, 0, self.w, self.h) }
    pub fn fill(&mut self, r: Rect, clip: Rect, c: u32) {
        let r = r.intersect(&clip).intersect(&self.bounds());
        if r.is_empty() { return; }
        let c = self.fmt.pixel(c);
        for y in r.y..r.bottom() {
            let row = y as usize * self.stride;
            self.px[row + r.x as usize..row + r.right() as usize].fill(c);
        }
    }
    pub fn frame(&mut self, r: Rect, clip: Rect, c: u32) {
        self.fill(Rect::new(r.x, r.y, r.w, 1), clip, c);
        self.fill(Rect::new(r.x, r.bottom() - 1, r.w, 1), clip, c);
        self.fill(Rect::new(r.x, r.y, 1, r.h), clip, c);
        self.fill(Rect::new(r.right() - 1, r.y, 1, r.h), clip, c);
    }
    pub fn glyph(&mut self, x: i32, y: i32, ch: u8, c: u32, scale: i32, clip: Rect) {
        for (ry, bits) in font::glyph(ch).iter().enumerate() {
            for rx in 0..5 { if bits & (1 << (4 - rx)) != 0 { self.fill(Rect::new(x + rx * scale, y + ry as i32 * scale, scale, scale), clip, c); } }
        }
    }
    pub fn text(&mut self, x: i32, y: i32, s: &str, c: u32, scale: i32, clip: Rect) {
        for (i, ch) in s.chars().enumerate() { self.glyph(x + i as i32 * font::ADVANCE * scale, y, font::fold(ch), c, scale, clip); }
    }
    /// Texto de cima para baixo (abas das bordas esquerda e direita).
    pub fn text_vertical(&mut self, x: i32, y: i32, s: &str, c: u32, clip: Rect) {
        for (i, ch) in s.chars().enumerate() { self.glyph(x, y + i as i32 * (font::HEIGHT + 2), font::fold(ch), c, 1, clip); }
    }
    /// Copia `src` (largura `sw`, passo `sstride`) com a origem em `(dx, dy)`, só dentro de `clip`.
    pub fn blit(&mut self, src: &[u32], sw: i32, sh: i32, sstride: usize, dx: i32, dy: i32, clip: Rect) {
        let r = Rect::new(dx, dy, sw, sh).intersect(&clip).intersect(&self.bounds());
        if r.is_empty() { return; }
        let id = self.fmt.identity();
        for y in r.y..r.bottom() {
            let s0 = (y - dy) as usize * sstride + (r.x - dx) as usize;
            let d0 = y as usize * self.stride + r.x as usize;
            let n = r.w as usize;
            if s0 + n > src.len() { continue; }
            if id { self.px[d0..d0 + n].copy_from_slice(&src[s0..s0 + n]); }
            else { for (d, s) in self.px[d0..d0 + n].iter_mut().zip(&src[s0..s0 + n]) { *d = self.fmt.pixel(*s); } }
        }
    }
    /// Copia sem conversão (a camada da GUI já está no formato da tela).
    pub fn blit_raw(&mut self, src: &[u32], sw: i32, sh: i32, sstride: usize, dx: i32, dy: i32, clip: Rect) {
        let f = self.fmt;
        self.fmt = PixFmt::NATIVE;
        self.blit(src, sw, sh, sstride, dx, dy, clip);
        self.fmt = f;
    }
}

/// Pinta a moldura e as abas do grupo da janela `w` dentro de `clip` (o conteúdo é do compositor).
pub fn draw_frame(cv: &mut Canvas, d: &Desktop, w: &Window, clip: Rect) {
    let focused = d.focus.is_some_and(|f| d.get(f).is_some_and(|fw| fw.stack == w.stack));
    let b = w.border_rect();
    let bc = if focused { BORDER_ACTIVE } else { BORDER_IDLE };
    for r in [Rect::new(b.x, b.y, b.w, BORDER), Rect::new(b.x, b.bottom() - BORDER, b.w, BORDER), Rect::new(b.x, b.y, BORDER, b.h), Rect::new(b.right() - BORDER, b.y, BORDER, b.h)] {
        cv.fill(r, clip, bc);
    }
    cv.frame(b, clip, 0x00505050);
    for (id, t) in d.tabs(w.stack) {
        let front = id == w.id;
        let color = if front && focused { TAB_ACTIVE } else if front { TAB_FRONT } else { TAB_BACK };
        cv.fill(t, clip, color);
        cv.frame(t, clip, 0x00505050);
        let title = d.get(id).map(|x| x.title.as_str()).unwrap_or("");
        let c = Window::close_rect(t, w.edge);
        if w.edge.vertical() {
            let max = ((t.h - CLOSE_BOX - 10) / (font::HEIGHT + 2)).max(0) as usize;
            let s: alloc::string::String = title.chars().take(max).collect();
            cv.text_vertical(t.x + (t.w - 5) / 2, t.y + 6, &s, TEXT, clip.intersect(&t));
        } else {
            cv.text(t.x + 8, t.y + (t.h - font::HEIGHT) / 2, title, TEXT, 1, clip.intersect(&Rect::new(t.x, t.y, t.w - CLOSE_BOX - 6, t.h)));
        }
        cv.fill(c, clip, CLOSE);
        cv.frame(c, clip, 0x00505050);
        // um "x" na caixa de fechar
        for i in 3..CLOSE_BOX - 3 { cv.fill(Rect::new(c.x + i, c.y + i, 1, 1), clip, TEXT); cv.fill(Rect::new(c.right() - 1 - i, c.y + i, 1, 1), clip, TEXT); }
    }
    let _ = Edge::Top;
}
