//! A partida (porte do `game.gd`, sem o modo online): regras do 8-ball, tacada pelo arrasto, pela alavanca de
//! FORÇA ou pelo Espaço, roda GIRAR de precisão, bola na mão, IA em três níveis, desfazer, calhas das bolas
//! encaçapadas, pausa e fim de jogo. Desenho: a mesa pré-desenhada + bolas, taco e mira em 3D por software +
//! o HUD em pixel art.
use crate::app::{Ctx, Key, Mode};
use crate::art::{self, GOLD};
use crate::ball3d::{self, Rot};
use crate::cue3d;
use crate::font;
use crate::gfx::*;
use crate::math::*;
use crate::physics::{self, Ball, Ev, H, R, W};
use crate::settings::{DIFF_NAMES, GUIDE_NAMES};
use crate::skins::{BALLS, CUES};
use crate::sound::Sfx;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::vec;

pub const F: V2 = v2(180.0, 150.0);
const STRIP_W: f32 = 584.0;
pub const POWER_BAR: Rect = rect(80.0, 148.0, 48.0, 304.0);
pub const TRAYS: [Rect; 2] = [rect(38.0, 160.0, 30.0, 188.0), rect(892.0, 160.0, 30.0, 188.0)];
const TRAY_STEP: f32 = 20.0;
pub const WHEEL: Rect = rect(832.0, 148.0, 52.0, 304.0);
const WHEEL_FINE: f32 = 0.0006;
const WHEEL_FAST: f32 = 0.0045;
const ARROW_STEP: f32 = 0.1;
const HANDLE_H: f32 = 26.0;
const CUE_LEN: f32 = 300.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum St { Aim, Hand, Moving, Ai, Over }

#[derive(Clone, Default)]
struct Shot { first: i8, potted: Vec<u8>, cue_potted: bool, rail: bool, cleared_before: bool }

#[derive(Clone)]
struct Snapshot { balls: Vec<(u8, V2, bool)>, current: usize, groups: [i8; 2], is_break: bool, aim: V2, log: Vec<u8>, pby: [i8; 16] }

pub struct Game {
    pub mode: Mode,
    pub diff: usize,
    pub balls: Vec<Ball>,
    pub state: St,
    pub current: usize,
    pub groups: [i8; 2],
    pub is_break: bool,
    pub ball_in_hand: bool,
    breaker: usize,
    pub aim_dir: V2,
    pub power: f32,
    dragging: bool,
    drag_start: V2,
    kb_charging: bool,
    kb_t: f32,
    strike_t: f32,
    strike_power: f32,
    strike_origin: V2,
    strike_dir: V2,
    pub hand_pos: V2,
    wait_release: bool,
    shot: Shot,
    events: Vec<Ev>,
    potted_log: Vec<u8>,
    potted_by: [i8; 16],
    tray_pos: [Option<(V2, usize)>; 16],
    pub msg: String,
    pub msg_t: f32,
    msg_col: u32,
    undo: Option<Snapshot>,
    pub t: f32,
    ai_t: f32,
    ai_plan: Option<crate::ai::Plan>,
    ai_start_dir: V2,
    pub paused: bool,
    pause_sel: usize,
    over_sel: usize,
    pub winner: i8,
    pub over_reason: String,
    over_t: f32,
    hover_top: Option<&'static str>,
    hint_rects: Vec<(&'static str, Rect)>,
    wheel_drag: bool,
    wheel_last_y: f32,
    wheel_off: f32,
    pbar_drag: bool,
    pbar_start: f32,
    wheel_arrow: i32,
    arrow_t: f32,
    ratchet_acc: f32,
    status_msg: String,
    status_col: u32,
    aim_lock: bool,
    lock_accum: f32,
    mouse: V2,
    pub rots: [Rot; 16],
    prev: [Option<V2>; 16],
    acc: f32,
}

impl Game {
    pub fn new(ctx: &mut Ctx, mode: Mode) -> Game {
        let mut rots = [Rot::ID; 16];
        for r in rots.iter_mut() { *r = Rot::initial(&mut ctx.rng); }
        let mut g = Game {
            mode, diff: ctx.set.difficulty, balls: Vec::new(), state: St::Aim, current: 0, groups: [-1, -1], is_break: true, ball_in_hand: true, breaker: 0,
            aim_dir: V2::RIGHT, power: 0.0, dragging: false, drag_start: V2::ZERO, kb_charging: false, kb_t: 0.0, strike_t: 9.0, strike_power: 0.0,
            strike_origin: V2::ZERO, strike_dir: V2::RIGHT, hand_pos: v2(100.0, 150.0), wait_release: false, shot: Shot::default(), events: Vec::new(),
            potted_log: Vec::new(), potted_by: [-1; 16], tray_pos: [None; 16], msg: String::new(), msg_t: 0.0, msg_col: 0xffffff, undo: None, t: 0.0,
            ai_t: 0.0, ai_plan: None, ai_start_dir: V2::RIGHT, paused: false, pause_sel: 0, over_sel: 0, winner: -1, over_reason: String::new(), over_t: 0.0,
            hover_top: None, hint_rects: Vec::new(), wheel_drag: false, wheel_last_y: 0.0, wheel_off: 0.0, pbar_drag: false, pbar_start: 0.0, wheel_arrow: 0,
            arrow_t: 0.0, ratchet_acc: 0.0, status_msg: String::new(), status_col: 0xffffff, aim_lock: false, lock_accum: 0.0, mouse: V2::ZERO, rots, prev: [None; 16], acc: 0.0,
        };
        g.new_game(ctx);
        g
    }

    pub fn new_game(&mut self, ctx: &mut Ctx) {
        self.balls.clear();
        self.tray_pos = [None; 16];
        self.potted_by = [-1; 16];
        let mut cue = Ball::new(0, v2(physics::HEAD_X - 40.0, H * 0.5));
        cue.on_table = false;
        self.balls.push(cue);
        self.rack(ctx);
        self.groups = [-1, -1];
        self.is_break = true;
        self.ball_in_hand = true;
        self.current = if self.mode != Mode::Practice { self.breaker } else { 0 };
        self.winner = -1;
        self.undo = None;
        self.paused = false;
        self.potted_log.clear();
        self.aim_dir = V2::RIGHT;
        self.hand_pos = v2(physics::HEAD_X - 40.0, H * 0.5);
        if self.mode == Mode::Practice { self.toast("TREINO LIVRE", GOLD); } else { let t = format!("{} QUEBRA", self.name(self.current)); self.toast(&t, GOLD); }
        self.begin_turn(ctx);
    }

    fn rack(&mut self, ctx: &mut Ctx) {
        let mut solids = vec![1u8, 2, 3, 4, 5, 6, 7];
        let mut stripes = vec![9u8, 10, 11, 12, 13, 14, 15];
        ctx.rng.shuffle(&mut solids);
        ctx.rng.shuffle(&mut stripes);
        let mut nums = [0u8; 15];
        nums[4] = 8;
        if ctx.rng.randi(2) == 0 { nums[10] = solids.pop().unwrap(); nums[14] = stripes.pop().unwrap(); } else { nums[10] = stripes.pop().unwrap(); nums[14] = solids.pop().unwrap(); }
        let mut rest: Vec<u8> = solids.into_iter().chain(stripes).collect();
        ctx.rng.shuffle(&mut rest);
        for k in 0..15 { if nums[k] == 0 { nums[k] = rest.pop().unwrap(); } }
        let dx = R * sqrt(3.0) + 0.15;
        let dy = 2.0 * R + 0.15;
        let mut k = 0;
        for i in 0..5 {
            for j in 0..=i {
                let p = physics::FOOT + v2(i as f32 * dx, (j as f32 - i as f32 * 0.5) * dy) + v2(ctx.rng.range(-0.05, 0.05), ctx.rng.range(-0.05, 0.05));
                self.balls.push(Ball::new(nums[k], p));
                k += 1;
            }
        }
    }

