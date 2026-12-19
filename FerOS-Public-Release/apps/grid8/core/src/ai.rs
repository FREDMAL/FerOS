//! Adversário controlado pelo computador (porte do `pool_ai.gd`): bola fantasma + checagem de caminho.
use crate::math::*;
use crate::physics::{self, Ball, H, R, W};
use alloc::vec::Vec;

const AIM_POINTS: [V2; 6] = [v2(-1.0, -1.0), v2(300.0, -5.0), v2(601.0, -1.0), v2(-1.0, 301.0), v2(300.0, 305.0), v2(601.0, 301.0)];
const ANGLE_NOISE: [f32; 3] = [2.4, 1.0, 0.3];
const POWER_NOISE: [f32; 3] = [0.12, 0.06, 0.025];
const PICK_RANGE: [usize; 3] = [4, 2, 1];

/// Bolas que o jogador pode mirar (`group` -1 = mesa aberta).
pub fn targets(balls: &[Ball], group: i8, cleared: bool) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, b) in balls.iter().enumerate() {
        if !b.on_table || b.num == 0 { continue; }
        let ok = if cleared { b.num == 8 } else if group == -1 { b.num != 8 } else { (b.num < 8 && group == 0) || (b.num > 8 && group == 1) };
        if ok { out.push(i); }
    }
    out
}

fn clear(balls: &[Ball], a: V2, b: V2, skip: u8) -> bool {
    !balls.iter().any(|c| c.on_table && c.num != 0 && c.num != skip && physics::seg_dist(c.pos, a, b) < 2.0 * R - 0.5)
}

#[derive(Clone, Copy, Debug)]
pub struct Shot { pub dir: V2, pub power: f32, pub score: f32, pub num: u8 }

pub fn candidates(balls: &[Ball], cue: V2, tlist: &[usize]) -> Vec<Shot> {
    let mut out = Vec::new();
    for &ti in tlist {
        let b = &balls[ti];
        for (k, &p) in AIM_POINTS.iter().enumerate() {
            let mut u = p - b.pos;
            let d2 = u.len();
            if d2 < 1.0 { continue; }
            u = u / d2;
            let middle = k == 1 || k == 4;
            if middle && u.y.abs() < 0.45 { continue; }
            let ghost = b.pos - u * (2.0 * R);
            if ghost.x < R || ghost.x > W - R || ghost.y < R || ghost.y > H - R { continue; }
            let v = ghost - cue;
            let d1 = v.len();
            if d1 < 1.0 { continue; }
            let dir = v / d1;
            let c = dir.dot(u);
            if c < 0.25 { continue; }
            if !clear(balls, cue, ghost, b.num) || !clear(balls, b.pos, p, b.num) { continue; }
            let mut score = c * c * 1000.0 / (d1 + 1.6 * d2 + 60.0);
            if middle { score *= 0.85; }
            let v_obj = physics::speed_needed(d2, 120.0);
            let v_hit = v_obj / (c * (1.0 + physics::E_BALL) * 0.5);
            let v0 = physics::speed_needed(d1, v_hit);
            let pw = v0 / physics::MAX_SPEED;
            if pw > 1.0 { score *= 0.4; }
            out.push(Shot { dir, power: pw.clamp(0.12, 1.0), score, num: b.num });
        }
    }
    out
}

pub fn best_placement(balls: &[Ball], tlist: &[usize], kitchen: bool, rng: &mut Rng) -> V2 {
    let mut best_score = -1.0;
    let mut best = v2(physics::HEAD_X - 40.0, H * 0.5);
    for &ti in tlist {
        let b = &balls[ti];
        for (k, &p) in AIM_POINTS.iter().enumerate() {
            let mut u = p - b.pos;
            let d2 = u.len();
            if d2 < 1.0 { continue; }
            u = u / d2;
            if (k == 1 || k == 4) && u.y.abs() < 0.45 { continue; }
            if !clear(balls, b.pos, p, b.num) { continue; }
            let ghost = b.pos - u * (2.0 * R);
            for dist in [50.0f32, 80.0, 120.0] {
                let q = ghost - u * dist;
                if !physics::valid_spot(balls, q, kitchen) || !clear(balls, q, ghost, b.num) { continue; }
                let score = 1000.0 / (dist + 1.6 * d2 + 60.0);
                if score > best_score { best_score = score; best = q; }
            }
        }
    }
    if best_score < 0.0 {
        for _ in 0..200 {
            let q = v2(rng.range(R + 2.0, (if kitchen { physics::HEAD_X } else { W }) - R - 2.0), rng.range(R + 2.0, H - R - 2.0));
            if physics::valid_spot(balls, q, kitchen) { return q; }
        }
    }
    best
}

#[derive(Clone, Copy, Debug)]
pub struct Plan { pub dir: V2, pub power: f32, pub place: Option<V2> }

pub fn plan(balls: &[Ball], mut cue: V2, group: i8, cleared: bool, diff: usize, is_break: bool, in_hand: bool, rng: &mut Rng) -> Plan {
    let mut res = Plan { dir: V2::RIGHT, power: 0.5, place: None };
    if is_break {
        let mut place = cue;
        if in_hand { place = v2(physics::HEAD_X - 35.0, H * 0.5 + rng.range(-50.0, 50.0)); res.place = Some(place); }
        let mut apex = physics::FOOT;
        for b in balls { if b.on_table && b.num != 0 && b.pos.x < apex.x + 1.0 { apex = b.pos; } }
        res.dir = (apex - place).norm().rot(rng.range(-0.012, 0.012));
        res.power = rng.range(0.9, 1.0);
        return res;
    }
    let tlist = targets(balls, group, cleared);
    if in_hand { cue = best_placement(balls, &tlist, false, rng); res.place = Some(cue); }
    let mut shots = candidates(balls, cue, &tlist);
    if shots.is_empty() {
        // jogada de segurança: toca na bola legal mais próxima
        let mut best: Option<usize> = None;
        for &ti in &tlist {
            if clear(balls, cue, balls[ti].pos, balls[ti].num) && best.map_or(true, |b| balls[ti].pos.dist(cue) < balls[b].pos.dist(cue)) { best = Some(ti); }
        }
        if best.is_none() && !tlist.is_empty() { best = Some(tlist[rng.randi(tlist.len() as u32) as usize]); }
        if let Some(b) = best {
            res.dir = (balls[b].pos - cue).norm();
            res.power = (physics::speed_needed(cue.dist(balls[b].pos), 380.0) / physics::MAX_SPEED).clamp(0.25, 0.8);
        }
        return res;
    }
    shots.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(core::cmp::Ordering::Equal));
    let d = diff.min(2);
    let idx = rng.randi(PICK_RANGE[d].min(shots.len()) as u32) as usize;
    let s = shots[idx];
    res.dir = s.dir.rot(rad(rng.randfn(0.0, ANGLE_NOISE[d])));
    res.power = (s.power * (1.0 + rng.randfn(0.0, POWER_NOISE[d])) + 0.03).clamp(0.12, 1.0);
    res
}
