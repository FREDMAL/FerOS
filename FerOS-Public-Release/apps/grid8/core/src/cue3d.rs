//! Taco em 3D por software: cilindro afinando da coronha à ponta, com a pintura do `cue.gdshader` (madeira com
//! veios, anéis, losangos, pontas, arco-íris, couro do cabo, metais) e luz de estúdio. A sombra cai mais longe na
//! coronha (o taco sobe 6°, como no Godot).
use crate::gfx::*;
use crate::math::*;
use crate::skins::{CueSkin, Pattern};

fn hue(h: f32) -> (f32, f32, f32) {
    let f = |o: f32| ((fposmod(h * 6.0 + o, 6.0) - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    (f(0.0), f(4.0), f(2.0))
}

/// (cor, metal, brilho próprio) no ponto `t` (0 ponta → 1 coronha), `a` (volta do cilindro, 0..1).
fn material(t: f32, a: f32, sk: &CueSkin) -> (u32, f32, f32, f32) {
    let mut col;
    let mut metal = 0.0;
    let mut emit = 0.0;
    let mut gloss = 0.3;
    if t < 0.012 { col = sk.tip; gloss = 0.0; }
    else if t < 0.045 { col = sk.ferrule; gloss = 0.5; }
    else if t < 0.56 {
        let g = sin(a * TAU * 9.0 + t * 55.0 + sin(t * 140.0 + a * 20.0) * 0.8);
        col = mix(sk.shaft, sk.shaft_light, (0.5 + 0.5 * g) * 0.55 * sk.shaft_wood);
        if sk.carbon {
            let w = (fract(a * 24.0) < 0.5) == (fract(t * 160.0) < 0.5);
            col = scale(col, if w { 1.0 } else { 0.82 });
            gloss = 0.6;
        }
    } else if t < 0.575 || (t > 0.76 && t < 0.77) {
        col = sk.accent; metal = sk.accent_metal; emit = sk.accent_emit; gloss = 0.9;
    } else if t < 0.76 || (t > 0.9 && t < 0.985) {
        col = sk.butt; metal = sk.butt_metal; gloss = 0.6;
        let g2 = sin(a * TAU * 5.0 + t * 30.0 + sin(t * 90.0) * 1.2);
        col = scale(col, 0.93 + 0.07 * g2 * (1.0 - sk.butt_metal));
        if sk.carbon {
            let w = (fract(a * 24.0) < 0.5) == (fract(t * 160.0) < 0.5);
            col = scale(col, if w { 1.0 } else { 0.8 });
        }
        let mut acc = false;
        match sk.pattern {
            Pattern::Rings if t < 0.76 => { for k in 0..4 { let s0 = 0.6 + k as f32 * 0.042; if t > s0 && t < s0 + 0.012 { acc = true; } } }
            Pattern::Diamonds => {
                let ang = (fract(a * 4.0) - 0.5) * 2.0;
                for k in 0..4 { let c0 = if k < 3 { 0.61 + k as f32 * 0.065 } else { 0.94 }; if ang.abs() + ((t - c0) / 0.02).abs() < 1.0 { acc = true; } }
            }
            Pattern::Points if t < 0.76 => { let w3 = ((t - 0.615) / (0.76 - 0.615)).clamp(0.0, 1.0); if (fract(a * 4.0) - 0.5).abs() * 2.0 < w3 { acc = true; } }
            Pattern::Rainbow => { let (r, g, b) = hue(fract(t * 3.0 + a * 0.15)); col = pack((r * 0.85 + 0.1) * 255.0, (g * 0.85 + 0.1) * 255.0, (b * 0.85 + 0.1) * 255.0); emit = 0.15; }
            _ => {}
        }
        if acc { col = sk.accent; metal = sk.accent_metal; emit = sk.accent_emit; gloss = 0.9; }
    } else if t < 0.9 {
        col = sk.wrap; gloss = 0.05;
        if fract(t * 220.0 + a * 2.0) >= 0.5 { col = scale(col, 0.75); }
    } else { col = sk.cap; gloss = 0.7; }
    (col, metal, emit, gloss)
}

/// Sombra do taco: se afasta na coronha (o taco sobe para trás).
pub fn draw_shadow(cv: &mut Canvas, tip: V2, dir: V2, len: f32, r0: f32, r1: f32, alpha: f32) {
    let d = dir.norm();
    if d == V2::ZERO { return; }
    let back = -d;
    let nrm = v2(-back.y, back.x);
    let butt = tip + back * len;
    let off0 = v2(r1 * 0.6, r1 * 0.9);
    let off1 = off0 + v2(1.0, 1.4) * (len * 0.06).min(r1 * 4.0);
    let pts = [tip + off0 + nrm * (r0 + 1.0), butt + off1 + nrm * (r1 * 1.15), butt + off1 - nrm * (r1 * 1.15), tip + off0 - nrm * (r0 + 1.0)];
    cv.poly_p(&pts, 0, 0.24 * alpha);
}

/// Taco com a ponta em `tip` (físico), apontando para `dir`, comprimento `len` e raios `r0` (ponta) / `r1`
/// (coronha) físicos. `roll` gira o cilindro (vitrine), `from` corta o que vem antes (detalhe ampliado).
#[allow(clippy::too_many_arguments)]
pub fn draw(cv: &mut Canvas, tip: V2, dir: V2, len: f32, r0: f32, r1: f32, sk: &CueSkin, alpha: f32, shadow: bool, roll: f32, from: f32) {
    let d = dir.norm();
    if d == V2::ZERO || len < 2.0 { return; }
    let back = -d;
    let nrm = v2(-back.y, back.x);
    let butt = tip + back * len;
    if shadow { draw_shadow(cv, tip, dir, len, r0, r1, alpha); }
    let rmax = r0.max(r1) + 1.0;
    let (x0, x1) = ((floor(tip.x.min(butt.x) - rmax) as i32).max(cv.clip.0), (ceil(tip.x.max(butt.x) + rmax) as i32).min(cv.clip.2));
    let (y0, y1) = ((floor(tip.y.min(butt.y) - rmax) as i32).max(cv.clip.1), (ceil(tip.y.max(butt.y) + rmax) as i32).min(cv.clip.3));
    let l = { let (x, y, z) = (-0.5f32, -0.6f32, 0.62f32); let n = sqrt(x * x + y * y + z * z); (x / n, y / n, z / n) };
    for py in y0..y1 {
        // só o trecho da linha que o taco cruza (o retângulo inteiro de um taco inclinado é grande demais)
        let yc = py as f32 + 0.5;
        let (mut xl, mut xr) = (x0, x1);
        if (butt.y - tip.y).abs() > 0.5 {
            let ta = (yc - tip.y) / (butt.y - tip.y);
            let xa = tip.x + (butt.x - tip.x) * ta.clamp(0.0, 1.0);
            let spread = rmax / ((butt.y - tip.y).abs() / len).max(0.08) + 2.0;
            let (lo, hi) = if (butt.x - tip.x).abs() < 0.5 { (xa - rmax, xa + rmax) } else {
                let (ya0, ya1) = ((yc - rmax - tip.y) / (butt.y - tip.y), (yc + rmax - tip.y) / (butt.y - tip.y));
                let (xa0, xa1) = (tip.x + (butt.x - tip.x) * ya0.clamp(0.0, 1.0), tip.x + (butt.x - tip.x) * ya1.clamp(0.0, 1.0));
                (xa0.min(xa1) - rmax, xa0.max(xa1) + rmax)
            };
            let _ = spread;
            xl = xl.max(floor(lo) as i32);
            xr = xr.min(ceil(hi) as i32);
        }
        for px in xl..xr {
            let p = v2(px as f32 + 0.5, yc);
            let rel = p - tip;
            let along = rel.dot(back);
            let t = along / len;
            if t < from - 0.002 || t < -0.01 || t > 1.01 { continue; }
            let c = rel.dot(nrm);
            let r = lerp(r0, r1, t.clamp(0.0, 1.0));
            let cov_side = (r + 0.5 - c.abs()).clamp(0.0, 1.0);
            let cov_end = ((along + 0.5).min(len - along + 0.5)).clamp(0.0, 1.0);
            let cov = cov_side * cov_end;
            if cov <= 0.0 { continue; }
            let x = (c / r.max(0.3)).clamp(-1.0, 1.0);
            let z = sqrt((1.0 - x * x).max(0.0));
            // normal do cilindro: lado (perpendicular ao eixo) + para o observador
            let (nx, ny, nz) = (nrm.x * x, nrm.y * x, z);
            let a = roll + 0.25 + asin(x) / TAU;
            let (col, metal, emit, gloss) = material(t.clamp(0.0, 0.9999), a, sk);
            let diff = (nx * l.0 + ny * l.1 + nz * l.2).max(0.0);
            let (hx, hy, hz) = (l.0, l.1, l.2 + 1.0);
            let hl = sqrt(hx * hx + hy * hy + hz * hz);
            let nh = ((nx * hx + ny * hy + nz * hz) / hl).max(0.0);
            let spec = powf(nh, 40.0 + gloss * 120.0) * (0.15 + gloss * 0.7) + metal * powf(nh, 12.0) * 0.35;
            let k = (0.42 + 0.72 * diff) * (1.0 - metal * 0.4) + metal * (0.45 + 0.4 * z) + emit;
            let mut out = shade3(col, k, spec);
            if (r - c.abs()) < 0.9 { out = scale(out, 0.55); } // contorno
            let i = py as usize * cv.w + px as usize;
            cv.px[i] = blend(cv.px[i], out, cov * alpha);
        }
    }
}

fn shade3(c: u32, k: f32, add: f32) -> u32 { pack(r8(c) * k + add * 255.0, g8(c) * k + add * 255.0, b8(c) * k + add * 255.0) }