    pub fn is_human(&self, p: usize) -> bool { self.mode != Mode::Ai || p == 0 }
    pub fn is_ai(&self, p: usize) -> bool { self.mode == Mode::Ai && p == 1 }
    pub fn name(&self, p: usize) -> String {
        match self.mode { Mode::Ai => if p == 0 { "VOCÊ".into() } else { "IA".into() }, Mode::Practice => "VOCÊ".into(), Mode::Pvp => format!("JOGADOR {}", p + 1) }
    }
    fn group_name(g: i8) -> &'static str { match g { 0 => "LISAS", 1 => "LISTRADAS", _ => "—" } }
    fn group_of(n: u8) -> i8 { if n < 8 { 0 } else { 1 } }
    pub fn ball(&self, n: u8) -> &Ball { self.balls.iter().find(|b| b.num == n).unwrap() }
    fn ball_mut(&mut self, n: u8) -> &mut Ball { self.balls.iter_mut().find(|b| b.num == n).unwrap() }
    fn cue(&self) -> &Ball { self.ball(0) }
    fn cue_mut(&mut self) -> &mut Ball { self.ball_mut(0) }
    fn remaining(&self, g: i8) -> usize { self.balls.iter().filter(|b| b.on_table && b.num != 0 && b.num != 8 && Self::group_of(b.num) == g).count() }
    fn cleared(&self, p: usize) -> bool { self.groups[p] != -1 && self.remaining(self.groups[p]) == 0 }

    fn begin_turn(&mut self, ctx: &mut Ctx) {
        self.dragging = false; self.wheel_drag = false; self.pbar_drag = false; self.power = 0.0; self.kb_charging = false;
        if self.ball_in_hand { self.cue_mut().on_table = false; }
        if !self.is_ai(self.current) {
            self.state = if self.ball_in_hand { St::Hand } else { St::Aim };
            if self.state == St::Hand { let p = if self.is_break { self.hand_pos } else { self.cue().pos }; self.hand_pos = self.clamp_hand(p); }
        } else {
            self.state = St::Ai;
            self.ai_t = 0.0;
            self.ai_start_dir = self.aim_dir;
            let (cp, g, cl) = (self.cue().pos, self.groups[self.current], self.cleared(self.current));
            let plan = crate::ai::plan(&self.balls, cp, g, cl, self.diff, self.is_break, self.ball_in_hand, &mut ctx.rng);
            if self.ball_in_hand {
                let c = self.cue_mut();
                if let Some(p) = plan.place { c.pos = p; }
                c.on_table = true; c.vel = V2::ZERO;
                self.ball_in_hand = false;
            }
            self.ai_plan = Some(plan);
        }
    }

    // ───────────────────────── laço ─────────────────────────
    pub fn update(&mut self, ctx: &mut Ctx, dt: f32) {
        self.t += dt;
        if self.msg_t > 0.0 { self.msg_t -= dt; }
        self.strike_t += dt;
        if self.state == St::Over { self.over_t += dt; }
        for b in self.balls.iter_mut() { if b.sinking() { b.sink_t = (b.sink_t + dt * 4.0).min(1.0); } }
        if !self.paused {
            match self.state {
                St::Aim if self.is_human(self.current) => {
                    let k = &ctx.keys;
                    let mut rot = 0.0;
                    if k.left { rot -= 1.0; }
                    if k.right { rot += 1.0; }
                    if rot != 0.0 && !self.dragging { let spd = if k.shift { 0.12 } else { 1.1 }; self.rotate_aim(ctx, rot * spd * dt); }
                    if self.kb_charging { self.kb_t += dt; self.power = pingpong(self.kb_t * 0.9, 1.0); }
                }
                St::Hand if self.is_human(self.current) => {
                    let k = &ctx.keys;
                    let mv = v2(k.right as i32 as f32 - k.left as i32 as f32, k.down as i32 as f32 - k.up as i32 as f32);
                    if mv != V2::ZERO { self.hand_pos = self.clamp_hand(self.hand_pos + mv * (160.0 * dt)); }
                }
                St::Ai => self.ai_update(ctx, dt),
                _ => {}
            }
            if self.wheel_arrow != 0 && self.state == St::Aim {
                self.arrow_t += dt;
                if self.arrow_t > 0.35 {
                    let rate = (1.5 + (self.arrow_t - 0.35) * 6.0).clamp(1.5, 12.0);
                    let a = rad(rate * dt) * self.wheel_arrow as f32;
                    self.rotate_aim(ctx, a);
                }
            }
        }
        // física a 60 passos por segundo, 8 subpassos cada (como o `_physics_process`)
        if !self.paused && self.state == St::Moving {
            self.acc += dt.min(0.1);
            let step = 1.0 / 60.0;
            while self.acc >= step && self.state == St::Moving {
                self.acc -= step;
                self.physics_tick(ctx, step);
            }
        } else { self.acc = 0.0; }
        self.update_trays(dt);
        self.update_rolls();
    }

    fn physics_tick(&mut self, ctx: &mut Ctx, delta: f32) {
        let dt = delta / physics::SUBSTEPS as f32;
        for _ in 0..physics::SUBSTEPS {
            self.events.clear();
            let mut ev = core::mem::take(&mut self.events);
            physics::step(&mut self.balls, dt, &mut ev);
            for e in ev.iter() { self.handle_event(ctx, *e); }
            self.events = ev;
        }
        let moving = self.balls.iter().any(|b| b.moving() || b.sinking());
        if !moving { self.resolve(ctx); }
    }

    fn handle_event(&mut self, ctx: &mut Ctx, e: Ev) {
        match e {
            Ev::Ball { a, b, s } => {
                if self.shot.first == -1 { if a == 0 { self.shot.first = b as i8; } else if b == 0 { self.shot.first = a as i8; } }
                ctx.sfx(Sfx::Ball, (s / 650.0).clamp(0.04, 1.0));
            }
            Ev::Rail { s, .. } => {
                if self.shot.first != -1 { self.shot.rail = true; }
                ctx.sfx(Sfx::Rail, (s / 800.0).clamp(0.03, 0.8));
            }
            Ev::Pocket { a } => {
                self.shot.potted.push(a);
                if a == 0 { self.shot.cue_potted = true; } else { self.potted_log.push(a); self.potted_by[a as usize] = self.current as i8; }
                ctx.sfx(Sfx::Pocket, 0.9);
            }
        }
    }

    pub fn shoot(&mut self, ctx: &mut Ctx, dir: V2, pw: f32) {
        if pw < 0.02 { return; }
        if self.is_human(self.current) { self.undo = Some(self.snapshot()); }
        let cb = self.cleared(self.current);
        self.shot = Shot { first: -1, potted: Vec::new(), cue_potted: false, rail: false, cleared_before: cb };
        let d = dir.norm();
        self.cue_mut().vel = d * (pw * physics::MAX_SPEED);
        self.strike_t = 0.0;
        self.strike_power = pw;
        self.strike_origin = self.cue().pos;
        self.strike_dir = d;
        self.state = St::Moving;
        self.dragging = false; self.kb_charging = false; self.power = 0.0;
        ctx.sfx(Sfx::Cue, 0.35 + pw * 0.65);
    }

