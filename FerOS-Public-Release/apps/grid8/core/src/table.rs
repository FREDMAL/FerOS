//! A mesa vista de cima, desenhada pixel a pixel com luz de estúdio vinda do canto superior esquerdo (como a cena 3D
//! do Godot): moldura com perfil arredondado (laca, madeira com veios ou metal escovado), tabelas com nariz
//! chanfrado e boca recortada nas caçapas, feltro com fibras e sombra das tabelas, copo escuro das caçapas com aro
//! de metal só do lado da moldura, marcadores e a faixa de neon. Pré-desenhada uma vez por skin e tamanho de tela.
use crate::gfx::*;
use crate::math::*;
use crate::physics::{GAP, H, MID_GAP, POCKETS, W};
use crate::skins::{RailMat, TableSkin};

pub const RAIL: f32 = 34.0;
const CUSH: f32 = 11.0;

#[inline]
fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}
fn vnoise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (floor(x) as i32, floor(y) as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = lerp(hash(xi, yi), hash(xi + 1, yi), ux);
    let b = lerp(hash(xi, yi + 1), hash(xi + 1, yi + 1), ux);
    lerp(a, b, uy)
}

const LX: f32 = -0.5;
const LY: f32 = -0.6;
const LZ: f32 = 0.62;

/// Luz difusa + especular de uma normal (x, y no plano da tela, z para o observador).
fn light(nx: f32, ny: f32, nz: f32, shin: f32, spec: f32) -> (f32, f32) {
    let l = sqrt(LX * LX + LY * LY + LZ * LZ);
    let (lx, ly, lz) = (LX / l, LY / l, LZ / l);
    let d = (nx * lx + ny * ly + nz * lz).max(0.0);
    let (hx, hy, hz) = (lx, ly, lz + 1.0);
    let hl = sqrt(hx * hx + hy * hy + hz * hz);
    let s = ((nx * hx + ny * hy + nz * hz) / hl).max(0.0);
    (d, if spec > 0.0 { powf(s, shin) * spec } else { 0.0 })
}

fn shade(c: u32, k: f32, add: f32) -> u32 { pack(r8(c) * k + add * 255.0, g8(c) * k + add * 255.0, b8(c) * k + add * 255.0) }

/// Distância com sinal até um retângulo arredondado (negativa dentro).
fn sd_rrect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    let (hx, hy) = ((x1 - x0) * 0.5 - r, (y1 - y0) * 0.5 - r);
    let (qx, qy) = ((px - cx).abs() - hx, (py - cy).abs() - hy);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    sqrt(ox * ox + oy * oy) + qx.max(qy).min(0.0) - r
}

fn pocket_r(i: usize) -> f32 { if i == 1 || i == 4 { 14.0 } else { 16.0 } }

/// Tabela (almofada) em coordenadas da mesa: profundidade `d` (0 no nariz, 11 encostado na moldura) e se o ponto
/// cai nela. As pontas são chanfradas como no Godot (bocas das caçapas).
fn cushion(lx: f32, ly: f32) -> Option<(f32, u8)> {
    if ly < 0.0 && ly >= -CUSH && lx > -CUSH && lx < W + CUSH {
        let d = -ly;
        let a = lx >= GAP - d && lx <= 300.0 - MID_GAP + 4.0 * d / CUSH;
        let b = lx >= 300.0 + MID_GAP - 4.0 * d / CUSH && lx <= W - GAP + d;
        if a || b { return Some((d, 0)); }
    }
    if ly > H && ly <= H + CUSH && lx > -CUSH && lx < W + CUSH {
        let d = ly - H;
        let a = lx >= GAP - d && lx <= 300.0 - MID_GAP + 4.0 * d / CUSH;
        let b = lx >= 300.0 + MID_GAP - 4.0 * d / CUSH && lx <= W - GAP + d;
        if a || b { return Some((d, 1)); }
    }
    if lx < 0.0 && lx >= -CUSH && ly >= GAP + lx && ly <= H - GAP - lx { return Some((-lx, 2)); }
    if lx > W && lx <= W + CUSH && ly >= GAP - (lx - W) && ly <= H - GAP + (lx - W) { return Some((lx - W, 3)); }
    None
}

