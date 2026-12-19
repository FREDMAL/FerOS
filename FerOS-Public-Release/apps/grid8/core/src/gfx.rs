//! Desenho por software numa superfície XRGB8888. As telas do GRID8 são pensadas em 960 × 540 "pixels lógicos"
//! (como no Godot, modo `canvas_items` + `expand`): aqui o lógico vira físico por uma escala e um deslocamento, então
//! o jogo fica nítido em qualquer tela (1800 × 1200 do Surface Go, 1280 × 800 do QEMU, janela).
use crate::math::*;

pub const LAYOUT_W: f32 = 960.0;
pub const LAYOUT_H: f32 = 540.0;

/// Escala e deslocamento de uma superfície `w` × `h`: o layout de 960 × 540 fica centrado e a área visível cresce no
/// lado que sobrar (`view` em coordenadas lógicas, com `vx`/`vy` negativos quando a tela é mais larga ou mais alta).
#[derive(Clone, Copy, Debug)]
pub struct Layout { pub w: usize, pub h: usize, pub s: f32, pub ox: f32, pub oy: f32, pub vx: f32, pub vy: f32, pub vw: f32, pub vh: f32 }

impl Layout {
    pub fn new(w: usize, h: usize) -> Layout {
        let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
        let s = (wf / LAYOUT_W).min(hf / LAYOUT_H);
        let (vw, vh) = (wf / s, hf / s);
        let (lx, ly) = (floor((vw - LAYOUT_W) * 0.5), floor((vh - LAYOUT_H) * 0.5));
        Layout { w, h, s, ox: lx * s, oy: ly * s, vx: -lx, vy: -ly, vw, vh }
    }
    /// Retângulo visível inteiro, em coordenadas lógicas.
    pub fn view(&self) -> Rect { rect(self.vx, self.vy, self.vw, self.vh) }
    /// Ponto físico → lógico.
    pub fn to_logical(&self, x: f32, y: f32) -> V2 { v2((x - self.ox) / self.s, (y - self.oy) / self.s) }
}

#[inline]
pub fn blend(dst: u32, src: u32, a: f32) -> u32 {
    if a >= 0.999 { return src & 0x00FF_FFFF; }
    if a <= 0.001 { return dst; }
    let ai = (a * 256.0) as u32;
    let bi = 256 - ai;
    let rb = ((src & 0xFF00FF) * ai + (dst & 0xFF00FF) * bi) >> 8 & 0xFF00FF;
    let g = ((src & 0x00FF00) * ai + (dst & 0x00FF00) * bi) >> 8 & 0x00FF00;
    rb | g
}

#[inline] pub fn r8(c: u32) -> f32 { ((c >> 16) & 0xFF) as f32 }
#[inline] pub fn g8(c: u32) -> f32 { ((c >> 8) & 0xFF) as f32 }
#[inline] pub fn b8(c: u32) -> f32 { (c & 0xFF) as f32 }
#[inline] pub fn pack(r: f32, g: f32, b: f32) -> u32 { ((r.clamp(0.0, 255.0) as u32) << 16) | ((g.clamp(0.0, 255.0) as u32) << 8) | (b.clamp(0.0, 255.0) as u32) }
pub fn mix(a: u32, b: u32, t: f32) -> u32 { pack(lerp(r8(a), r8(b), t), lerp(g8(a), g8(b), t), lerp(b8(a), b8(b), t)) }
pub fn scale(c: u32, k: f32) -> u32 { pack(r8(c) * k, g8(c) * k, b8(c) * k) }
pub fn lighten(c: u32, k: f32) -> u32 { mix(c, 0xFFFFFF, k) }
pub fn darken(c: u32, k: f32) -> u32 { scale(c, 1.0 - k) }
pub fn luminance(c: u32) -> f32 { (0.2126 * r8(c) + 0.7152 * g8(c) + 0.0722 * b8(c)) / 255.0 }
pub fn hsv(h: f32, s: f32, v: f32) -> u32 {
    let h6 = fract(h) * 6.0;
    let f = |n: f32| { let k = fposmod(n + h6, 6.0); v - v * s * (k.min(4.0 - k).clamp(0.0, 1.0)) };
    pack(f(5.0) * 255.0, f(3.0) * 255.0, f(1.0) * 255.0)
}

pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
    pub clip: (i32, i32, i32, i32),
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], lay: &Layout) -> Canvas<'a> {
        Canvas { px, w: lay.w, h: lay.h, s: lay.s, ox: lay.ox, oy: lay.oy, clip: (0, 0, lay.w as i32, lay.h as i32) }
    }
    /// Canvas com escala e origem próprias (miniaturas, texturas pré-desenhadas).
    pub fn with(px: &'a mut [u32], w: usize, h: usize, s: f32, ox: f32, oy: f32) -> Canvas<'a> {
        Canvas { px, w, h, s, ox, oy, clip: (0, 0, w as i32, h as i32) }
    }
    #[inline] pub fn tx(&self, x: f32) -> f32 { self.ox + x * self.s }
    #[inline] pub fn ty(&self, y: f32) -> f32 { self.oy + y * self.s }
    pub fn to_p(&self, p: V2) -> V2 { v2(self.tx(p.x), self.ty(p.y)) }
    pub fn set_clip_logical(&mut self, r: Rect) {
        self.clip = ((round(self.tx(r.x)) as i32).max(0), (round(self.ty(r.y)) as i32).max(0), (round(self.tx(r.end_x())) as i32).min(self.w as i32), (round(self.ty(r.end_y())) as i32).min(self.h as i32));
    }
    pub fn reset_clip(&mut self) { self.clip = (0, 0, self.w as i32, self.h as i32); }

    // ───────── físico ─────────
    pub fn fill_p(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u32, a: f32) {
        let (x0, y0, x1, y1) = (x0.max(self.clip.0), y0.max(self.clip.1), x1.min(self.clip.2), y1.min(self.clip.3));
        if x0 >= x1 || y0 >= y1 || a <= 0.001 { return; }
        let w = self.w;
        for y in y0 as usize..y1 as usize {
            let row = &mut self.px[y * w + x0 as usize..y * w + x1 as usize];
            if a >= 0.999 { row.fill(c & 0xFFFFFF); } else { for p in row.iter_mut() { *p = blend(*p, c, a); } }
        }
    }
    #[inline]
    pub fn plot(&mut self, x: i32, y: i32, c: u32, a: f32) {
        if x < self.clip.0 || y < self.clip.1 || x >= self.clip.2 || y >= self.clip.3 { return; }
        let i = y as usize * self.w + x as usize;
        self.px[i] = blend(self.px[i], c, a);
    }
    /// Faixa horizontal com as pontas antisserrilhadas (x em pixels físicos, fracionários).
    pub fn span_p(&mut self, y: i32, xl: f32, xr: f32, c: u32, a: f32) {
        if y < self.clip.1 || y >= self.clip.3 || xr <= xl { return; }
        let (il, ir) = (floor(xl) as i32, floor(xr) as i32);
        if il == ir { self.plot(il, y, c, a * (xr - xl)); return; }
        self.plot(il, y, c, a * (1.0 - (xl - il as f32)));
        if ir - il > 1 { self.fill_p(il + 1, y, ir, y + 1, c, a); }
        self.plot(ir, y, c, a * (xr - ir as f32));
    }
    /// Círculo cheio antisserrilhado (físico).
    pub fn circle_p(&mut self, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
        if r <= 0.0 { return; }
        let (y0, y1) = (floor(cy - r) as i32, ceil(cy + r) as i32);
        for y in y0..y1 {
            let yc = y as f32 + 0.5 - cy;
            // cobertura vertical aproximada nas linhas de cima e de baixo
            let ya = yc.abs();
            if ya >= r + 0.5 { continue; }
            let k = if ya > r - 0.5 { r + 0.5 - ya } else { 1.0 };
            let w = sqrt((r * r - (ya.min(r)) * (ya.min(r))).max(0.0));
            self.span_p(y, cx - w, cx + w, c, a * k);
        }
    }
    /// Retângulo arredondado antisserrilhado (físico, fracionário).
    pub fn rrect_p(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, rad: f32, c: u32, a: f32) {
        let rad = rad.min((x1 - x0) * 0.5).min((y1 - y0) * 0.5).max(0.0);
        let (iy0, iy1) = (round(y0) as i32, round(y1) as i32);
        for y in iy0..iy1 {
            let yc = y as f32 + 0.5;
            let d = if yc < y0 + rad { y0 + rad - yc } else if yc > y1 - rad { yc - (y1 - rad) } else { 0.0 };
            let inset = if d > 0.0 { rad - sqrt((rad * rad - d * d).max(0.0)) } else { 0.0 };
            self.span_p(y, x0 + inset, x1 - inset, c, a);
        }
    }

    // ───────── lógico ─────────
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32, a: f32) {
        let (mut x0, mut x1) = (round(self.tx(x)) as i32, round(self.tx(x + w)) as i32);
        let (mut y0, mut y1) = (round(self.ty(y)) as i32, round(self.ty(y + h)) as i32);
        if x1 == x0 && w > 0.0 { x1 = x0 + 1; }
        if y1 == y0 && h > 0.0 { y1 = y0 + 1; }
        if x1 < x0 { core::mem::swap(&mut x0, &mut x1); }
        if y1 < y0 { core::mem::swap(&mut y0, &mut y1); }
        self.fill_p(x0, y0, x1, y1, c, a);
    }
    pub fn rect_r(&mut self, r: Rect, c: u32, a: f32) { self.rect(r.x, r.y, r.w, r.h, c, a); }
    pub fn rrect(&mut self, r: Rect, rad: f32, c: u32, a: f32) {
        if r.w <= 0.0 || r.h <= 0.0 { return; }
        let (x0, x1, y0, y1) = (round(self.tx(r.x)), round(self.tx(r.end_x())), round(self.ty(r.y)), round(self.ty(r.end_y())));
        self.rrect_p(x0, y0, x1, y1, rad * self.s, c, a);
    }
    pub fn panel(&mut self, r: Rect, border: u32, fill: u32, rad: f32) {
        self.rrect(r, rad, border, 1.0);
        self.rrect(r.grow(-2.0), (rad - 2.0).max(0.0), fill, 1.0);
    }
    pub fn circle(&mut self, c: V2, r: f32, col: u32, a: f32) { let p = self.to_p(c); self.circle_p(p.x, p.y, r * self.s, col, a); }
    /// Anel (opcionalmente tracejado em `dashes` partes) de espessura `thick` (lógica).
    pub fn ring(&mut self, c: V2, r: f32, col: u32, a: f32, dashes: u32, thick: f32) {
        let p = self.to_p(c);
        let (rp, th) = (r * self.s, (thick * self.s).max(1.0));
        let ro = rp + th * 0.5 + 1.0;
        for y in floor(p.y - ro) as i32..ceil(p.y + ro) as i32 {
            for x in floor(p.x - ro) as i32..ceil(p.x + ro) as i32 {
                let (dx, dy) = (x as f32 + 0.5 - p.x, y as f32 + 0.5 - p.y);
                let d = sqrt(dx * dx + dy * dy);
                let k = (th * 0.5 + 0.5 - (d - rp).abs()).clamp(0.0, 1.0);
                if k <= 0.0 { continue; }
                if dashes > 0 {
                    let ang = fposmod(atan2(dy, dx), TAU) / TAU;
                    if (floor(ang * dashes as f32 * 2.0) as i32) % 2 == 1 { continue; }
                }
                self.plot(x, y, col, a * k);
            }
        }
    }
    /// Segmento grosso antisserrilhado (pontas redondas).
    pub fn line(&mut self, a: V2, b: V2, width: f32, col: u32, alpha: f32) {
        let (pa, pb) = (self.to_p(a), self.to_p(b));
        self.line_p(pa, pb, width * self.s, col, alpha);
    }
    pub fn line_p(&mut self, pa: V2, pb: V2, wp: f32, col: u32, alpha: f32) {
        let hw = wp * 0.5;
        let (x0, x1) = (floor(pa.x.min(pb.x) - hw - 1.0) as i32, ceil(pa.x.max(pb.x) + hw + 1.0) as i32);
        let (y0, y1) = (floor(pa.y.min(pb.y) - hw - 1.0) as i32, ceil(pa.y.max(pb.y) + hw + 1.0) as i32);
        let ab = pb - pa;
        let l2 = ab.len2().max(1e-6);
        for y in y0.max(self.clip.1)..y1.min(self.clip.3) {
            for x in x0.max(self.clip.0)..x1.min(self.clip.2) {
                let p = v2(x as f32 + 0.5, y as f32 + 0.5);
                let t = ((p - pa).dot(ab) / l2).clamp(0.0, 1.0);
                let d = (pa + ab * t).dist(p);
                let k = (hw + 0.5 - d).clamp(0.0, 1.0);
                if k > 0.0 { self.plot(x, y, col, alpha * k); }
            }
        }
    }
    /// Polígono convexo (pontos lógicos), com antisserrilhado horizontal.
    pub fn poly(&mut self, pts: &[V2], col: u32, a: f32) {
        let mut buf = [V2::ZERO; 12];
        let n = pts.len().min(12);
        for i in 0..n { buf[i] = self.to_p(pts[i]); }
        self.poly_p(&buf[..n], col, a);
    }
    pub fn poly_p(&mut self, p: &[V2], col: u32, a: f32) {
        if p.len() < 3 { return; }
        let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
        for q in p { ymin = ymin.min(q.y); ymax = ymax.max(q.y); }
        for y in (floor(ymin) as i32).max(self.clip.1)..(ceil(ymax) as i32).min(self.clip.3) {
            let yc = y as f32 + 0.5;
            let (mut xl, mut xr) = (f32::MAX, f32::MIN);
            for i in 0..p.len() {
                let (u, v) = (p[i], p[(i + 1) % p.len()]);
                if (u.y <= yc && v.y > yc) || (v.y <= yc && u.y > yc) {
                    let x = u.x + (yc - u.y) / (v.y - u.y) * (v.x - u.x);
                    xl = xl.min(x); xr = xr.max(x);
                }
            }
            if xr > xl { self.span_p(y, xl, xr, col, a); }
        }
    }
    /// Brilho radial suave (o `_blob` do Godot: 18 círculos sobrepostos).
    pub fn blob(&mut self, c: V2, r: f32, col: u32, a: f32) {
        let p = self.to_p(c);
        let rp = r * self.s;
        let step = (a * 0.55).min(0.99);
        for y in (floor(p.y - rp) as i32).max(self.clip.1)..(ceil(p.y + rp) as i32).min(self.clip.3) {
            for x in (floor(p.x - rp) as i32).max(self.clip.0)..(ceil(p.x + rp) as i32).min(self.clip.2) {
                let (dx, dy) = (x as f32 + 0.5 - p.x, y as f32 + 0.5 - p.y);
                let d = sqrt(dx * dx + dy * dy) / rp;
                if d >= 1.0 { continue; }
                let n = ((1.0 - d) * 18.0).min(18.0);
                let al = 1.0 - powf(1.0 - step, n);
                self.plot(x, y, col, al);
            }
        }
    }
    /// Escurece a tela toda (fundo de pausa, transição).
    pub fn dim(&mut self, a: f32) { let (w, h) = (self.w as i32, self.h as i32); self.fill_p(0, 0, w, h, 0, a); }
}