    fn resolve(&mut self, ctx: &mut Ctx) {
        let mut potted = self.shot.potted.clone();
        if self.mode == Mode::Practice {
            self.is_break = false;
            if self.shot.cue_potted { self.ball_in_hand = true; self.toast("BRANCA NA CAÇAPA\nBOLA NA MÃO", 0xff6a5a); ctx.sfx(Sfx::Foul, 0.6); }
            let left = self.balls.iter().filter(|b| b.on_table && b.num != 0).count();
            if left == 0 { self.toast("MESA LIMPA!\nNOVA RODADA", GOLD); ctx.sfx(Sfx::Win, 1.0); self.rerack_practice(ctx); return; }
            self.begin_turn(ctx);
            return;
        }
        let me = self.current;
        let opp = 1 - me;
        let mut foul = "";
        let my_group = self.groups[me];
        let cleared = self.shot.cleared_before;
        let first = self.shot.first;
        if self.shot.cue_potted { foul = "BRANCA NA CAÇAPA"; }
        else if first == -1 { foul = "NÃO TOCOU EM NENHUMA BOLA"; }
        else if !self.is_break {
            if my_group == -1 { if first == 8 { foul = "TOCOU NA 8 PRIMEIRO"; } }
            else if cleared { if first != 8 { foul = "PRECISAVA TOCAR NA 8"; } }
            else if first == 8 || Self::group_of(first as u8) != my_group { foul = "TOCOU NA BOLA ERRADA"; }
            if foul.is_empty() && potted.is_empty() && !self.shot.rail { foul = "NENHUMA BOLA NA TABELA"; }
        }
        if potted.contains(&8) {
            if self.is_break {
                self.respot_eight();
                potted.retain(|&n| n != 8);
                self.potted_log.retain(|&n| n != 8);
                self.potted_by[8] = -1;
                self.toast("8 NA QUEBRA\nRECOLOCADA", GOLD);
            } else {
                if cleared && foul.is_empty() { let r = format!("{} ENCAÇAPOU A 8!", self.name(me)); self.game_over(ctx, me, r); }
                else if !cleared { let r = format!("{} ENCAÇAPOU A 8 CEDO", self.name(me)); self.game_over(ctx, opp, r); }
                else { self.game_over(ctx, opp, "FALTA NA BOLA 8".into()); }
                return;
            }
        }
        let mut keep = false;
        if foul.is_empty() {
            if self.groups[me] == -1 && !self.is_break {
                if let Some(&n) = potted.iter().find(|&&n| n != 0 && n != 8) {
                    self.groups[me] = Self::group_of(n);
                    self.groups[opp] = 1 - self.groups[me];
                    let t = format!("{}: {}", self.name(me), Self::group_name(self.groups[me]));
                    self.toast(&t, GOLD);
                }
            }
            for &n in &potted { if n != 0 && n != 8 && (self.groups[me] == -1 || Self::group_of(n) == self.groups[me]) { keep = true; } }
        }
        self.is_break = false;
        if !foul.is_empty() {
            self.current = opp;
            self.ball_in_hand = true;
            let t = format!("FALTA! {}\n{}: BOLA NA MÃO", foul, self.name(opp));
            self.toast(&t, 0xff6a5a);
            ctx.sfx(Sfx::Foul, 0.7);
        } else if !keep {
            self.current = opp;
            if self.msg_t <= 0.4 {
                let t = if self.mode == Mode::Pvp { format!("VEZ DE {}", self.name(self.current)) } else if self.current == 0 { "SUA VEZ".into() } else { "VEZ DA IA".into() };
                self.toast(&t, 0xffffff);
            }
            ctx.sfx(Sfx::Turn, 0.7);
        }
        self.begin_turn(ctx);
    }

    fn respot_eight(&mut self) {
        let cue = self.cue().pos;
        let mut p = physics::FOOT;
        while !physics::valid_spot(&self.balls, p, false) || p.dist(cue) < 2.0 * R + 1.0 {
            p.x += 2.0;
            if p.x > W - R { p = v2(physics::FOOT.x, p.y + 2.0 * R + 1.0); }
            if p.y > H - R { break; }
        }
        let b = self.ball_mut(8);
        b.pos = p; b.vel = V2::ZERO; b.on_table = true; b.sink_t = -1.0;
    }

    fn rerack_practice(&mut self, ctx: &mut Ctx) {
        let (keep, cpos) = (self.cue().on_table, self.cue().pos);
        let cue = self.cue().clone();
        self.balls.clear();
        self.balls.push(cue);
        self.rack(ctx);
        self.potted_log.clear();
        self.potted_by = [-1; 16];
        self.tray_pos = [None; 16];
        for n in 1..16 { self.prev[n] = None; }
        if keep && cpos.x < physics::FOOT.x - 40.0 { self.cue_mut().pos = cpos; self.ball_in_hand = false; } else { self.ball_in_hand = true; }
        self.is_break = true;
        self.begin_turn(ctx);
    }

    fn game_over(&mut self, ctx: &mut Ctx, w: usize, reason: String) {
        self.state = St::Over;
        self.winner = w as i8;
        self.over_reason = reason;
        self.over_sel = 0;
        self.over_t = 0.0;
        if self.mode == Mode::Ai {
            if w == 0 { ctx.set.wins[self.diff] += 1; ctx.save(); ctx.sfx(Sfx::Win, 1.0); } else { ctx.sfx(Sfx::Lose, 1.0); }
        } else { ctx.sfx(Sfx::Win, 1.0); }
        self.breaker = 1 - self.breaker;
    }