/// Desenha a mesa com o feltro em `f` (lógico). Sem fundo: a sombra da mesa cai no que já está no canvas.
pub fn draw(cv: &mut Canvas, f: V2, sk: &TableSkin) {
    let s = cv.s;
    let outer = rect(f.x - RAIL, f.y - RAIL, W + RAIL * 2.0, H + RAIL * 2.0);
    // sombra da mesa no chão (suave, um pouco para baixo)
    {
        let blur = 14.0;
        let (x0, y0) = (floor(cv.tx(outer.x - blur)) as i32, floor(cv.ty(outer.y - blur + 10.0)) as i32);
        let (x1, y1) = (ceil(cv.tx(outer.end_x() + blur)) as i32, ceil(cv.ty(outer.end_y() + blur + 10.0)) as i32);
        for py in y0.max(cv.clip.1)..y1.min(cv.clip.3) {
            for px in x0.max(cv.clip.0)..x1.min(cv.clip.2) {
                let (lx, ly) = ((px as f32 + 0.5 - cv.ox) / s, (py as f32 + 0.5 - cv.oy) / s - 10.0);
                let d = sd_rrect(lx, ly, outer.x, outer.y, outer.end_x(), outer.end_y(), 16.0);
                if d > 0.0 && d < blur { let a = 0.42 * (1.0 - d / blur) * (1.0 - d / blur); cv.plot(px, py, 0, a); }
            }
        }
    }
    let (x0, y0) = (floor(cv.tx(outer.x)) as i32, floor(cv.ty(outer.y)) as i32);
    let (x1, y1) = (ceil(cv.tx(outer.end_x())) as i32, ceil(cv.ty(outer.end_y())) as i32);
    let band = RAIL - CUSH;
    let pocket_floor = lighten(sk.pocket, 0.04);
    let lacq = sk.rail_mat == RailMat::Lacquer;
    for py in y0.max(cv.clip.1)..y1.min(cv.clip.3) {
        for px in x0.max(cv.clip.0)..x1.min(cv.clip.2) {
            let (gx, gy) = ((px as f32 + 0.5 - cv.ox) / s, (py as f32 + 0.5 - cv.oy) / s);
            let sd = sd_rrect(gx, gy, outer.x, outer.y, outer.end_x(), outer.end_y(), 16.0);
            let cov = (0.5 - sd * s).clamp(0.0, 1.0);
            if cov <= 0.0 { continue; }
            let (lx, ly) = (gx - f.x, gy - f.y);
            let mut col: u32;
            // ── caçapas (copo escuro, aro de metal do lado da moldura) ──
            let mut done = false;
            col = 0;
            for (i, pc) in POCKETS.iter().enumerate() {
                let pr = pocket_r(i);
                let (dx, dy) = (lx - pc.x, ly - pc.y);
                let d = sqrt(dx * dx + dy * dy);
                let outside_frame = lx < -8.0 || lx > W + 8.0 || ly < -8.0 || ly > H + 8.0;
                if d < pr + 4.5 && d >= pr - 0.5 && outside_frame {
                    // aro em meia-lua: tubo metálico (normal radial + para cima)
                    let k = ((d - pr) / 4.5).clamp(0.0, 1.0);
                    let nz = sqrt((1.0 - (k * 2.0 - 1.0) * (k * 2.0 - 1.0)).max(0.0));
                    let nr = k * 2.0 - 1.0;
                    let (nx, ny) = (dx / d.max(0.01) * nr, dy / d.max(0.01) * nr);
                    let (df, sp) = light(nx, ny, nz.max(0.15), if sk.trim_metal { 40.0 } else { 12.0 }, if sk.trim_metal { 0.9 } else { 0.35 });
                    let base = sk.trim;
                    let k2 = if sk.trim_metal { 0.35 + 0.9 * df } else { 0.45 + 0.6 * df };
                    col = shade(base, k2, sp);
                    if sk.glow.is_some() { col = mix(col, sk.trim, 0.5); }
                    done = true;
                    break;
                }
                if d < pr {
                    // copo: escuro com um degradê do couro e o brilho da borda de cima
                    let k = d / pr;
                    let lip = if dy < 0.0 { (1.0 - (pr - d) / 3.0).clamp(0.0, 1.0) * 0.18 } else { 0.0 };
                    col = shade(lighten(sk.pocket, 0.06), 0.35 + 0.65 * k * k, lip);
                    done = true;
                    break;
                }
            }
            if !done {
                if lx >= 0.0 && lx < W && ly >= 0.0 && ly < H {
                    // ── feltro: fibras, luz no centro, sombra das tabelas em cima e à esquerda ──
                    let u = lx / W - 0.42;
                    let v = ly / H - 0.40;
                    let dd = sqrt(u * u + v * v * 2.2);
                    let mut k = 1.10 - dd * 0.42;
                    let fib = (hash(px, py) - 0.5) * 0.06 + (vnoise(lx * 0.08, ly * 0.08) - 0.5) * 0.05;
                    k += fib;
                    let top = (1.0 - ly / 7.0).clamp(0.0, 1.0);
                    let left = (1.0 - lx / 7.0).clamp(0.0, 1.0);
                    let bot = (1.0 - (H - ly) / 3.0).clamp(0.0, 1.0);
                    let right = (1.0 - (W - lx) / 3.0).clamp(0.0, 1.0);
                    k *= 1.0 - 0.38 * top * top - 0.30 * left * left - 0.12 * bot - 0.12 * right;
                    let base = if k > 1.06 { mix(sk.cloth, sk.cloth_light, ((k - 1.06) * 4.0).min(1.0)) } else { sk.cloth };
                    col = shade(base, k.min(1.25), 0.0);
                    // linha de saída e marca do pé
                    if (lx - crate::physics::HEAD_X).abs() < 0.5 { col = mix(col, 0xffffff, 0.06); }
                    if (lx - crate::physics::FOOT.x).abs() < 1.0 && (ly - crate::physics::FOOT.y).abs() < 1.0 { col = mix(col, 0xffffff, 0.16); }
                } else if let Some((d, side)) = cushion(lx, ly) {
                    // ── tabela: face inclinada para a mesa, nariz claro ──
                    let toward = match side { 0 => (0.0, 1.0), 1 => (0.0, -1.0), 2 => (1.0, 0.0), _ => (-1.0, 0.0) };
                    let tilt = 0.55 * (1.0 - d / CUSH);
                    let (nx, ny) = (toward.0 * tilt, toward.1 * tilt);
                    let (df, sp) = light(nx, ny, 1.0, 10.0, 0.08);
                    col = shade(sk.cushion, 0.62 + 0.55 * df, sp);
                    if d < 0.9 { col = lighten(col, 0.16); }
                    col = shade(col, 1.0 + (hash(px, py) - 0.5) * 0.05, 0.0);
                } else if lx > -CUSH && lx < W + CUSH && ly > -CUSH && ly < H + CUSH {
                    // boca da caçapa (fundo escuro entre as tabelas)
                    col = pocket_floor;
                } else {
                    // ── moldura: perfil arredondado ──
                    let (ix0, iy0, ix1, iy1) = (-CUSH, -CUSH, W + CUSH, H + CUSH);
                    let ddx = if lx < ix0 { lx - ix0 } else if lx > ix1 { lx - ix1 } else { 0.0 };
                    let ddy = if ly < iy0 { ly - iy0 } else if ly > iy1 { ly - iy1 } else { 0.0 };
                    let din = sqrt(ddx * ddx + ddy * ddy).max(0.001);
                    let (ox, oy) = (ddx / din, ddy / din);
                    let u = (din / band).clamp(0.0, 1.0);
                    let out_d = (-sd).max(0.0); // distância até a borda de fora
                    // inclinação: sobe a partir da tabela, plano em cima, arredonda na borda de fora
                    let slope = if u < 0.16 { 1.6 * (1.0 - u / 0.16) } else if out_d < 5.0 { -1.8 * (1.0 - out_d / 5.0) } else { 0.0 };
                    let (nx, ny, nz) = (-ox * slope, -oy * slope, 1.0);
                    let nl = sqrt(nx * nx + ny * ny + nz * nz);
                    let (nx, ny, nz) = (nx / nl, ny / nl, nz / nl);
                    match sk.rail_mat {
                        RailMat::Wood => {
                            // veios ao longo da moldura
                            let (a, b) = if ox.abs() > oy.abs() { (ly, lx) } else { (lx, ly) };
                            let g = sin(a * 0.11 + b * 0.9 + vnoise(a * 0.02, b * 0.35) * 7.0) * 0.5 + 0.5;
                            let g2 = vnoise(a * 0.3, b * 1.7);
                            let base = mix(sk.rail_dark, sk.rail_light, (g * 0.55 + g2 * 0.35).clamp(0.0, 1.0));
                            let base = mix(sk.rail, base, 0.7);
                            let (df, sp) = light(nx, ny, nz, 30.0, 0.32);
                            col = shade(base, 0.55 + 0.6 * df, sp);
                        }
                        RailMat::Metal => {
                            let brush = (vnoise(lx * 0.05 + ly * 0.05, (lx - ly) * 2.0) - 0.5) * 0.08;
                            let (df, sp) = light(nx, ny, nz, 22.0, 0.55);
                            let env = 0.5 + 0.5 * (-(lx + ly) / (W + H)).clamp(-1.0, 1.0);
                            let base = mix(sk.rail_dark, sk.rail_light, (0.35 + 0.4 * env + brush).clamp(0.0, 1.0));
                            col = shade(base, 0.6 + 0.5 * df, sp);
                        }
                        RailMat::Lacquer => {
                            let (df, sp) = light(nx, ny, nz, 60.0, 0.65);
                            let base = if sk.glow.is_some() { sk.rail } else { mix(sk.rail, sk.rail_light, 0.25) };
                            col = shade(base, 0.55 + 0.7 * df, sp * if lacq { 1.0 } else { 0.5 });
                        }
                    }
                    // faixa de neon logo depois das tabelas
                    if let Some(g) = sk.glow {
                        let e = (din - 1.5).abs();
                        if e < 0.9 { col = mix(col, lighten(g, 0.3), 0.95); } else if e < 6.0 { col = mix(col, g, 0.45 * (1.0 - e / 6.0) * (1.0 - e / 6.0)); }
                    }
                    // marcadores (diamantes) no alto da moldura
                    for &sx in &[75.0, 150.0, 225.0, 375.0, 450.0, 525.0] {
                        for &sy in &[-22.0, 322.0] { col = sight(col, lx, ly, sx, sy, sk); }
                    }
                    for &sy in &[75.0, 150.0, 225.0] {
                        for &sx in &[-22.0, 622.0] { col = sight(col, lx, ly, sx, sy, sk); }
                    }
                }
            }
            let i = py as usize * cv.w + px as usize;
            cv.px[i] = blend(cv.px[i], col, cov);
        }
    }
}

fn sight(col: u32, lx: f32, ly: f32, sx: f32, sy: f32, sk: &TableSkin) -> u32 {
    let (dx, dy) = (lx - sx, ly - sy);
    let d = sqrt(dx * dx + dy * dy);
    if d > 3.2 { return col; }
    let k = (3.2 - d).clamp(0.0, 1.0);
    let hl = if dx < -0.4 && dy < -0.4 && d < 1.6 { 0.35 } else { 0.0 };
    let c = shade(sk.diamond, 0.9 + 0.2 * (1.0 - d / 3.2), hl);
    let c = if sk.glow.is_some() { lighten(c, 0.25) } else { c };
    mix(col, c, k)
}
