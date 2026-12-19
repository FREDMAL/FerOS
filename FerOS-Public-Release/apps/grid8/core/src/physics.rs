//! Física 2D da sinuca (porte fiel do `pool_physics.gd`): atrito, colisões bola-bola, tabelas, bicos e caçapas.
//! Coordenadas da mesa: (0,0) no canto superior esquerdo do feltro, 600 × 300.
use crate::math::*;
use alloc::vec::Vec;

pub const W: f32 = 600.0;
pub const H: f32 = 300.0;
pub const R: f32 = 8.0;
pub const HEAD_X: f32 = 150.0;
pub const FOOT: V2 = v2(450.0, 150.0);
pub const GAP: f32 = 16.0;
pub const MID_GAP: f32 = 15.0;
pub const FRICTION: f32 = 150.0;
pub const DAMP: f32 = 0.30;
pub const MAX_SPEED: f32 = 1350.0;
pub const E_BALL: f32 = 0.95;
pub const E_RAIL: f32 = 0.78;
pub const STOP_SPEED: f32 = 4.0;
pub const SUBSTEPS: usize = 8;

pub const POCKETS: [V2; 6] = [v2(-5.0, -5.0), v2(300.0, -9.0), v2(605.0, -5.0), v2(-5.0, 305.0), v2(300.0, 309.0), v2(605.0, 305.0)];
pub const POCKET_R: [f32; 6] = [17.0, 15.0, 17.0, 17.0, 15.0, 17.0];
pub const JAWS: [V2; 12] = [
    v2(16.0, 0.0), v2(285.0, 0.0), v2(315.0, 0.0), v2(584.0, 0.0),
    v2(16.0, 300.0), v2(285.0, 300.0), v2(315.0, 300.0), v2(584.0, 300.0),
    v2(0.0, 16.0), v2(0.0, 284.0), v2(600.0, 16.0), v2(600.0, 284.0),
];

#[derive(Clone, Debug)]
pub struct Ball {
    pub num: u8,
    pub pos: V2,
    pub vel: V2,
    pub on_table: bool,
    pub sink_t: f32,
    pub sink_from: V2,
    pub sink_to: V2,
}