    fn ai_update(&mut self, ctx: &mut Ctx, dt: f32) {
        self.ai_t += dt;
        let Some(plan) = self.ai_plan else { return };
        let (target, pw) = (plan.dir, plan.power);
        if self.ai_t < 0.5 {
        } else if self.ai_t < 1.3 {
            let k = smoothstep(0.5, 1.3, self.ai_t);
            self.aim_dir = self.ai_start_dir.slerp(target, k).norm();
        } else if self.ai_t < 1.85 {
            self.aim_dir = target;
            self.power = pw * smoothstep(1.3, 1.75, self.ai_t);
        } else {
            self.aim_dir = target;
            self.ai_plan = None;
            self.shoot(ctx, target, pw);
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { balls: self.balls.iter().map(|b| (b.num, b.pos, b.on_table)).collect(), current: self.current, groups: self.groups, is_break: self.is_break, aim: self.aim_dir, log: self.potted_log.clone(), pby: self.potted_by }
    }

    fn undo(&mut self, ctx: &mut Ctx) {
        if self.state == St::Moving { return; }
        let Some(d) = self.undo.take() else { return };
        for (n, p, on) in &d.balls {
            let b = self.ball_mut(*n);
            b.pos = *p; b.on_table = *on; b.vel = V2::ZERO; b.sink_t = -1.0;
            self.prev[*n as usize] = None;
        }
        self.current = d.current;
        self.groups = d.groups;
        self.is_break = d.is_break;
        self.aim_dir = d.aim;
        self.potted_log = d.log;
        self.potted_by = d.pby;
        self.ball_in_hand = false;
        self.winner = -1;
        self.toast("JOGADA DESFEITA", 0x9ad0ff);
        ctx.sfx(Sfx::UiBack, 1.0);
        self.begin_turn(ctx);
    }

    fn reaim(&mut self, ctx: &mut Ctx) {
        if self.state != St::Aim { return; }
        let mut tl = crate::ai::targets(&self.balls, self.groups[self.current], self.cleared(self.current));
        if self.mode == Mode::Practice {
            tl = crate::ai::targets(&self.balls, -1, false);
            if let Some(i) = self.balls.iter().position(|b| b.num == 8 && b.on_table) { tl.push(i); }
        }
        let cp = self.cue().pos;
        if let Some(&best) = tl.iter().min_by(|&&a, &&b| self.balls[a].pos.dist(cp).partial_cmp(&self.balls[b].pos.dist(cp)).unwrap()) {
            self.aim_dir = (self.balls[best].pos - cp).norm();
            ctx.sfx(Sfx::UiMove, 1.0);
        }
    }

    fn toast(&mut self, text: &str, c: u32) { self.msg = text.to_string(); self.msg_col = c; self.msg_t = 2.4; }

    // ───────────────────────── calhas e rolagem ─────────────────────────
    fn owner_of(&self, n: u8) -> usize {
        if self.mode == Mode::Practice { return 0; }
        let who = if n == 8 || self.groups[0] == -1 { let p = self.potted_by[n as usize]; if p < 0 { self.current } else { p as usize } } else if Self::group_of(n) == self.groups[0] { 0 } else { 1 };
        if who == 0 { 0 } else { 1 }
    }
    fn tray_slot(side: usize, i: usize) -> V2 { let r = TRAYS[side]; v2(r.cx(), r.end_y() - 12.0 - i as f32 * TRAY_STEP) }
    fn update_trays(&mut self, dt: f32) {
        let mut counts = [0usize; 2];
        let mut alive = [false; 16];
        for i in 0..self.potted_log.len() {
            let n = self.potted_log[i];
            let b = self.ball(n);
            if b.on_table || b.sinking() { continue; }
            let side = self.owner_of(n);
            let slot = Self::tray_slot(side, counts[side].min(8));
            counts[side] += 1;
            alive[n as usize] = true;
            let r = TRAYS[side];
            let cur = match self.tray_pos[n as usize] { Some((p, s)) if s == side => p, _ => { self.prev[n as usize] = None; v2(r.cx(), r.y + 10.0) } };
            self.tray_pos[n as usize] = Some((cur.move_toward(slot, 260.0 * dt), side));
        }
        for n in 0..16 { if !alive[n] { self.tray_pos[n] = None; } }
    }

    /// Posição de desenho (lógica) e "afundamento" (0..1) de cada bola visível.
    fn ball_draw_pos(&self, b: &Ball) -> Option<(V2, f32)> {
        if b.num == 0 && self.state == St::Hand { return Some((F + self.hand_pos, -1.0)); }
        if b.on_table { return Some((F + b.pos, -1.0)); }
        if b.sinking() { let p = b.sink_from.lerp(b.sink_to, (b.sink_t * 1.6).min(1.0)); return Some((F + p, b.sink_t)); }
        if let Some((p, _)) = self.tray_pos[b.num as usize] { return Some((p, -1.0)); }
        None
    }
    fn update_rolls(&mut self) {
        for i in 0..self.balls.len() {
            let n = self.balls[i].num as usize;
            match self.ball_draw_pos(&self.balls[i]) {
                Some((p, _)) => {
                    if let Some(q) = self.prev[n] { self.rots[n].roll(p - q, R); }
                    self.prev[n] = Some(p);
                }
                None => self.prev[n] = None,
            }
        }
    }

    // ───────────────────────── entrada ─────────────────────────
    fn clamp_hand(&self, p: V2) -> V2 {
        let maxx = if self.is_break { physics::HEAD_X } else { W - R - 1.0 };
        v2(p.x.clamp(R + 1.0, maxx), p.y.clamp(R + 1.0, H - R - 1.0))
    }
    fn hand_valid(&self) -> bool { physics::valid_spot(&self.balls, self.hand_pos, self.is_break) }
    fn place_cue(&mut self, ctx: &mut Ctx) {
        if !self.hand_valid() { ctx.sfx(Sfx::Foul, 0.3); return; }
        let hp = self.hand_pos;
        let c = self.cue_mut();
        c.pos = hp; c.vel = V2::ZERO; c.on_table = true; c.sink_t = -1.0;
        self.prev[0] = Some(F + hp);
        self.ball_in_hand = false;
        self.state = St::Aim;
        ctx.sfx(Sfx::UiSelect, 0.7);
    }
    fn rotate_aim(&mut self, ctx: &mut Ctx, a: f32) {
        self.aim_dir = self.aim_dir.rot(a).norm();
        self.ratchet_acc += a.abs();
        if self.ratchet_acc >= rad(0.5) { self.ratchet_acc = fmod(self.ratchet_acc, rad(0.5)); ctx.sfx(Sfx::Ratchet, 0.36); }
        self.wheel_off += a * 60.0;
        self.aim_lock = true;
        self.lock_accum = 0.0;
    }
    fn over_table(p: V2) -> bool { rect(F.x - 34.0, F.y - 34.0, W + 68.0, H + 68.0).has(p) }
    fn set_aim_to(&mut self, p: V2) { let d = p - (F + self.cue().pos); if d.len() > 2.0 { self.aim_dir = d.norm(); } }

    pub fn on_motion(&mut self, ctx: &mut Ctx, p: V2, rel: f32) {
        self.mouse = p;
        self.hover_top = art::top_button_at(ctx.lay.view(), p);
        if self.paused {
            for i in 0..self.pause_items(ctx).len() { if Self::pause_rect(i).has(p) { self.pause_sel = i; } }
            return;
        }
        if self.state == St::Over { for i in 0..2 { if Self::over_rect(i).has(p) { self.over_sel = i; } } return; }
        if !self.is_human(self.current) { return; }
        match self.state {
            St::Aim => {
                if self.wheel_drag {
                    let dy = p.y - self.wheel_last_y;
                    self.wheel_last_y = p.y;
                    let k = lerp(WHEEL_FINE, WHEEL_FAST, (dy.abs() / 14.0).clamp(0.0, 1.0));
                    self.rotate_aim(ctx, dy * k);
                } else if self.pbar_drag {
                    self.power = ((p.y - self.pbar_start) / Self::pb_travel()).clamp(0.0, 1.0);
                } else if self.dragging {
                    self.power = ((p - self.drag_start).dot(-self.aim_dir) / 170.0).clamp(0.0, 1.0);
                } else if Self::over_table(p) && !self.kb_charging {
                    if self.aim_lock { self.lock_accum += rel; if self.lock_accum > 60.0 { self.aim_lock = false; } } else { self.set_aim_to(p); }
                }
            }
            St::Hand => { self.hand_pos = self.clamp_hand(p - F); }
            _ => {}
        }
    }

    /// `true` = pediu para voltar ao menu.
    pub fn on_down(&mut self, ctx: &mut Ctx, p: V2) -> bool {
        self.mouse = p;
        if let Some(id) = art::top_button_at(ctx.lay.view(), p) {
            if !ctx.handle_top_button(id) {
                if id == "back" && self.state == St::Over { return true; }
                if id == "settings" { ctx.sfx(Sfx::UiSelect, 1.0); ctx.goto(crate::app::SceneId::Options); return false; }
                self.toggle_pause(ctx);
            }
            return false;
        }
        if self.paused {
            for i in 0..self.pause_items(ctx).len() { if Self::pause_rect(i).has(p) { self.pause_sel = i; return self.pause_activate(ctx); } }
            return false;
        }
        if self.state == St::Over {
            for i in 0..2 { if Self::over_rect(i).has(p) { self.over_sel = i; return self.over_activate(ctx); } }
            return false;
        }
        for i in 0..self.hint_rects.len() {
            let (key, r) = self.hint_rects[i];
            if r.has(p) {
                match key { "undo" => self.undo(ctx), "reaim" => self.reaim(ctx), "new" => self.rerack_all(ctx), _ => {} }
                self.wait_release = true;
                return false;
            }
        }
        if !self.is_human(self.current) { return false; }
        if self.state == St::Aim {
            if WHEEL.grow(8.0).has(p) {
                if p.y < WHEEL.y + 26.0 { self.wheel_arrow = -1; self.arrow_t = 0.0; self.rotate_aim(ctx, -rad(ARROW_STEP)); }
                else if p.y > WHEEL.end_y() - 26.0 { self.wheel_arrow = 1; self.arrow_t = 0.0; self.rotate_aim(ctx, rad(ARROW_STEP)); }
                else { self.wheel_drag = true; self.wheel_last_y = p.y; }
                ctx.sfx(Sfx::Ratchet, 0.42);
                return false;
            }
            if POWER_BAR.grow(12.0).has(p) { self.pbar_drag = true; self.pbar_start = p.y; self.power = 0.0; return false; }
        }
        if self.state == St::Hand {
            self.hand_pos = self.clamp_hand(p - F);
            self.place_cue(ctx);
            self.wait_release = true;
        } else if self.state == St::Aim && Self::over_table(p) {
            self.aim_lock = false;
            self.set_aim_to(p);
            self.dragging = true;
            self.drag_start = p;
            self.power = 0.0;
        }
        false
    }

    pub fn on_up(&mut self, ctx: &mut Ctx, _p: V2) {
        if self.wait_release { self.wait_release = false; return; }
        if self.wheel_arrow != 0 { self.wheel_arrow = 0; return; }
        if self.wheel_drag { self.wheel_drag = false; return; }
        if self.pbar_drag {
            self.pbar_drag = false;
            if self.power > 0.03 && self.state == St::Aim { let (d, pw) = (self.aim_dir, self.power); self.shoot(ctx, d, pw); } else { self.power = 0.0; }
            return;
        }
        if self.dragging {
            self.dragging = false;
            if self.power > 0.03 && self.state == St::Aim { let (d, pw) = (self.aim_dir, self.power); self.shoot(ctx, d, pw); } else { self.power = 0.0; }
        }
    }

    /// Roda do mouse: 0,1° sobre a roda GIRAR, 0,25° no resto.
    pub fn on_wheel(&mut self, ctx: &mut Ctx, p: V2, dir: i32) {
        if self.state == St::Aim && self.is_human(self.current) && !self.paused {
            let notch = rad(if WHEEL.grow(10.0).has(p) { 0.1 } else { 0.25 });
            self.rotate_aim(ctx, notch * dir as f32);
        }
    }

    /// `true` = pediu para voltar ao menu.
    pub fn on_key(&mut self, ctx: &mut Ctx, k: Key, pressed: bool) -> bool {
        if !pressed {
            if k == Key::Space && self.kb_charging {
                self.kb_charging = false;
                if self.power > 0.03 && self.state == St::Aim { let (d, pw) = (self.aim_dir, self.power); self.shoot(ctx, d, pw); }
                self.power = 0.0;
            }
            return false;
        }
        if k == Key::Esc { if self.state == St::Over { return true; } self.toggle_pause(ctx); return false; }
        if self.paused {
            let n = self.pause_items(ctx).len();
            match k {
                Key::Up | Key::Ch('W') => { self.pause_sel = (self.pause_sel + n - 1) % n; ctx.sfx(Sfx::UiMove, 1.0); }
                Key::Down | Key::Ch('S') => { self.pause_sel = (self.pause_sel + 1) % n; ctx.sfx(Sfx::UiMove, 1.0); }
                Key::Enter | Key::Space => return self.pause_activate(ctx),
                _ => {}
            }
            return false;
        }
        if self.state == St::Over {
            match k {
                Key::Up | Key::Down | Key::Ch('W') | Key::Ch('S') => { self.over_sel = 1 - self.over_sel; ctx.sfx(Sfx::UiMove, 1.0); }
                Key::Enter | Key::Space => return self.over_activate(ctx),
                _ => {}
            }
            return false;
        }
        match k {
            Key::Ch('U') => self.undo(ctx),
            Key::Ch('R') => self.reaim(ctx),
            Key::Ch('N') => if self.mode == Mode::Practice { self.rerack_all(ctx) },
            Key::Space => {
                if self.state == St::Aim && self.is_human(self.current) { self.kb_charging = true; self.kb_t = 0.0; }
                else if self.state == St::Hand && self.is_human(self.current) { self.place_cue(ctx); }
            }
            Key::Enter => if self.state == St::Hand && self.is_human(self.current) { self.place_cue(ctx) },
            _ => {}
        }
        false
    }

    fn rerack_all(&mut self, ctx: &mut Ctx) { self.cue_mut().on_table = false; self.rerack_practice(ctx); self.toast("NOVA MESA", GOLD); }

    fn pause_items(&self, ctx: &Ctx) -> Vec<String> {
        vec!["CONTINUAR".into(), "REINICIAR".into(), format!("GUIA: {}", GUIDE_NAMES[ctx.set.guide_mode]), format!("MÚSICA: {}", if ctx.set.music_on { "SIM" } else { "NÃO" }), "MENU PRINCIPAL".into()]
    }
    fn pause_rect(i: usize) -> Rect { rect(330.0, 226.0 + i as f32 * 30.0 - 8.0, 300.0, 28.0) }
    fn over_rect(i: usize) -> Rect { rect(330.0, 330.0 + i as f32 * 32.0 - 8.0, 300.0, 30.0) }
    fn toggle_pause(&mut self, ctx: &mut Ctx) {
        self.paused = !self.paused;
        self.pause_sel = 0;
        self.dragging = false; self.wheel_drag = false; self.wheel_arrow = 0; self.pbar_drag = false; self.kb_charging = false;
        if self.state != St::Ai { self.power = 0.0; }
        ctx.sfx(if self.paused { Sfx::UiSelect } else { Sfx::UiBack }, 1.0);
    }
    fn pause_activate(&mut self, ctx: &mut Ctx) -> bool {
        ctx.sfx(Sfx::UiSelect, 1.0);
        match self.pause_sel {
            0 => self.paused = false,
            1 => { self.paused = false; self.new_game(ctx); }
            2 => { ctx.set.guide_mode = (ctx.set.guide_mode + 1) % 3; ctx.save(); }
            3 => ctx.toggle_music(),
            _ => return true,
        }
        false
    }
    fn over_activate(&mut self, ctx: &mut Ctx) -> bool {
        ctx.sfx(Sfx::UiSelect, 1.0);
        if self.over_sel == 0 { self.new_game(ctx); false } else { true }
    }

    fn is_legal_target(&self, n: u8) -> bool {
        if self.mode == Mode::Practice { return true; }
        let g = self.groups[self.current];
        if g == -1 { return n != 8 || self.is_break; }
        if self.cleared(self.current) { return n == 8; }
        n != 8 && Self::group_of(n) == g
    }

    // ───────────────────────── desenho ─────────────────────────
    /// Camada fixa: fundo, sombra da mesa, calhas e a mesa.
    pub fn draw_static(cv: &mut Canvas, mode: Mode, table: usize) {
        for side in 0..2 {
            if mode == Mode::Practice && side == 1 { continue; }
            let r = TRAYS[side];
            cv.rrect(r.grow(3.0), 10.0, 0x2a2a2e, 1.0);
            cv.rrect(r, 8.0, 0x0b0b0c, 1.0);
            cv.rrect(rect(r.x + 3.0, r.y + 3.0, r.w - 6.0, 3.0), 2.0, 0xffffff, 0.05);
            for i in 0..8 { let c = Self::tray_slot(side, i); cv.circle(c + v2(0.0, 0.5), 8.5, 0xffffff, 0.025); }
        }
        crate::table::draw(cv, F, &crate::skins::TABLES[table]);
    }

    pub fn draw(&mut self, cv: &mut Canvas, ctx: &Ctx) {
        self.status_msg.clear();
        let bsk = &BALLS[ctx.set.ball_skin];
        let s = cv.s;
        // sombras das bolas nas calhas
        for n in 0..16 { if let Some((p, _)) = self.tray_pos[n] { let q = cv.to_p(p); ball3d::shadow(cv, q, R * s, 0.8); } }
        self.draw_tray_labels(cv);
        if self.state == St::Hand && self.is_human(self.current) && self.is_break {
            cv.rect(F.x, F.y, physics::HEAD_X, H, 0xffffff, 0.018 + 0.01 * sin(self.t * 4.0));
            cv.rect(F.x + physics::HEAD_X, F.y, 1.0, H, 0xffffff, 0.12);
        }
        // bola do adversário (ou a 8 antes da hora) fica vermelha
        let mut bad: i32 = -1;
        if self.state == St::Aim && self.is_human(self.current) && self.cue().on_table {
            let hit = physics::cast(self.cue().pos, self.aim_dir, &self.balls, 0);
            if let Some(n) = hit.ball { if !self.is_legal_target(n) { bad = n as i32; } }
        }
        let hl_amt = 0.78 + 0.18 * sin(self.t * 9.0);
        let list: Vec<(u8, V2, f32)> = self.balls.iter().filter_map(|b| self.ball_draw_pos(b).map(|(p, k)| (b.num, p, k))).collect();
        for &(_, p, k) in &list { if k < 0.0 { let q = cv.to_p(p); ball3d::shadow(cv, q, R * s, 1.0); } }
        for &(n, p, k) in &list {
            let q = cv.to_p(p);
            let (r, a, dark) = if k >= 0.0 { (R * s * (1.0 - 0.35 * k), 1.0 - k * 0.6, k * 0.8) } else { (R * s, 1.0, 0.0) };
            let hl = if n as i32 == bad { hl_amt } else { 0.0 };
            let a = if n == 0 && self.state == St::Hand && !self.hand_valid() && self.is_human(self.current) { a * 0.55 } else { a };
            ball3d::draw(cv, q, r, &self.rots[n as usize], n, bsk, hl, a, dark);
        }
        self.draw_cue(cv, ctx);
        self.draw_hand(cv);
        self.draw_aim(cv, ctx);
        self.draw_power(cv);
        self.draw_wheel(cv);
        self.draw_strip(cv, ctx);
        self.draw_left_buttons(cv);
        self.draw_status(cv);
        self.draw_toast(cv);
        art::draw_top_buttons(cv, ctx.lay.view(), self.hover_top, ctx.set.music_on, ctx.set.fullscreen);
        if self.paused { self.draw_pause(cv, ctx); } else if self.state == St::Over { self.draw_over(cv, ctx); }
    }

    fn draw_cue(&self, cv: &mut Canvas, ctx: &Ctx) {
        let sk = &CUES[ctx.set.cue_skin];
        let s = cv.s;
        let (tip, dir) = if self.state == St::Moving && self.strike_t < 0.3 {
            let fw = (self.strike_t / 0.06).clamp(0.0, 1.0);
            let pull = lerp(6.0 + self.strike_power * 42.0, -3.0, fw);
            (self.strike_origin - self.strike_dir * (R + 3.0 + pull), self.strike_dir)
        } else if (self.state == St::Aim && self.is_human(self.current) || self.state == St::Ai) && self.cue().on_table && !self.paused {
            let pull = 6.0 + self.power * 42.0 + if self.power == 0.0 { sin(self.t * 3.0) } else { 0.0 };
            (self.cue().pos - self.aim_dir * (R + 3.0 + pull), self.aim_dir)
        } else { return };
        // a sombra do taco só cai na mesa (fora dela o chão está longe)
        let p = cv.to_p(F + tip);
        let old = cv.clip;
        cv.set_clip_logical(rect(F.x - 34.0, F.y - 34.0, W + 68.0, H + 68.0));
        cue3d::draw_shadow(cv, p, dir, CUE_LEN * s, 1.7 * s, 3.9 * s, 1.0);
        cv.clip = old;
        cue3d::draw(cv, p, dir, CUE_LEN * s, 1.7 * s, 3.9 * s, sk, 1.0, false, 0.0, 0.0);
    }

    fn draw_hand(&mut self, cv: &mut Canvas) {
        if self.state != St::Hand { return; }
        let ok = self.hand_valid() || !self.is_human(self.current);
        cv.ring(F + self.hand_pos, R + 3.0, if ok { 0xffffff } else { 0xff4a4a }, 1.0, 10, 1.0);
        if self.is_human(self.current) {
            self.status_msg = if ok { "BOLA NA MÃO — TOQUE PARA POSICIONAR".into() } else { "BOLA NA MÃO — LUGAR OCUPADO".into() };
            self.status_col = if ok { 0xffffff } else { 0xff6a5a };
        } else {
            self.status_msg = format!("{} ESTÁ POSICIONANDO A BRANCA", self.name(self.current));
            self.status_col = 0x9ad0ff;
        }
    }

    fn dot(cv: &mut Canvas, p: V2, sz: f32, c: u32, a: f32) { cv.rect(p.x - sz * 0.5, p.y - sz * 0.5, sz, sz, c, a); }

    fn draw_aim(&mut self, cv: &mut Canvas, ctx: &Ctx) {
        let vis = (self.state == St::Aim && self.is_human(self.current)) || self.state == St::Ai;
        if self.state == St::Moving && self.strike_t < 0.35 { return; }
        if !vis || !self.cue().on_table || self.paused { return; }
        let o = F + self.cue().pos;
        let hit = physics::cast(self.cue().pos, self.aim_dir, &self.balls, 0);
        let (dist, gp) = (hit.t, hit.point);
        let gm = if self.state == St::Ai { 1 } else { ctx.set.guide_mode };
        let mut bad = false;
        if let Some(n) = hit.ball {
            if self.state == St::Aim && self.is_human(self.current) && !self.is_legal_target(n) {
                bad = true;
                let pulse = 0.5 + 0.5 * sin(self.t * 9.0);
                let bp = F + self.ball(n).pos;
                cv.ring(bp, R + 2.5 + pulse, 0xff4033, 0.9, 0, 1.0);
                cv.ring(bp, R + 4.5 + pulse * 1.5, 0xff4033, 0.35, 0, 1.0);
                self.status_msg = if n != 8 { "BOLA DO ADVERSÁRIO — MIRE EM OUTRA BOLA".into() } else { "AINDA NÃO É A VEZ DA 8".into() };
                self.status_col = 0xff6a5a;
            }
        }
        if gm == 2 { return; }
        let maxlen = if gm == 0 { dist } else { dist.min(150.0) };
        let mut dd = R + 6.0;
        while dd < maxlen - R {
            let p = o + self.aim_dir * dd;
            let alpha = if gm == 0 { 0.85 } else { (1.0 - dd / 150.0).clamp(0.1, 0.85) };
            Self::dot(cv, p, 1.5, if bad { 0xff8c80 } else { 0xffffff }, alpha);
            dd += 6.0;
        }
        if gm == 0 || dist <= 150.0 {
            let gc = F + gp;
            let xc = if bad { 0xff4d40 } else { 0xffffff };
            cv.ring(gc, R, xc, 0.9, 8, 1.0);
            for v in [v2(1.0, 0.0), v2(-1.0, 0.0), v2(0.0, 1.0), v2(0.0, -1.0)] { cv.line(gc + v * (R + 1.5), gc + v * (R + 5.0), 1.0, xc, 0.9); }
            Self::dot(cv, gc, 1.0, xc, 0.9);
            if gm == 0 {
                if let Some(n) = hit.ball {
                    let tb = self.ball(n).pos;
                    let nn = (tb - gp).norm();
                    let cosv = self.aim_dir.dot(nn).abs();
                    let ln = 24.0 + 60.0 * cosv;
                    let legal = self.is_legal_target(n);
                    let (lc, la) = if legal { (0xffffff, 0.55) } else { (0xff594d, 0.75) };
                    let mut d2 = 0.0;
                    while d2 < ln { Self::dot(cv, F + tb + nn * (R + 4.0 + d2), 1.5, lc, la); d2 += 6.0; }
                    let tang = self.aim_dir - nn * self.aim_dir.dot(nn);
                    if tang.len() > 0.05 {
                        let tang = tang.norm();
                        let mut d3 = 6.0;
                        while d3 < 34.0 * (1.0 - cosv) + 6.0 { Self::dot(cv, gc + tang * d3, 1.0, 0xffffff, 0.4); d3 += 5.0; }
                    }
                }
            }
        }
    }

    fn pb_track() -> Rect { rect(POWER_BAR.x + 9.0, POWER_BAR.y + 10.0, POWER_BAR.w - 18.0, POWER_BAR.h - 20.0) }
    fn pb_travel() -> f32 { Self::pb_track().h - HANDLE_H }
    fn power_color(k: f32) -> u32 { if k < 0.5 { mix(0x4ad66a, 0xf0d040, k * 2.0) } else { mix(0xf0d040, 0xff4a3a, (k - 0.5) * 2.0) } }

    fn draw_power(&self, cv: &mut Canvas) {
        let can = self.state == St::Aim && self.is_human(self.current);
        let hov = POWER_BAR.grow(12.0).has(self.mouse) && can;
        let border = if self.pbar_drag { GOLD } else if hov { 0xffffff } else { 0x3c3c40 };
        cv.panel(POWER_BAR, border, 0x141416, 8.0);
        let tr = Self::pb_track();
        cv.rrect(tr, 5.0, 0x0b0b0c, 1.0);
        let travel = Self::pb_travel();
        for i in 0..11 {
            let y = tr.y + HANDLE_H * 0.5 + travel * i as f32 / 10.0;
            let w = if i % 5 == 0 { 6.0 } else { 3.0 };
            cv.rect(POWER_BAR.x + 2.0, y - 0.5, w, 1.0, 0x4a4a50, 1.0);
            cv.rect(POWER_BAR.end_x() - 2.0 - w, y - 0.5, w, 1.0, 0x4a4a50, 1.0);
        }
        let hy = tr.y + self.power * travel;
        let mut y2 = tr.y + 2.0;
        while y2 < hy + HANDLE_H * 0.5 {
            let k = ((y2 - tr.y) / travel).clamp(0.0, 1.0);
            cv.rect(tr.x + 3.0, y2, tr.w - 6.0, 3.0, Self::power_color(k), 1.0);
            y2 += 4.0;
        }
        let hr = rect(POWER_BAR.x + 4.0, hy, POWER_BAR.w - 8.0, HANDLE_H);
        let mut hc = if self.pbar_drag || hov { GOLD } else { 0xc8c8cc };
        if !can && !self.pbar_drag { hc = 0x5a5a60; }
        cv.rrect(rect(hr.x, hr.y + 2.0, hr.w, hr.h), 6.0, 0, 0.5);
        cv.rrect(hr, 6.0, hc, 1.0);
        cv.rrect(rect(hr.x + 2.0, hr.y + 2.0, hr.w - 4.0, 3.0), 2.0, lighten(hc, 0.35), 1.0);
        for i in 0..3 { cv.rect(hr.x + 9.0, hr.y + 9.0 + i as f32 * 4.0, hr.w - 18.0, 2.0, darken(hc, 0.45), 1.0); }
        font::draw(cv, "FORÇA", POWER_BAR.cx() + 1.0, POWER_BAR.end_y() + 8.0, 1.0, 0x8a8a90, 1.0, 1, None);
        if self.power > 0.0 {
            font::draw(cv, &format!("{}%", round(self.power * 100.0) as i32), POWER_BAR.cx() + 1.0, POWER_BAR.y - 16.0, 2.0, Self::power_color(self.power), 1.0, 1, None);
        } else if can {
            let bob = round(sin(self.t * 5.0) * 2.0);
            font::draw(cv, "PUXE ↓", POWER_BAR.cx() + 1.0, POWER_BAR.y - 14.0 + bob, 1.0, 0xb0b0b6, 1.0, 1, None);
        }
        if self.pbar_drag && self.power <= 0.03 {
            font::draw(cv, "SOLTE NO TOPO", POWER_BAR.cx() + 1.0, POWER_BAR.end_y() + 20.0, 1.0, 0x6c6c72, 1.0, 1, None);
            font::draw(cv, "PARA CANCELAR", POWER_BAR.cx() + 1.0, POWER_BAR.end_y() + 30.0, 1.0, 0x6c6c72, 1.0, 1, None);
        }
    }

    fn strip_rect(view: Rect) -> Rect { rect(480.0 - STRIP_W * 0.5, view.y.max(-30.0) + 14.0, STRIP_W, 34.0) }

    fn draw_ball_row(&self, cv: &mut Canvas, ctx: &Ctx, nums: &[u8], pos: V2, per_row: usize, step: f32, size: f32) {
        let bsk = &BALLS[ctx.set.ball_skin];
        for (i, &n) in nums.iter().enumerate() {
            let on = self.ball(n).on_table;
            let p = pos + v2((i % per_row) as f32 * step, (i / per_row) as f32 * (step + 4.0));
            let q = cv.to_p(p);
            ball3d::draw(cv, q, size * 0.5 * cv.s, &crate::app::SHOWCASE, n, bsk, 0.0, if on { 1.0 } else { 0.18 }, 0.0);
        }
    }

    fn draw_strip(&self, cv: &mut Canvas, ctx: &Ctx) {
        let sr = Self::strip_rect(ctx.lay.view());
        cv.panel(sr, 0x3c3c40, 0x141416, 7.0);
        let (x0, y0) = (sr.x, sr.y);
        let sep = 0x2c2c30;
        art::draw_logo(cv, v2(x0 + 10.0, y0 + 7.0), 3.0, self.t, 0.0, 0.0, 0.0);
        cv.rect(x0 + 108.0, y0 + 6.0, 2.0, 22.0, sep, 1.0);
        let (mode_txt, sub) = match self.mode { Mode::Ai => ("VS IA", DIFF_NAMES[self.diff]), Mode::Pvp => ("2 JOGADORES", "LOCAL"), Mode::Practice => ("TREINO", "LIVRE") };
        font::draw(cv, mode_txt, x0 + 116.0, y0 + 7.0, 1.0, 0x8a8a90, 1.0, 0, None);
        font::draw(cv, sub, x0 + 116.0, y0 + 19.0, 1.0, 0xffffff, 1.0, 0, None);
        cv.rect(x0 + 190.0, y0 + 6.0, 2.0, 22.0, sep, 1.0);
        let turn: String = if self.state == St::Over { "FIM DE JOGO".into() } else {
            match self.mode { Mode::Ai => if self.current == 0 { "SUA VEZ".into() } else { "IA JOGANDO".into() }, Mode::Pvp => format!("VEZ DO J{}", self.current + 1), Mode::Practice => "SUA VEZ".into() }
        };
        let tc = if self.state != St::Over { GOLD } else { 0x8a8a90 };
        cv.rect(x0 + 198.0, y0 + 14.0, 6.0, 6.0, if fmod(self.t, 1.0) < 0.7 || self.state == St::Over { tc } else { 0x5a4a20 }, 1.0);
        let tsc = if font::width(&turn, 2.0) <= 112.0 { 2.0 } else { 1.0 };
        font::draw(cv, &turn, x0 + 210.0, y0 + if tsc == 2.0 { 10.0 } else { 14.0 }, tsc, 0xffffff, 1.0, 0, None);
        cv.rect(x0 + 326.0, y0 + 6.0, 2.0, 22.0, sep, 1.0);
        if self.mode == Mode::Practice {
            let left = self.balls.iter().filter(|b| b.on_table && b.num != 0).count();
            font::draw(cv, &format!("ENCAÇAPADAS {} / 15", 15 - left), x0 + 338.0, y0 + 5.0, 1.0, 0xb0b0b6, 1.0, 0, None);
            let nums: Vec<u8> = (1..16).collect();
            self.draw_ball_row(cv, ctx, &nums, v2(x0 + 343.0, y0 + 24.0), 15, 10.0, 9.0);
        } else {
            for p in 0..2 {
                let bx = x0 + 334.0 + p as f32 * 132.0;
                let g = self.groups[p];
                let active = p == self.current && self.state != St::Over;
                let nm = if self.mode == Mode::Ai { self.name(p) } else { format!("J{}", p + 1) };
                if active { font::draw(cv, "▶", bx, y0 + 5.0, 1.0, GOLD, 1.0, 0, None); }
                let label = if g == -1 { nm } else { format!("{} • {}", nm, Self::group_name(g)) };
                font::draw(cv, &label, bx + 9.0, y0 + 5.0, 1.0, if active { 0xffffff } else { 0x7a7a80 }, 1.0, 0, None);
                if g == -1 { font::draw(cv, "MESA ABERTA", bx + 9.0, y0 + 20.0, 1.0, 0x55555a, 1.0, 0, None); }
                else {
                    let nums: Vec<u8> = if g == 0 { (1..8).collect() } else { (9..16).collect() };
                    self.draw_ball_row(cv, ctx, &nums, v2(bx + 15.0, y0 + 24.0), 7, 13.0, 11.0);
                }
            }
        }
    }

    fn left_ids(&self) -> &'static [&'static str] { if self.mode == Mode::Practice { &["new", "reaim"] } else { &["undo", "reaim"] } }
    fn left_rect(view: Rect, i: usize) -> Rect { rect(view.x + 16.0 + i as f32 * 42.0, view.y + 14.0, 34.0, 34.0) }

