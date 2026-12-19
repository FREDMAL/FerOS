//! Vetores 2D, interpolações e o gerador de números aleatórios (o `randf`/`randfn` do Godot).
use core::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

pub const PI: f32 = core::f32::consts::PI;
pub const TAU: f32 = core::f32::consts::TAU;

#[inline] pub fn sqrt(x: f32) -> f32 { libm::sqrtf(x) }
#[inline] pub fn sin(x: f32) -> f32 { libm::sinf(x) }
#[inline] pub fn cos(x: f32) -> f32 { libm::cosf(x) }
#[inline] pub fn atan2(y: f32, x: f32) -> f32 { libm::atan2f(y, x) }
#[inline] pub fn exp(x: f32) -> f32 { libm::expf(x) }
#[inline] pub fn powf(x: f32, y: f32) -> f32 { libm::powf(x, y) }
#[inline] pub fn floor(x: f32) -> f32 { libm::floorf(x) }
#[inline] pub fn ceil(x: f32) -> f32 { libm::ceilf(x) }
#[inline] pub fn round(x: f32) -> f32 { libm::roundf(x) }
#[inline] pub fn fract(x: f32) -> f32 { x - floor(x) }
#[inline] pub fn asin(x: f32) -> f32 { libm::asinf(x.clamp(-1.0, 1.0)) }
#[inline] pub fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
#[inline] pub fn fmod(a: f32, b: f32) -> f32 { libm::fmodf(a, b) }
/// `fposmod` do Godot.
#[inline] pub fn fposmod(a: f32, b: f32) -> f32 { let r = fmod(a, b); if r < 0.0 { r + b } else { r } }
pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 { let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }
pub fn pingpong(x: f32, len: f32) -> f32 { let m = fposmod(x, len * 2.0); if m > len { len * 2.0 - m } else { m } }
pub fn deg(r: f32) -> f32 { r * 180.0 / PI }
pub fn rad(d: f32) -> f32 { d * PI / 180.0 }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V2 { pub x: f32, pub y: f32 }

pub const fn v2(x: f32, y: f32) -> V2 { V2 { x, y } }

impl V2 {
    pub const ZERO: V2 = v2(0.0, 0.0);
    pub const RIGHT: V2 = v2(1.0, 0.0);
    pub fn dot(self, o: V2) -> f32 { self.x * o.x + self.y * o.y }
    pub fn len2(self) -> f32 { self.dot(self) }
    pub fn len(self) -> f32 { sqrt(self.len2()) }
    pub fn norm(self) -> V2 { let l = self.len(); if l > 0.0 { self / l } else { V2::ZERO } }
    pub fn dist(self, o: V2) -> f32 { (self - o).len() }
    pub fn dist2(self, o: V2) -> f32 { (self - o).len2() }
    pub fn rot(self, a: f32) -> V2 { let (s, c) = (sin(a), cos(a)); v2(self.x * c - self.y * s, self.x * s + self.y * c) }
    pub fn angle(self) -> f32 { atan2(self.y, self.x) }
    pub fn lerp(self, o: V2, t: f32) -> V2 { self + (o - self) * t }
    pub fn perp(self) -> V2 { v2(-self.y, self.x) }
    pub fn move_toward(self, to: V2, d: f32) -> V2 { let v = to - self; let l = v.len(); if l <= d || l < 1e-6 { to } else { self + v / l * d } }
    pub fn round(self) -> V2 { v2(round(self.x), round(self.y)) }
    /// `slerp` de direções (vetores unitários), como o `Vector2.slerp` do Godot.
    pub fn slerp(self, to: V2, t: f32) -> V2 {
        let (a0, a1) = (self.angle(), to.angle());
        let mut d = fposmod(a1 - a0 + PI, TAU) - PI;
        if d < -PI { d += TAU; }
        v2(1.0, 0.0).rot(a0 + d * t) * lerp(self.len(), to.len(), t)
    }
}

impl Add for V2 { type Output = V2; fn add(self, o: V2) -> V2 { v2(self.x + o.x, self.y + o.y) } }
impl Sub for V2 { type Output = V2; fn sub(self, o: V2) -> V2 { v2(self.x - o.x, self.y - o.y) } }
impl Mul<f32> for V2 { type Output = V2; fn mul(self, k: f32) -> V2 { v2(self.x * k, self.y * k) } }
impl Div<f32> for V2 { type Output = V2; fn div(self, k: f32) -> V2 { v2(self.x / k, self.y / k) } }
impl Neg for V2 { type Output = V2; fn neg(self) -> V2 { v2(-self.x, -self.y) } }
impl AddAssign for V2 { fn add_assign(&mut self, o: V2) { self.x += o.x; self.y += o.y; } }
impl SubAssign for V2 { fn sub_assign(&mut self, o: V2) { self.x -= o.x; self.y -= o.y; } }
impl MulAssign<f32> for V2 { fn mul_assign(&mut self, k: f32) { self.x *= k; self.y *= k; } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
impl Rect {
    pub fn end_x(&self) -> f32 { self.x + self.w }
    pub fn end_y(&self) -> f32 { self.y + self.h }
    pub fn cx(&self) -> f32 { self.x + self.w * 0.5 }
    pub fn cy(&self) -> f32 { self.y + self.h * 0.5 }
    pub fn center(&self) -> V2 { v2(self.cx(), self.cy()) }
    pub fn grow(&self, g: f32) -> Rect { rect(self.x - g, self.y - g, self.w + g * 2.0, self.h + g * 2.0) }
    pub fn has(&self, p: V2) -> bool { p.x >= self.x && p.x < self.x + self.w && p.y >= self.y && p.y < self.y + self.h }
}

/// Xorshift (determinístico com semente: os testes repetem as partidas).
#[derive(Clone)]
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng { Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1) }
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }
    pub fn randf(&mut self) -> f32 { (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32 }
    pub fn range(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.randf() }
    pub fn randi(&mut self, n: u32) -> u32 { if n == 0 { 0 } else { self.next_u32() % n } }
    /// Normal (Box–Muller), como o `randfn` do Godot.
    pub fn randfn(&mut self, mean: f32, dev: f32) -> f32 {
        let u1 = self.randf().max(1e-7);
        let u2 = self.randf();
        mean + dev * sqrt(-2.0 * libm::logf(u1)) * cos(TAU * u2)
    }
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() { let j = self.randi(i as u32 + 1) as usize; v.swap(i, j); }
    }
}
