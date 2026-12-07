//! Retângulos e regiões (conjuntos de retângulos disjuntos), a base do recorte: cada janela só pinta a parte dela que
//! está visível e foi danificada (`BRegion`).
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect { Rect { x, y, w, h } }
    pub const fn right(&self) -> i32 { self.x + self.w }
    pub const fn bottom(&self) -> i32 { self.y + self.h }
    pub const fn is_empty(&self) -> bool { self.w <= 0 || self.h <= 0 }
    pub const fn area(&self) -> i64 { if self.is_empty() { 0 } else { self.w as i64 * self.h as i64 } }
    pub fn contains(&self, px: i32, py: i32) -> bool { px >= self.x && py >= self.y && px < self.right() && py < self.bottom() }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        if x1 <= x0 || y1 <= y0 { Rect::default() } else { Rect::new(x0, y0, x1 - x0, y1 - y0) }
    }
    pub fn bounds(&self, o: &Rect) -> Rect {
        if self.is_empty() { return *o; }
        if o.is_empty() { return *self; }
        let (x0, y0) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x0, y0, self.right().max(o.right()) - x0, self.bottom().max(o.bottom()) - y0)
    }
    pub const fn inset(&self, d: i32) -> Rect { Rect::new(self.x + d, self.y + d, self.w - 2 * d, self.h - 2 * d) }
    pub const fn offset(&self, dx: i32, dy: i32) -> Rect { Rect::new(self.x + dx, self.y + dy, self.w, self.h) }
}

/// `a − b`: até 4 retângulos disjuntos (faixa de cima, de baixo, esquerda e direita do meio).
pub fn subtract(a: Rect, b: Rect, out: &mut Vec<Rect>) {
    let i = a.intersect(&b);
    if i.is_empty() { if !a.is_empty() { out.push(a); } return; }
    let top = Rect::new(a.x, a.y, a.w, i.y - a.y);
    let bottom = Rect::new(a.x, i.bottom(), a.w, a.bottom() - i.bottom());
    let left = Rect::new(a.x, i.y, i.x - a.x, i.h);
    let right = Rect::new(i.right(), i.y, a.right() - i.right(), i.h);
    for r in [top, bottom, left, right] { if !r.is_empty() { out.push(r); } }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Region { rects: Vec<Rect> }

impl Region {
    pub fn new() -> Region { Region { rects: Vec::new() } }
    pub fn from_rect(r: Rect) -> Region { let mut g = Region::new(); g.add(r); g }
    pub fn rects(&self) -> &[Rect] { &self.rects }
    pub fn is_empty(&self) -> bool { self.rects.is_empty() }
    pub fn clear(&mut self) { self.rects.clear(); }
    pub fn area(&self) -> i64 { self.rects.iter().map(|r| r.area()).sum() }
    pub fn bounds(&self) -> Rect { self.rects.iter().fold(Rect::default(), |a, r| a.bounds(r)) }
    pub fn contains(&self, x: i32, y: i32) -> bool { self.rects.iter().any(|r| r.contains(x, y)) }
    /// Acrescenta só a parte de `r` que ainda não está na região (os retângulos continuam disjuntos).
    pub fn add(&mut self, r: Rect) {
        if r.is_empty() { return; }
        let mut pieces = alloc::vec![r];
        for e in &self.rects {
            let mut next = Vec::new();
            for p in pieces { subtract(p, *e, &mut next); }
            pieces = next;
            if pieces.is_empty() { return; }
        }
        self.rects.extend(pieces);
        if self.rects.len() > 64 { self.rects = alloc::vec![self.bounds()]; } // dano demais: um retangulo so
    }
    pub fn add_region(&mut self, o: &Region) { for r in &o.rects { self.add(*r); } }
    pub fn subtract(&mut self, r: Rect) {
        if r.is_empty() { return; }
        let mut out = Vec::with_capacity(self.rects.len());
        for e in &self.rects { subtract(*e, r, &mut out); }
        self.rects = out;
    }
    pub fn subtract_region(&mut self, o: &Region) { for r in &o.rects { self.subtract(*r); } }
    pub fn intersect_rect(&self, r: Rect) -> Region {
        Region { rects: self.rects.iter().map(|e| e.intersect(&r)).filter(|e| !e.is_empty()).collect() }
    }
    pub fn intersect_region(&self, o: &Region) -> Region {
        let mut g = Region::new();
        for r in &o.rects { for e in &self.rects { let i = e.intersect(r); if !i.is_empty() { g.rects.push(i); } } }
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disjoint(g: &Region) -> bool {
        let r = g.rects();
        (0..r.len()).all(|i| (i + 1..r.len()).all(|j| r[i].intersect(&r[j]).is_empty()))
    }

    #[test]
    fn add_subtract_keep_rects_disjoint_and_area_exact() {
        let mut g = Region::from_rect(Rect::new(0, 0, 100, 100));
        g.add(Rect::new(50, 50, 100, 100));
        assert!(disjoint(&g));
        assert_eq!(g.area(), 10_000 + 10_000 - 2_500);
        g.subtract(Rect::new(25, 25, 50, 50));
        assert!(disjoint(&g));
        assert_eq!(g.area(), 17_500 - 2_500);
        assert!(!g.contains(30, 30) && g.contains(10, 10) && g.contains(140, 140));
        let i = g.intersect_rect(Rect::new(0, 0, 60, 60));
        assert_eq!(i.area(), 3_600 - 35 * 35, "60x60 menos o buraco (25..75) que cai dentro (25..60)");
        let mut h = Region::from_rect(Rect::new(0, 0, 10, 10));
        h.subtract_region(&Region::from_rect(Rect::new(0, 0, 10, 10)));
        assert!(h.is_empty());
    }
}