    fn draw_left_buttons(&mut self, cv: &mut Canvas) {
        self.hint_rects.clear();
        let view = rect(-(cv.ox / cv.s), -(cv.oy / cv.s), cv.w as f32 / cv.s, cv.h as f32 / cv.s);
        let ids = self.left_ids();
        for (i, id) in ids.iter().enumerate() {
            let r = Self::left_rect(view, i);
            self.hint_rects.push((id, r));
            let hov = r.grow(2.0).has(self.mouse);
            let enabled = !(*id == "undo" && self.undo.is_none());
            cv.panel(r, if hov { 0xf0f0f0 } else { 0x3c3c40 }, 0x1a1a1c, 7.0);
            let ic = if hov { 0xffffff } else if enabled { 0xd8d8d8 } else { 0x55555a };
            art::draw_icon(cv, id, r.center() + v2(-1.0, -1.0), 2.0, ic);
            if hov {
                let tip = match *id { "undo" => "DESFAZER (U)", "reaim" => "MIRAR NA BOLA MAIS PRÓXIMA (R)", _ => "NOVA MESA (N)" };
                let tw = font::width(tip, 1.0);
                let tp = v2(r.x, r.end_y() + 6.0);
                cv.rrect(rect(tp.x, tp.y, tw + 10.0, 15.0), 4.0, 0, 0.85);
                font::draw(cv, tip, tp.x + 5.0, tp.y + 4.0, 1.0, 0xffffff, 1.0, 0, None);
            }
        }
    }