impl Ball {
    pub fn new(num: u8, pos: V2) -> Ball { Ball { num, pos, vel: V2::ZERO, on_table: true, sink_t: -1.0, sink_from: V2::ZERO, sink_to: V2::ZERO } }
    pub fn moving(&self) -> bool { self.on_table && self.vel != V2::ZERO }
    pub fn sinking(&self) -> bool { self.sink_t >= 0.0 && self.sink_t < 1.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ev { Ball { a: u8, b: u8, s: f32 }, Rail { a: u8, s: f32 }, Pocket { a: u8 } }

pub fn step(balls: &mut [Ball], dt: f32, events: &mut Vec<Ev>) {
    for b in balls.iter_mut() {
        if !b.on_table { continue; }
        let sp = b.vel.len();
        if sp > 0.0 {
            let ns = sp - (FRICTION + DAMP * sp) * dt;
            if ns < STOP_SPEED { b.vel = V2::ZERO; } else { b.vel *= ns / sp; }
            b.pos += b.vel * dt;
        }
    }
    let n = balls.len();
    let d2r = 4.0 * R * R;
    for i in 0..n {
        if !balls[i].on_table { continue; }
        for j in i + 1..n {
            if !balls[j].on_table { continue; }
            let d = balls[j].pos - balls[i].pos;
            let dist2 = d.len2();
            if dist2 < d2r && dist2 > 0.000001 {
                let dist = sqrt(dist2);
                let nrm = d / dist;
                let overlap = 2.0 * R - dist;
                balls[i].pos -= nrm * (overlap * 0.5);
                balls[j].pos += nrm * (overlap * 0.5);
                let rel = (balls[i].vel - balls[j].vel).dot(nrm);
                if rel > 0.0 {
                    let imp = rel * (1.0 + E_BALL) * 0.5;
                    balls[i].vel -= nrm * imp;
                    balls[j].vel += nrm * imp;
                    events.push(Ev::Ball { a: balls[i].num, b: balls[j].num, s: rel });
                }
            }
        }
    }
    for b in balls.iter_mut() {
        if b.on_table {
            rails(b, events);
            if b.on_table { pockets(b, events); }
        }
    }
}

fn in_x(x: f32) -> bool { x > GAP && x < W - GAP && (x - W * 0.5).abs() > MID_GAP }
fn in_y(y: f32) -> bool { y > GAP && y < H - GAP }

fn rails(b: &mut Ball, ev: &mut Vec<Ev>) {
    let p = b.pos;
    if p.y < R && p.y > -2.0 && in_x(p.x) {
        b.pos.y = R;
        if b.vel.y < 0.0 { ev.push(Ev::Rail { a: b.num, s: -b.vel.y }); b.vel.y = -b.vel.y * E_RAIL; b.vel.x *= 0.97; }
    } else if p.y > H - R && p.y < H + 2.0 && in_x(p.x) {
        b.pos.y = H - R;
        if b.vel.y > 0.0 { ev.push(Ev::Rail { a: b.num, s: b.vel.y }); b.vel.y = -b.vel.y * E_RAIL; b.vel.x *= 0.97; }
    }
    let p = b.pos;
    if p.x < R && p.x > -2.0 && in_y(p.y) {
        b.pos.x = R;
        if b.vel.x < 0.0 { ev.push(Ev::Rail { a: b.num, s: -b.vel.x }); b.vel.x = -b.vel.x * E_RAIL; b.vel.y *= 0.97; }
    } else if p.x > W - R && p.x < W + 2.0 && in_y(p.y) {
        b.pos.x = W - R;
        if b.vel.x > 0.0 { ev.push(Ev::Rail { a: b.num, s: b.vel.x }); b.vel.x = -b.vel.x * E_RAIL; b.vel.y *= 0.97; }
    }
    for jp in JAWS {
        let d = b.pos - jp;
        let l2 = d.len2();
        if l2 < R * R && l2 > 0.0001 {
            let l = sqrt(l2);
            let nrm = d / l;
            b.pos = jp + nrm * R;
            let vn = b.vel.dot(nrm);
            if vn < 0.0 { ev.push(Ev::Rail { a: b.num, s: -vn }); b.vel -= nrm * (vn * (1.0 + E_RAIL)); }
        }
    }
}

fn pockets(b: &mut Ball, ev: &mut Vec<Ev>) {
    for i in 0..POCKETS.len() {
        if b.pos.dist2(POCKETS[i]) < POCKET_R[i] * POCKET_R[i] { pot(b, POCKETS[i], ev); return; }
    }
    if b.pos.x < -R || b.pos.x > W + R || b.pos.y < -R || b.pos.y > H + R {
        let best = nearest_pocket(b.pos);
        pot(b, best, ev);
    }
}

pub fn nearest_pocket(p: V2) -> V2 {
    let mut best = POCKETS[0];
    for pc in POCKETS { if p.dist2(pc) < p.dist2(best) { best = pc; } }
    best
}

fn pot(b: &mut Ball, pc: V2, ev: &mut Vec<Ev>) {
    b.on_table = false;
    b.sink_t = 0.0;
    b.sink_from = b.pos;
    b.sink_to = pc;
    b.vel = V2::ZERO;
    ev.push(Ev::Pocket { a: b.num });
}

pub struct Hit { pub t: f32, pub ball: Option<u8>, pub point: V2 }

/// Lança um círculo de raio R a partir de `origin` na direção `dir`.
pub fn cast(origin: V2, dir: V2, balls: &[Ball], skip: u8) -> Hit {
    let mut best_t = f32::INFINITY;
    let mut hit = None;
    for b in balls {
        if !b.on_table || b.num == skip { continue; }
        let oc = origin - b.pos;
        let bq = oc.dot(dir);
        let cq = oc.len2() - 4.0 * R * R;
        let disc = bq * bq - cq;
        if disc >= 0.0 {
            let t = -bq - sqrt(disc);
            if t > 0.0 && t < best_t { best_t = t; hit = Some(b.num); }
        }
    }
    let mut tw = f32::INFINITY;
    if dir.x > 0.0001 { tw = tw.min((W - R - origin.x) / dir.x); } else if dir.x < -0.0001 { tw = tw.min((R - origin.x) / dir.x); }
    if dir.y > 0.0001 { tw = tw.min((H - R - origin.y) / dir.y); } else if dir.y < -0.0001 { tw = tw.min((R - origin.y) / dir.y); }
    tw = tw.max(0.0);
    if tw < best_t { best_t = tw; hit = None; }
    Hit { t: best_t, ball: hit, point: origin + dir * best_t }
}

/// Velocidade inicial para percorrer `s` px e ainda chegar com `vend`.
pub fn speed_needed(s: f32, vend: f32) -> f32 {
    let mut v = vend.max(40.0);
    let steps = 40;
    let dx = s / steps as f32;
    for _ in 0..steps { v += (FRICTION + DAMP * v) / v * dx; }
    v
}

pub fn valid_spot(balls: &[Ball], p: V2, kitchen: bool) -> bool {
    if p.x < R + 1.0 || p.x > W - R - 1.0 || p.y < R + 1.0 || p.y > H - R - 1.0 { return false; }
    if kitchen && p.x > HEAD_X { return false; }
    !balls.iter().any(|b| b.on_table && b.num != 0 && b.pos.dist(p) < 2.0 * R + 0.5)
}

pub fn seg_dist(p: V2, a: V2, b: V2) -> f32 {
    let ab = b - a;
    let l2 = ab.len2();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).dist(p)
}
