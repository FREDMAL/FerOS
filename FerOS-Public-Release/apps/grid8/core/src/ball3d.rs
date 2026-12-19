//! Bolas em 3D por software: esfera vista de cima, com a mesma pintura do shader do Godot (faixa das listradas,
//! disco com o número em pixel art dos dois lados), luz difusa, brilho especular e verniz, metal, brilho próprio
//! (neon) e o destaque vermelho da bola do adversário. Cada bola guarda a sua rotação: os números giram de verdade
//! conforme ela rola.
use crate::font;
use crate::gfx::*;
use crate::math::*;
use crate::skins::BallSkin;

/// Rotação (local → mundo). Mundo: x direita, y para baixo, z para o observador.
#[derive(Clone, Copy, Debug)]
pub struct Rot(pub [f32; 9]);

impl Rot {
    pub const ID: Rot = Rot([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    /// Número virado para cima, com giro aleatório (como o `quats[n]` inicial do Godot).
    pub fn initial(rng: &mut Rng) -> Rot {
        // colunas: x local → z (para cima), y local → x, z local → y
        let m0 = Rot([0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        let tilt = Rot::axis_angle([1.0, 0.0, 0.0], rng.range(-0.5, 0.5));
        let spin = Rot::axis_angle([0.0, 0.0, 1.0], rng.randf() * TAU);
        spin.mul(&tilt.mul(&m0))
    }
    pub fn axis_angle(k: [f32; 3], a: f32) -> Rot {
        let l = sqrt(k[0] * k[0] + k[1] * k[1] + k[2] * k[2]).max(1e-9);
        let (x, y, z) = (k[0] / l, k[1] / l, k[2] / l);
        let (s, c) = (sin(a), cos(a));
        let t = 1.0 - c;
        Rot([t * x * x + c, t * x * y - s * z, t * x * z + s * y,
             t * x * y + s * z, t * y * y + c, t * y * z - s * x,
             t * x * z - s * y, t * y * z + s * x, t * z * z + c])
    }
    pub fn mul(&self, o: &Rot) -> Rot {
        let (a, b) = (&self.0, &o.0);
        let mut r = [0.0; 9];
        for i in 0..3 { for j in 0..3 { r[i * 3 + j] = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j]; } }
        Rot(r)
    }
    /// Rola a bola de raio `r` pelo deslocamento `d` (sem escorregar).
    pub fn roll(&mut self, d: V2, r: f32) {
        let l = d.len();
        if l < 1e-5 || l > 200.0 { return; }
        let k = [-d.y / l, d.x / l, 0.0];
        *self = Rot::axis_angle(k, l / r).mul(self);
        self.fix();
    }
    pub fn spin(&mut self, axis: [f32; 3], a: f32) { *self = Rot::axis_angle(axis, a).mul(self); self.fix(); }
    /// Reortonormaliza (os erros de arredondamento somam depois de milhares de passos).
    fn fix(&mut self) {
        let m = &mut self.0;
        let n0 = sqrt(m[0] * m[0] + m[3] * m[3] + m[6] * m[6]);
        for i in [0, 3, 6] { m[i] /= n0; }
        let d = m[0] * m[1] + m[3] * m[4] + m[6] * m[7];
        for (i, j) in [(1, 0), (4, 3), (7, 6)] { m[i] -= d * m[j]; }
        let n1 = sqrt(m[1] * m[1] + m[4] * m[4] + m[7] * m[7]);
        for i in [1, 4, 7] { m[i] /= n1; }
        m[2] = m[3] * m[7] - m[6] * m[4];
        m[5] = m[6] * m[1] - m[0] * m[7];
        m[8] = m[0] * m[4] - m[3] * m[1];
    }
    /// Mundo → local (transposta).
    #[inline]
    fn to_local(&self, n: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [m[0] * n[0] + m[3] * n[1] + m[6] * n[2], m[1] * n[0] + m[4] * n[1] + m[7] * n[2], m[2] * n[0] + m[5] * n[1] + m[8] * n[2]]
    }
}

fn digit_on(d: u32, gx: f32, gy: f32) -> bool {
    if gx < 0.0 || gy < 0.0 || gx >= 5.0 || gy >= 7.0 { return false; }
    let c = char::from_digit(d, 10).unwrap_or('0');
    let rows = font::glyph(c).unwrap_or([0; 7]);
    rows[gy as usize] & (1 << (4 - gx as u32)) != 0
}

/// Cor da superfície no ponto de normal local `n` (o `fragment()` do `ball.gdshader`).
fn albedo(n: [f32; 3], num: u8, sk: &BallSkin) -> (u32, bool) {
    let stripe = num >= 9;
    let mut col = sk.base(num);
    if stripe && n[1].abs() > 0.52 { col = sk.white; }
    if num > 0 {
        let side = if n[0] >= 0.0 { 1.0 } else { -1.0 };
        let (qx, qy) = (-n[1] * side, n[2]);
        let rr = sqrt(qx * qx + qy * qy);
        let disc_r = 0.40;
        if rr < disc_r {
            let (mut disc, mut ink) = (sk.numbg, sk.num);
            if (luminance(disc) - luminance(sk.base(num))).abs() < 0.18 { disc = sk.cue; ink = sk.base(num); }
            let px = disc_r * 1.05 / 7.0;
            let w = if num >= 10 { 11.0 } else { 5.0 };
            // o mundo daqui (y para baixo) é o espelho do do Godot: o x do número vira para ler certo
            let (gx, gy) = (-qx / px + w * 0.5, qy / px + 3.5);
            let on = if num >= 10 { digit_on(num as u32 / 10, gx, gy) || digit_on(num as u32 % 10, gx - 6.0, gy) } else { digit_on(num as u32, gx, gy) };
            let mut c = if on { ink } else { disc };
            if rr > disc_r - 0.03 { c = scale(c, 0.86); }
            return (c, true);
        }
    }
    (col, false)
}

const L: [f32; 3] = [-0.47, -0.58, 0.66];

/// Desenha a bola `num` com centro e raio físicos. `hl` = destaque vermelho (0..1), `alpha` = opacidade,
/// `dark` = escurecimento (caindo na caçapa).
pub fn draw(cv: &mut Canvas, c: V2, r: f32, rot: &Rot, num: u8, sk: &BallSkin, hl: f32, alpha: f32, dark: f32) {
    if r < 0.5 || alpha <= 0.01 { return; }
    let ll = sqrt(L[0] * L[0] + L[1] * L[1] + L[2] * L[2]);
    let l = [L[0] / ll, L[1] / ll, L[2] / ll];
    let hv = [l[0], l[1], l[2] + 1.0];
    let hlen = sqrt(hv[0] * hv[0] + hv[1] * hv[1] + hv[2] * hv[2]);
    let h = [hv[0] / hlen, hv[1] / hlen, hv[2] / hlen];
    let shin = (8.0 / sk.rough.max(0.04)).min(160.0);
    let (x0, x1) = ((floor(c.x - r - 1.0) as i32).max(cv.clip.0), (ceil(c.x + r + 1.0) as i32).min(cv.clip.2));
    let (y0, y1) = ((floor(c.y - r - 1.0) as i32).max(cv.clip.1), (ceil(c.y + r + 1.0) as i32).min(cv.clip.3));
    let inv = 1.0 / r;
    for py in y0..y1 {
        for px in x0..x1 {
            let (dx, dy) = (px as f32 + 0.5 - c.x, py as f32 + 0.5 - c.y);
            let d2 = dx * dx + dy * dy;
            let d = sqrt(d2);
            let cov = (r + 0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 { continue; }
            let (nx, ny) = (dx * inv, dy * inv);
            let nz = sqrt((1.0 - nx * nx - ny * ny).max(0.0));
            let n = [nx, ny, nz];
            let loc = rot.to_local(n);
            let (alb, disc) = albedo(loc, num, sk);
            let mut ar = r8(alb) / 255.0;
            let mut ag = g8(alb) / 255.0;
            let mut ab = b8(alb) / 255.0;
            if hl > 0.0 {
                let k = hl * 0.85;
                ar = lerp(ar, 1.0, k); ag = lerp(ag, 0.18, k); ab = lerp(ab, 0.12, k);
            }
            let metal = if disc { 0.0 } else { sk.metal };
            let diff = (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]).max(0.0);
            let nh = (n[0] * h[0] + n[1] * h[1] + n[2] * h[2]).max(0.0);
            let spec = powf(nh, shin) * (0.35 + 0.4 * (1.0 - sk.rough)) + powf(nh, 260.0) * 0.9 * sk.coat;
            // luz de baixo (o feltro) e ambiente
            let bounce = (-ny).max(0.0) * 0.0 + (ny.max(0.0)) * 0.08;
            let amb = 0.40 + bounce;
            let env = 0.55 + 0.45 * (-0.6 * ny - 0.4 * nx);
            let kd = (amb + 0.78 * diff) * (1.0 - 0.6 * metal) + env * metal * 0.9;
            let rim = 0.80 + 0.20 * nz;
            let (sr, sg, sb) = if metal > 0.0 { (lerp(1.0, ar, metal), lerp(1.0, ag, metal), lerp(1.0, ab, metal)) } else { (1.0, 1.0, 1.0) };
            let emit = sk.emit + hl * 0.25;
            let mut fr = (ar * kd * rim + spec * sr + ar * emit) * (1.0 - dark);
            let mut fg = (ag * kd * rim + spec * sg + ag * emit) * (1.0 - dark);
            let mut fb = (ab * kd * rim + spec * sb + ab * emit) * (1.0 - dark);
            // contorno: a borda escurece um pouco (definição na mesa)
            if d > r - 1.2 { let k = 0.72; fr *= k; fg *= k; fb *= k; }
            fr = fr.min(1.0); fg = fg.min(1.0); fb = fb.min(1.0);
            let col = pack(fr * 255.0, fg * 255.0, fb * 255.0);
            let i = py as usize * cv.w + px as usize;
            cv.px[i] = blend(cv.px[i], col, cov * alpha);
        }
    }
}

/// Sombra suave da bola na mesa (a luz vem de cima à esquerda: a sombra cai para baixo à direita).
pub fn shadow(cv: &mut Canvas, c: V2, r: f32, alpha: f32) {
    let sc = v2(c.x + r * 0.30, c.y + r * 0.42);
    let rs = r * 1.08;
    let soft = r * 0.45;
    let ro = rs + soft;
    for py in (floor(sc.y - ro) as i32).max(cv.clip.1)..(ceil(sc.y + ro) as i32).min(cv.clip.3) {
        for px in (floor(sc.x - ro) as i32).max(cv.clip.0)..(ceil(sc.x + ro) as i32).min(cv.clip.2) {
            let (dx, dy) = (px as f32 + 0.5 - sc.x, (py as f32 + 0.5 - sc.y) * 1.1);
            let d = sqrt(dx * dx + dy * dy);
            let k = ((ro - d) / (soft * 2.0)).clamp(0.0, 1.0);
            if k > 0.0 { cv.plot(px, py, 0x000000, alpha * 0.48 * k * k * (3.0 - 2.0 * k)); }
        }
    }
}