    fn draw_status(&self, cv: &mut Canvas) {
        if self.status_msg.is_empty() || self.state == St::Over || self.paused { return; }
        let w = font::width(&self.status_msg, 1.0);
        let y = F.y + H + 34.0 + 16.0;
        let r = rect(round(480.0 - w * 0.5 - 12.0), y, round(w + 24.0), 18.0);
        cv.rrect(r, 5.0, 0x0d0d0f, 0.92);
        cv.rrect(rect(r.x, r.y, 3.0, r.h), 1.0, self.status_col, 1.0);
        font::draw(cv, &self.status_msg, 480.0, y + 6.0, 1.0, self.status_col, 1.0, 1, None);
    }

    fn draw_wheel(&self, cv: &mut Canvas) {
        let hov = WHEEL.grow(6.0).has(self.mouse);
        let can = self.state == St::Aim && self.is_human(self.current);
        let border = if self.wheel_drag { GOLD } else if hov && can { 0xffffff } else { 0x3c3c40 };
        cv.panel(WHEEL, border, 0x141416, 8.0);
        let inner = rect(WHEEL.x + 8.0, WHEEL.y + 28.0, WHEEL.w - 16.0, WHEEL.h - 56.0);
        cv.rect_r(inner, 0x0b0b0c, 1.0);
        let cy = inner.cy();
        let half = inner.h * 0.5;
        let n = 36;
        for k in 0..n {
            let th = fposmod(self.wheel_off * 0.05 + k as f32 * PI / n as f32, PI) - PI * 0.5;
            let y = round(cy + sin(th) * (half - 2.0));
            let lum = cos(th);
            let mut c = mix(0x404045, 0xd9d9e0, lum * lum);
            if !can { c = darken(c, 0.5); }
            cv.rect(inner.x + 2.0, y, inner.w - 4.0, round(2.0 * lum).max(1.0), c, 1.0);
        }
        for i in 0..8 {
            let a = 0.5 * (1.0 - i as f32 / 8.0);
            cv.rect(inner.x, inner.y + i as f32 * 3.0, inner.w, 3.0, 0, a);
            cv.rect(inner.x, inner.end_y() - (i + 1) as f32 * 3.0, inner.w, 3.0, 0, a);
        }
        cv.rect(WHEEL.x + 1.0, cy - 3.0, 4.0, 6.0, GOLD, 1.0);
        cv.rect(WHEEL.end_x() - 5.0, cy - 3.0, 4.0, 6.0, GOLD, 1.0);
        let ac = if can { 0xffffff } else { 0x55555a };
        font::draw(cv, "↑", WHEEL.cx() + 1.0, WHEEL.y + 7.0, 2.0, if self.wheel_arrow == -1 { GOLD } else { ac }, 1.0, 1, None);
        font::draw(cv, "↓", WHEEL.cx() + 1.0, WHEEL.end_y() - 21.0, 2.0, if self.wheel_arrow == 1 { GOLD } else { ac }, 1.0, 1, None);
        font::draw(cv, "GIRAR", WHEEL.cx() + 1.0, WHEEL.end_y() + 8.0, 1.0, 0x8a8a90, 1.0, 1, None);
        let mut d = fposmod(deg(-self.aim_dir.angle()), 360.0);
        if d >= 359.95 || d.abs() < 0.05 { d = 0.0; }
        font::draw(cv, &format!("{:.1}", d), WHEEL.cx() + 1.0, WHEEL.y - 16.0, 2.0, if can { 0xffffff } else { 0x6c6c72 }, 1.0, 1, None);
    }

    fn draw_tray_labels(&self, cv: &mut Canvas) {
        for side in 0..2 {
            if self.mode == Mode::Practice && side == 1 { continue; }
            let r = TRAYS[side];
            let mut nm = self.name(side);
            if nm.chars().count() > 6 { nm = nm.chars().take(6).collect(); }
            font::draw(cv, &nm, r.cx() + 1.0, r.end_y() + 8.0, 1.0, 0x8a8a90, 1.0, 1, None);
        }
    }

    fn draw_toast(&self, cv: &mut Canvas) {
        if self.msg_t <= 0.0 || self.msg.is_empty() { return; }
        let a = (self.msg_t / 0.3).clamp(0.0, 1.0);
        let lines: Vec<&str> = self.msg.split('\n').collect();
        let w = lines.iter().map(|l| font::width(l, 2.0)).fold(0.0, f32::max);
        let h = lines.len() as f32 * 18.0 + 12.0;
        let cx = F.x + W * 0.5;
        let view_top = -(cv.oy / cv.s);
        let top_limit = view_top.max(-30.0) + 14.0 + 34.0 + 6.0;
        let ty = top_limit.max(F.y - 34.0 - 8.0 - h);
        let r = rect(round(cx - w * 0.5 - 18.0), round(ty), round(w + 36.0), h);
        cv.rrect(r, 8.0, 0, 0.72 * a);
        cv.rrect(rect(r.x, r.y, r.w, 3.0), 1.0, self.msg_col, a);
        for (i, l) in lines.iter().enumerate() {
            font::draw(cv, l, cx, r.y + 8.0 + i as f32 * 18.0, 2.0, if i == 0 { self.msg_col } else { 0xffffff }, a, 1, None);
        }
    }

    fn draw_pause(&self, cv: &mut Canvas, ctx: &Ctx) {
        cv.dim(0.62);
        let r = rect(300.0, 150.0, 360.0, 250.0);
        cv.panel(r, GOLD, 0x141416, 12.0);
        font::draw(cv, "PAUSA", 480.0, 172.0, 4.0, 0xffffff, 1.0, 1, Some((0x6e420a, 1.0)));
        for (i, it) in self.pause_items(ctx).iter().enumerate() {
            let on = i == self.pause_sel;
            if on { cv.rrect(Self::pause_rect(i), 6.0, 0x26262a, 1.0); }
            font::draw(cv, it, 480.0, 226.0 + i as f32 * 30.0, 2.0, if on { 0xffffff } else { 0x7a7a80 }, 1.0, 1, None);
        }
    }

    fn draw_over(&self, cv: &mut Canvas, ctx: &Ctx) {
        let a = (self.over_t / 0.4).clamp(0.0, 1.0);
        cv.dim(0.6 * a);
        let r = rect(260.0, 160.0, 440.0, 240.0);
        cv.panel(r, GOLD, 0x141416, 12.0);
        let (title, tc) = if self.mode == Mode::Ai {
            if self.winner == 0 { ("VOCÊ VENCEU!".to_string(), GOLD) } else { ("VOCÊ PERDEU".to_string(), 0xff6a5a) }
        } else { (format!("JOGADOR {} VENCEU!", self.winner + 1), GOLD) };
        let sc = if font::width(&title, 4.0) < 400.0 { 4.0 } else { 3.0 };
        font::draw(cv, &title, 480.0, 190.0, sc, tc, 1.0, 1, Some((0, 0.6)));
        font::draw(cv, &self.over_reason, 480.0, 246.0, 2.0, 0xd0d0d6, 1.0, 1, None);
        if self.mode == Mode::Ai {
            font::draw(cv, &format!("VITÓRIAS NO {}: {}", DIFF_NAMES[self.diff], ctx.set.wins[self.diff]), 480.0, 276.0, 1.0, 0x8a8a90, 1.0, 1, None);
        }
        if self.winner == 0 || self.mode == Mode::Pvp {
            for i in 0..6 {
                let ang = self.t * 1.5 + i as f32 * TAU / 6.0;
                art::draw_sparkle(cv, v2(480.0, 205.0) + v2(cos(ang) * 200.0, sin(ang) * 40.0), 6.0, self.t + i as f32, 0.6);
            }
        }
        let items = ["JOGAR NOVAMENTE", "MENU PRINCIPAL"];
        for i in 0..2 {
            let on = i == self.over_sel;
            if on { cv.rrect(Self::over_rect(i), 6.0, 0x26262a, 1.0); }
            font::draw(cv, items[i], 480.0, 330.0 + i as f32 * 32.0, 2.0, if on { 0xffffff } else { 0x7a7a80 }, 1.0, 1, None);
        }
    }
}
