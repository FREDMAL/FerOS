//! O aplicativo inteiro: abertura, menu, skins, opções e a partida, com as transições de tela (escurece e clareia,
//! como o `Global.goto`). A plataforma (o `.fer`) só entrega o tamanho da superfície, o ponteiro, as teclas e o
//! tempo; recebe de volta os pixels, os pedidos de som e os pedidos à janela (tela cheia, salvar, sair).
use crate::art::{self, GOLD};
use crate::ball3d::{self, Rot};
use crate::cue3d;
use crate::font;
use crate::game::{self, Game};
use crate::gfx::*;
use crate::math::*;
use crate::physics;
use crate::settings::{Settings, DIFF_NAMES, GUIDE_NAMES};
use crate::skins::{BALLS, CUES, TABLES};
use crate::sound::{self, SoundCmd, Sfx};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::vec;

/// Bola parada com o número para cima, lendo certo (vitrines e a faixa do topo).
pub const SHOWCASE: Rot = Rot([0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Ai, Pvp, Practice }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SceneId { Intro, Menu, Skins, Options, Play(Mode) }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key { Up, Down, Left, Right, Enter, Space, Esc, Tab, Shift, Ch(char), Other }

/// Código de tecla do FerOS (conjunto 1, com 0x100 nas estendidas) → tecla do jogo.
pub fn key_from_code(code: u16) -> Key {
    const ROW1: &[u8] = b"QWERTYUIOP";
    const ROW2: &[u8] = b"ASDFGHJKL";
    const ROW3: &[u8] = b"ZXCVBNM";
    match code {
        0x148 | 0x48 => Key::Up, 0x150 | 0x50 => Key::Down, 0x14B | 0x4B => Key::Left, 0x14D | 0x4D => Key::Right,
        0x1C | 0x11C => Key::Enter, 0x39 => Key::Space, 0x01 => Key::Esc, 0x0F => Key::Tab, 0x2A | 0x36 => Key::Shift,
        0x10..=0x19 => Key::Ch(ROW1[(code - 0x10) as usize] as char),
        0x1E..=0x26 => Key::Ch(ROW2[(code - 0x1E) as usize] as char),
        0x2C..=0x32 => Key::Ch(ROW3[(code - 0x2C) as usize] as char),
        _ => Key::Other,
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Held { pub up: bool, pub down: bool, pub left: bool, pub right: bool, pub shift: bool }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request { Fullscreen(bool), Save, Quit }

pub struct Ctx {
    pub set: Settings,
    pub lay: Layout,
    pub t: f32,
    pub rng: Rng,
    pub keys: Held,
    pub sounds: Vec<SoundCmd>,
    last_play: [f32; sound::COUNT],
    pub requests: Vec<Request>,
    pending: Option<SceneId>,
}

impl Ctx {
    /// Toca um efeito (volume dos efeitos já aplicado; o mesmo som não empilha em 18 ms se for baixo).
    pub fn sfx(&mut self, s: Sfx, gain: f32) {
        let vol = self.set.sfx_volume * gain;
        if vol <= 0.002 { return; }
        let i = s as usize;
        if self.t - self.last_play[i] < 0.018 && gain < 0.6 { return; }
        self.last_play[i] = self.t;
        if self.sounds.len() < 24 { self.sounds.push(SoundCmd::Play(s, vol.min(1.0))); }
    }
    pub fn save(&mut self) { if !self.requests.contains(&Request::Save) { self.requests.push(Request::Save); } }
    pub fn goto(&mut self, s: SceneId) { if self.pending.is_none() { self.pending = Some(s); } }
    pub fn toggle_music(&mut self) {
        self.set.music_on = !self.set.music_on;
        self.sounds.push(if self.set.music_on { SoundCmd::MusicOn(0.32) } else { SoundCmd::MusicOff });
        self.save();
    }
    pub fn toggle_fullscreen(&mut self) {
        self.set.fullscreen = !self.set.fullscreen;
        self.requests.push(Request::Fullscreen(self.set.fullscreen));
        self.save();
    }
    /// Botões comuns do canto superior direito (tela cheia e música). `true` = tratou.
    pub fn handle_top_button(&mut self, id: &str) -> bool {
        match id {
            "fullscreen" => { self.sfx(Sfx::UiSelect, 1.0); self.toggle_fullscreen(); true }
            "music" => { self.toggle_music(); self.sfx(Sfx::UiSelect, 1.0); true }
            _ => false,
        }
    }
}

// ───────────────────────────── abertura ─────────────────────────────
struct Block { target: V2, delay: f32, ctrl: V2 }
struct Part { p: V2, v: V2, life: f32, max: f32, c: u32, s: f32 }
struct Intro { t: f32, blocks: Vec<Block>, parts: Vec<Part>, origin: V2, center: V2, leaving: bool, burst: bool, land: bool, roll: bool, rot: Rot, prevx: f32 }
const I_BS: f32 = 12.0;
const T_ROLL_END: f32 = 1.1;
const T_BURST: f32 = 1.35;
const T_LANDED: f32 = 2.45;
const T_READY: f32 = 3.7;
const SUBTITLE: &str = "SINUCA EM PIXEL ART";

fn ease_out_cubic(x: f32) -> f32 { 1.0 - powf(1.0 - x, 3.0) }
fn ease_out_back(x: f32) -> f32 { let (c1, c3) = (1.70158, 2.70158); 1.0 + c3 * powf(x - 1.0, 3.0) + c1 * powf(x - 1.0, 2.0) }

impl Intro {
    fn new(ctx: &mut Ctx) -> Intro {
        let size = v2(art::LOGO_W, art::LOGO_H) * I_BS;
        let origin = (v2(480.0, 190.0) - size * 0.5).round();
        let blocks = art::logo_pixels().into_iter().map(|(x, y)| Block { target: origin + v2(x as f32, y as f32) * I_BS, delay: ctx.rng.randf() * 0.45 + x as f32 * 0.006, ctrl: v2(ctx.rng.range(-300.0, 300.0), ctx.rng.range(-240.0, 80.0)) }).collect();
        Intro { t: 0.0, blocks, parts: Vec::new(), origin, center: origin + size * 0.5, leaving: false, burst: false, land: false, roll: false, rot: SHOWCASE, prevx: -60.0 }
    }
    fn update(&mut self, ctx: &mut Ctx, dt: f32) {
        self.t += dt;
        if !self.roll && self.t > 0.05 { self.roll = true; ctx.sfx(Sfx::Roll, 0.6); }
        if !self.burst && self.t >= T_BURST {
            self.burst = true;
            ctx.sfx(Sfx::Burst, 0.9);
            for _ in 0..70 {
                let a = ctx.rng.randf() * TAU;
                let sp = ctx.rng.range(80.0, 420.0);
                let (life, g) = (ctx.rng.range(0.5, 1.1), ctx.rng.range(0.6, 0.9));
                let s = (ctx.rng.randi(3) + 2) as f32;
                self.parts.push(Part { p: self.center, v: v2(cos(a), sin(a)) * sp, life, max: 1.1, c: pack(255.0, g * 255.0, 64.0), s });
            }
        }
        if !self.land && self.t >= T_LANDED {
            self.land = true;
            ctx.sfx(Sfx::Sparkle, 0.9);
            for _ in 0..40 {
                let a = ctx.rng.randf() * TAU;
                let sp = ctx.rng.range(40.0, 200.0);
                let p = self.origin + v2(ctx.rng.randf() * 360.0, ctx.rng.randf() * 84.0);
                let life = ctx.rng.range(0.4, 1.0);
                self.parts.push(Part { p, v: v2(cos(a), sin(a) - 0.6) * sp, life, max: 1.0, c: 0xffd966, s: 2.0 });
            }
        }
        for p in self.parts.iter_mut() {
            p.life -= dt;
            p.v = p.v * (1.0 - 1.6 * dt) + v2(0.0, 260.0) * dt;
            p.p += p.v * dt;
        }
        self.parts.retain(|p| p.life > 0.0);
        // a bola 8 rola de verdade até o centro
        if self.t < T_BURST {
            let k = (self.t / T_ROLL_END).clamp(0.0, 1.0);
            let x = lerp(-60.0, self.center.x, ease_out_cubic(k));
            self.rot.roll(v2(x - self.prevx, 0.0), 25.5);
            self.prevx = x;
        }
    }
    fn press(&mut self, ctx: &mut Ctx) {
        if self.t < T_READY { self.burst = true; self.land = true; self.roll = true; self.parts.clear(); self.t = T_READY; }
        else if !self.leaving { self.leaving = true; ctx.sfx(Sfx::UiSelect, 1.0); ctx.goto(SceneId::Menu); }
    }
    fn draw(&self, cv: &mut Canvas, ctx: &Ctx) {
        let t = self.t;
        let view = ctx.lay.view();
        if t < T_BURST {
            let k = (t / T_ROLL_END).clamp(0.0, 1.0);
            let x = lerp(-60.0, self.center.x, ease_out_cubic(k));
            let mut size = 51.0;
            if t > T_ROLL_END {
                let w = (t - T_ROLL_END) / (T_BURST - T_ROLL_END);
                size = 51.0 + sin(w * PI * 6.0) * 4.0 * w + w * 10.0;
                cv.blob(self.center, 60.0 + w * 50.0, 0xffcc4d, 0.03 * w);
            }
            let c = v2(x, self.center.y);
            cv.blob(c, 70.0, 0xffd980, 0.05);
            for i in 0..6 { let tx = x - (i + 1) as f32 * 14.0 * (1.0 - k); cv.rect(round(tx), round(c.y + 20.0), 4.0, 2.0, 0xffffff, 0.12 - i as f32 * 0.02); }
            let q = cv.to_p(c);
            let r = size * 0.5 * cv.s;
            ball3d::shadow(cv, q + v2(3.0, 4.0) * cv.s, r, 1.0);
            ball3d::draw(cv, q, r, &self.rot, 8, &BALLS[ctx.set.ball_skin], 0.0, 1.0, 0.0);
        } else if t < T_LANDED + 0.05 {
            for b in &self.blocks {
                let local = ((t - T_BURST - b.delay) / 0.65).clamp(0.0, 1.0);
                if local <= 0.0 { continue; }
                let e = ease_out_cubic(local);
                let ctrl = self.center + b.ctrl;
                let p = self.center.lerp(ctrl, e).lerp(ctrl.lerp(b.target, e), e);
                let s = I_BS * (0.35 + 0.65 * ease_out_back(local));
                cv.rect(round(p.x), round(p.y), round(s), round(s), if local >= 1.0 { 0xfffaf0 } else { 0xffd973 }, 1.0);
            }
        } else {
            let k2 = ((t - T_LANDED) / 0.5).clamp(0.0, 1.0);
            art::draw_logo(cv, self.origin, I_BS, t, ease_out_cubic(k2), k2, k2);
            let ns = (((t - 2.9) / 0.035).clamp(0.0, SUBTITLE.len() as f32)) as usize;
            if ns > 0 { let sub: String = SUBTITLE.chars().take(ns).collect(); font::draw(cv, &sub, 480.0, self.origin.y + 84.0 + 52.0, 2.0, 0xb8b8be, 1.0, 1, None); }
        }
        for p in &self.parts { let a = (p.life / p.max).clamp(0.0, 1.0); cv.rect(round(p.p.x), round(p.p.y), p.s, p.s, p.c, a); }
        if t >= T_BURST && t < T_BURST + 0.3 { cv.rect_r(view, 0xfff2d9, 0.5 * (1.0 - (t - T_BURST) / 0.3)); }
        if t >= T_LANDED && t < T_LANDED + 0.4 { cv.rect_r(view, 0xffebb3, 0.35 * (1.0 - (t - T_LANDED) / 0.4)); }
        if t >= T_READY {
            if fmod(t - T_READY, 1.0) < 0.62 { font::draw(cv, "TOQUE OU PRESSIONE QUALQUER TECLA", 480.0, 380.0, 2.0, 0xffffff, 1.0, 1, Some((0, 0.6))); }
            font::draw(cv, "© 2026 GRID8", 480.0, 500.0, 1.0, 0x6c6c72, 1.0, 1, None);
        }
        if t < 0.5 { cv.rect_r(view, 0, 1.0 - t / 0.5); }
        art::draw_scanlines(cv, ctx.set.crt);
    }
}

// ───────────────────────────── menu ─────────────────────────────
const MAIN: [&str; 7] = ["JOGAR VS IA", "ONLINE (EM BREVE)", "2 JOGADORES", "TREINO LIVRE", "SKINS", "OPÇÕES", "SAIR"];
const DIFF: [&str; 4] = ["FÁCIL", "MÉDIO", "DIFÍCIL", "VOLTAR"];
const M_BS: f32 = 9.0;
const M_Y0: f32 = 156.0;
const M_SP: f32 = 22.0;
pub const MINI: Rect = rect(300.0, 318.0, 360.0, 160.0);

struct Menu { t: f32, sel: usize, diff: bool, hover_top: Option<&'static str>, logo: V2, rots: [Rot; 16], prev: [Option<V2>; 16], note_t: f32 }

/// Onde a mini mesa do menu fica: escala e origem do feltro (lógicas).
pub fn mini_fit(r: Rect) -> (f32, V2) {
    let k = (r.w / (physics::W + 68.0)).min(r.h / (physics::H + 68.0));
    let o = v2(r.cx() - physics::W * 0.5 * k, r.cy() - physics::H * 0.5 * k);
    (k, o)
}

impl Menu {
    fn new(ctx: &mut Ctx) -> Menu {
        let size = v2(art::LOGO_W, art::LOGO_H) * M_BS;
        let mut rots = [Rot::ID; 16];
        for r in rots.iter_mut() { *r = Rot::initial(&mut ctx.rng); }
        Menu { t: 0.0, sel: 0, diff: false, hover_top: None, logo: (v2(480.0, 74.0) - size * 0.5).round(), rots, prev: [None; 16], note_t: 0.0 }
    }
    fn items(&self) -> &'static [&'static str] { if self.diff { &DIFF } else { &MAIN } }
    /// Animação da mini mesa: a branca acerta a 8, que cai na caçapa, em loop (o `_update_mini` do Godot).
    fn mini_state(&self) -> (V2, Option<V2>, f32, Option<(V2, V2)>) {
        let cue0 = v2(170.0, 200.0);
        let eight0 = v2(430.0, 110.0);
        let pocket = physics::POCKETS[2];
        let u = (pocket - eight0).norm();
        let ghost = eight0 - u * 16.0;
        let cyc = fmod(self.t, 4.2);
        let aim = (ghost - cue0).norm();
        let (mut cue_p, mut eight_p, mut sink, mut cue_stick) = (cue0, Some(eight0), -1.0, None);
        if cyc < 1.4 {
            let pull = 6.0 + sin((cyc / 1.4).clamp(0.0, 1.0) * PI * 2.0) * 12.0 + 8.0;
            cue_stick = Some((cue0 - aim * (8.0 + 3.0 + pull), aim));
        } else if cyc < 1.8 {
            cue_p = cue0.lerp(ghost, (cyc - 1.4) / 0.4);
            if cyc < 1.5 { cue_stick = Some((cue0 - aim * 11.0, aim)); }
        } else {
            let k2 = ((cyc - 1.8) / 0.7).clamp(0.0, 1.0);
            let mut tang = v2(-u.y, u.x);
            if tang.dot(aim) < 0.0 { tang = -tang; }
            cue_p = ghost + tang * (70.0 * (1.0 - powf(1.0 - k2, 2.0)));
            let ep = eight0.lerp(pocket - u * 6.0, k2);
            eight_p = Some(ep);
            if k2 >= 1.0 { sink = ((cyc - 2.5) / 0.4).clamp(0.0, 1.0); if sink >= 1.0 { eight_p = None; } }
        }
        if cyc > 3.6 { cue_p = cue0; eight_p = Some(eight0); sink = -1.0; }
        (cue_p, eight_p, sink, cue_stick)
    }
    fn update(&mut self, _ctx: &mut Ctx, dt: f32) {
        self.t += dt;
        if self.note_t > 0.0 { self.note_t -= dt; }
        let (k, o) = mini_fit(MINI);
        let (cue_p, eight_p, _, _) = self.mini_state();
        for (n, p) in [(0usize, Some(cue_p)), (8, eight_p)] {
            match p {
                Some(p) => { let q = o + p * k; if let Some(pr) = self.prev[n] { if pr.dist(q) < 30.0 { self.rots[n].roll(q - pr, physics::R * k); } } self.prev[n] = Some(q); }
                None => self.prev[n] = None,
            }
        }
    }
    fn activate(&mut self, ctx: &mut Ctx) {
        ctx.sfx(Sfx::UiSelect, 1.0);
        if !self.diff {
            match self.sel {
                0 => { self.diff = true; self.sel = ctx.set.difficulty; }
                1 => { self.note_t = 2.4; }
                2 => ctx.goto(SceneId::Play(Mode::Pvp)),
                3 => ctx.goto(SceneId::Play(Mode::Practice)),
                4 => ctx.goto(SceneId::Skins),
                5 => ctx.goto(SceneId::Options),
                _ => ctx.requests.push(Request::Quit),
            }
        } else if self.sel == 3 { self.diff = false; self.sel = 0; }
        else { ctx.set.difficulty = self.sel; ctx.save(); ctx.goto(SceneId::Play(Mode::Ai)); }
    }
    fn back(&mut self, ctx: &mut Ctx) {
        ctx.sfx(Sfx::UiBack, 1.0);
        if self.diff { self.diff = false; self.sel = 0; } else { ctx.goto(SceneId::Intro); }
    }
    fn motion(&mut self, ctx: &mut Ctx, p: V2) {
        self.hover_top = art::top_button_at(ctx.lay.view(), p);
        for i in 0..self.items().len() { if art::menu_item_rect(i, 480.0, M_Y0, M_SP).has(p) && self.sel != i { self.sel = i; ctx.sfx(Sfx::UiMove, 0.6); } }
    }
    fn down(&mut self, ctx: &mut Ctx, p: V2) {
        if let Some(id) = art::top_button_at(ctx.lay.view(), p) {
            if ctx.handle_top_button(id) { return; }
            if id == "back" { self.back(ctx); } else if id == "settings" { ctx.sfx(Sfx::UiSelect, 1.0); ctx.goto(SceneId::Options); }
            return;
        }
        for i in 0..self.items().len() { if art::menu_item_rect(i, 480.0, M_Y0, M_SP).has(p) { self.sel = i; self.activate(ctx); return; } }
    }
    fn key(&mut self, ctx: &mut Ctx, k: Key) {
        let n = self.items().len();
        match k {
            Key::Up | Key::Ch('W') => { self.sel = (self.sel + n - 1) % n; ctx.sfx(Sfx::UiMove, 1.0); }
            Key::Down | Key::Ch('S') => { self.sel = (self.sel + 1) % n; ctx.sfx(Sfx::UiMove, 1.0); }
            Key::Enter | Key::Space => self.activate(ctx),
            Key::Esc => self.back(ctx),
            _ => {}
        }
    }
    fn draw(&self, cv: &mut Canvas, ctx: &Ctx) {
        let cyc = fmod(self.t, 3.2);
        let spark = 0.35 + 0.65 * if cyc < 0.7 { sin((cyc / 0.7).clamp(0.0, 1.0) * PI) } else { 0.0 };
        art::draw_logo(cv, self.logo, M_BS, self.t, 1.0, spark, 1.0);
        font::draw(cv, if self.diff { "ESCOLHA A DIFICULDADE" } else { "MENU PRINCIPAL" }, 480.0, M_Y0 - 26.0, 1.0, if self.diff { 0x9a9aa0 } else { 0x6c6c72 }, 1.0, 1, None);
        art::draw_menu_items(cv, self.items(), self.sel, 480.0, M_Y0, M_SP, self.t, 2.0, if self.diff { &[] } else { &[1] });
        // mini mesa: bolas e taco por cima da mesa pré-desenhada
        let (k, o) = mini_fit(MINI);
        let bsk = &BALLS[ctx.set.ball_skin];
        let s = cv.s;
        for &(n, p) in &[(1u8, v2(430.0, 210.0)), (9, v2(430.0, 227.0)), (3, v2(430.0, 261.0)), (12, v2(430.0, 210.0) + v2(0.0, 0.0)), (5, v2(466.0, 227.0))] {
            let pp = v2(430.0 + (n % 3) as f32 * 18.0, 210.0 + (n % 4) as f32 * 17.0);
            let _ = p;
            let q = cv.to_p(o + pp * k);
            ball3d::shadow(cv, q, physics::R * k * s, 1.0);
            ball3d::draw(cv, q, physics::R * k * s, &self.rots[n as usize], n, bsk, 0.0, 1.0, 0.0);
        }
        let (cue_p, eight_p, sink, stick) = self.mini_state();
        if let Some(ep) = eight_p {
            let q = cv.to_p(o + ep * k);
            let (r, a, dk) = if sink >= 0.0 { (physics::R * k * s * (1.0 - 0.35 * sink), 1.0 - sink * 0.6, sink * 0.8) } else { (physics::R * k * s, 1.0, 0.0) };
            if sink < 0.0 { ball3d::shadow(cv, q, r, 1.0); }
            ball3d::draw(cv, q, r, &self.rots[8], 8, bsk, 0.0, a, dk);
        }
        let q = cv.to_p(o + cue_p * k);
        ball3d::shadow(cv, q, physics::R * k * s, 1.0);
        ball3d::draw(cv, q, physics::R * k * s, &self.rots[0], 0, bsk, 0.0, 1.0, 0.0);
        if let Some((tip, dir)) = stick {
            cue3d::draw(cv, cv.to_p(o + tip * k), dir, 300.0 * k * s, 1.7 * k * s, 3.9 * k * s, &CUES[ctx.set.cue_skin], 1.0, true, 0.0, 0.0);
        }
        let w = &ctx.set.wins;
        font::draw(cv, &format!("VITÓRIAS VS IA  FÁCIL {}  •  MÉDIO {}  •  DIFÍCIL {}", w[0], w[1], w[2]), 480.0, 492.0, 1.0, 0x8a8a90, 1.0, 1, None);
        font::draw(cv, "© 2026 GRID8  /  ↑↓ ESCOLHER  ENTER CONFIRMAR  ESC VOLTAR", 480.0, 510.0, 1.0, 0x55555a, 1.0, 1, None);
        if self.note_t > 0.0 {
            let a = (self.note_t / 0.3).clamp(0.0, 1.0);
            let txt = "O MODO ONLINE CHEGA NUMA PRÓXIMA VERSÃO";
            let w = font::width(txt, 2.0);
            cv.rrect(rect(480.0 - w * 0.5 - 16.0, M_Y0 + M_SP - 8.0, w + 32.0, 28.0), 7.0, 0, 0.85 * a);
            font::draw(cv, txt, 480.0, M_Y0 + M_SP, 2.0, GOLD, a, 1, None);
        }
        art::draw_top_buttons(cv, ctx.lay.view(), self.hover_top, ctx.set.music_on, ctx.set.fullscreen);
        art::draw_scanlines(cv, ctx.set.crt);
    }
}

// ───────────────────────────── skins ─────────────────────────────
const TABS: [&str; 3] = ["MESA", "TACO", "BOLAS"];
const LIST: Rect = rect(40.0, 140.0, 280.0, 340.0);
const PREVIEW: Rect = rect(338.0, 92.0, 582.0, 388.0);
pub const VIEW3D: Rect = rect(346.0, 100.0, 566.0, 300.0);
const ROW_H: f32 = 38.0;

struct Skins { t: f32, tab: usize, hover_top: Option<&'static str>, hover_tab: i32, hover_row: i32, change_t: f32, rots: [Rot; 16] }

impl Skins {
    fn new(ctx: &mut Ctx) -> Skins {
        let mut rots = [SHOWCASE; 16];
        for (n, r) in rots.iter_mut().enumerate() { r.spin([0.0, 0.0, 1.0], ctx.rng.range(-0.3, 0.3) + n as f32 * 0.0); }
        Skins { t: 0.0, tab: 0, hover_top: None, hover_tab: -1, hover_row: -1, change_t: 1.0, rots }
    }
    fn count(&self) -> usize { 8 }
    fn equipped(&self, ctx: &Ctx) -> usize { match self.tab { 0 => ctx.set.table_skin, 1 => ctx.set.cue_skin, _ => ctx.set.ball_skin } }
    fn name(&self, i: usize) -> (&'static str, &'static str) { match self.tab { 0 => (TABLES[i].name, TABLES[i].desc), 1 => (CUES[i].name, CUES[i].desc), _ => (BALLS[i].name, BALLS[i].desc) } }
    fn equip(&mut self, ctx: &mut Ctx, i: usize) {
        match self.tab { 0 => ctx.set.table_skin = i, 1 => ctx.set.cue_skin = i, _ => ctx.set.ball_skin = i }
        ctx.save();
        self.change_t = 0.0;
    }
    fn tab_rect(i: usize) -> Rect { rect(40.0 + i as f32 * 96.0, 92.0, 88.0, 32.0) }
    fn row_rect(i: usize) -> Rect { rect(LIST.x + 8.0, LIST.y + 10.0 + i as f32 * ROW_H, LIST.w - 16.0, ROW_H - 4.0) }
    fn update(&mut self, dt: f32) {
        self.t += dt;
        self.change_t += dt;
        if self.tab == 2 { for n in 0..16 { self.rots[n].spin([0.3, 1.0, 0.2], dt * (0.7 + 0.05 * n as f32)); } }
    }
    fn set_tab(&mut self, ctx: &mut Ctx, i: usize) { if i != self.tab { self.tab = i; self.change_t = 0.0; ctx.sfx(Sfx::UiMove, 1.0); } }
    fn mv(&mut self, ctx: &mut Ctx, d: i32) { let n = self.count() as i32; let i = ((self.equipped(ctx) as i32 + d + n) % n) as usize; self.equip(ctx, i); ctx.sfx(Sfx::UiMove, 1.0); }
    fn motion(&mut self, ctx: &mut Ctx, p: V2) {
        self.hover_top = art::top_button_at(ctx.lay.view(), p);
        self.hover_tab = (0..3).find(|&i| Self::tab_rect(i).has(p)).map_or(-1, |i| i as i32);
        self.hover_row = (0..self.count()).find(|&i| Self::row_rect(i).has(p)).map_or(-1, |i| i as i32);
    }
    fn down(&mut self, ctx: &mut Ctx, p: V2) {
        if let Some(id) = art::top_button_at(ctx.lay.view(), p) {
            if !ctx.handle_top_button(id) {
                if id == "back" { ctx.sfx(Sfx::UiBack, 1.0); ctx.goto(SceneId::Menu); } else { ctx.sfx(Sfx::UiSelect, 1.0); ctx.goto(SceneId::Options); }
            }
            return;
        }
        for i in 0..3 { if Self::tab_rect(i).has(p) { self.set_tab(ctx, i); return; } }
        for i in 0..self.count() { if Self::row_rect(i).has(p) { self.equip(ctx, i); ctx.sfx(Sfx::UiSelect, 1.0); return; } }
    }
    fn key(&mut self, ctx: &mut Ctx, k: Key) {
        match k {
            Key::Ch('Q') | Key::Left => { let t = (self.tab + 2) % 3; self.set_tab(ctx, t); }
            Key::Ch('E') | Key::Tab | Key::Right => { let t = (self.tab + 1) % 3; self.set_tab(ctx, t); }
            Key::Up | Key::Ch('W') => self.mv(ctx, -1),
            Key::Down | Key::Ch('S') => self.mv(ctx, 1),
            Key::Enter | Key::Space => ctx.sfx(Sfx::UiSelect, 1.0),
            Key::Esc => { ctx.sfx(Sfx::UiBack, 1.0); ctx.goto(SceneId::Menu); }
            _ => {}
        }
    }
    /// Camada fixa: painéis e a mesa da prévia (aba MESA).
    fn draw_static(cv: &mut Canvas, tab: usize, table: usize) {
        cv.panel(LIST, 0x3c3c40, 0x141416, 10.0);
        cv.panel(PREVIEW, 0x3c3c40, 0x101012, 10.0);
        if tab == 0 {
            let (k, o) = mini_fit(VIEW3D);
            let (ox, oy, s) = (cv.ox, cv.oy, cv.s);
            cv.ox = ox + o.x * s - o.x * s * k; // a mesa é desenhada com escala k em volta da origem do feltro
            cv.oy = oy + o.y * s - o.y * s * k;
            cv.s = s * k;
            crate::table::draw(cv, o, &TABLES[table]);
            cv.ox = ox; cv.oy = oy; cv.s = s;
        }
    }
    fn draw(&self, cv: &mut Canvas, ctx: &Ctx) {
        font::draw(cv, "SKINS", 40.0, 34.0, 5.0, 0xffffff, 1.0, 0, Some((0x6e420a, 1.0)));
        font::draw(cv, "PERSONALIZE MESA, TACO E BOLAS", 210.0, 52.0, 1.0, 0x8a8a90, 1.0, 0, None);
        for i in 0..3 {
            let r = Self::tab_rect(i);
            let active = i == self.tab;
            let border = if active { GOLD } else if self.hover_tab == i as i32 { 0xffffff } else { 0x3c3c40 };
            cv.panel(r, border, if active { 0x241c0c } else { 0x1a1a1c }, 7.0);
            font::draw(cv, TABS[i], r.cx(), r.cy() - 7.0, 2.0, if active { 0xffe7a0 } else { 0x9a9aa0 }, 1.0, 1, None);
        }
        let eq = self.equipped(ctx);
        for i in 0..self.count() {
            let r = Self::row_rect(i);
            let sel = i == eq;
            if sel { cv.rrect(r, 6.0, 0x2a2a2e, 1.0); } else if self.hover_row == i as i32 { cv.rrect(r, 6.0, 0x1f1f22, 1.0); }
            self.swatch(cv, ctx, i, v2(r.x + 18.0, r.cy()));
            font::draw(cv, self.name(i).0, r.x + 40.0, r.y + 10.0, 2.0, if sel { 0xffffff } else { 0x8a8a90 }, 1.0, 0, None);
            if sel { font::draw(cv, "✓", r.end_x() - 22.0, r.y + 10.0, 2.0, GOLD, 1.0, 0, None); }
        }
        let s = cv.s;
        let bsk = &BALLS[ctx.set.ball_skin];
        match self.tab {
            0 => {
                let (k, o) = mini_fit(VIEW3D);
                let order = [1u8, 9, 2, 10, 8, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15];
                let mut idx = 0;
                let mut ps: Vec<(u8, V2)> = Vec::new();
                for i in 0..5 { for j in 0..=i { ps.push((order[idx], physics::FOOT + v2(i as f32 * 14.0, (j as f32 - i as f32 * 0.5) * 16.2))); idx += 1; } }
                ps.push((0, v2(150.0, 150.0)));
                for &(_, p) in &ps { ball3d::shadow(cv, cv.to_p(o + p * k), physics::R * k * s, 1.0); }
                for &(n, p) in &ps { ball3d::draw(cv, cv.to_p(o + p * k), physics::R * k * s, &self.rots[n as usize], n, bsk, 0.0, 1.0, 0.0); }
                let tip = v2(150.0 - 14.0 - sin(self.t * 2.0) * 6.0, 150.0);
                cue3d::draw(cv, cv.to_p(o + tip * k), V2::RIGHT, 300.0 * k * s, 1.7 * k * s, 3.9 * k * s, &CUES[ctx.set.cue_skin], 1.0, true, 0.0, 0.0);
            }
            1 => {
                let sk = &CUES[ctx.set.cue_skin];
                let cy = PREVIEW.y + 140.0;
                let bob = sin(self.t * 2.0) * 3.0;
                let bq = cv.to_p(v2(PREVIEW.x + 50.0, cy));
                ball3d::shadow(cv, bq, 17.0 * s, 1.0);
                ball3d::draw(cv, bq, 17.0 * s, &SHOWCASE, 0, bsk, 0.0, 1.0, 0.0);
                cue3d::draw(cv, cv.to_p(v2(PREVIEW.x + 76.0 + bob, cy)), v2(-1.0, 0.0), 470.0 * s, 1.7 * 2.3 * s, 3.9 * 2.3 * s, sk, 1.0, true, self.t * 0.7, 0.0);
                let zoom = rect(PREVIEW.x + 24.0, cy + 46.0, 534.0, 70.0);
                cv.rrect(zoom, 8.0, 0x18181b, 1.0);
                let old = cv.clip;
                cv.set_clip_logical(zoom);
                cue3d::draw(cv, cv.to_p(v2(zoom.x + 4.0 - 526.0, zoom.cy())), v2(-1.0, 0.0), 1052.0 * s, 1.7 * 4.5 * s, 3.9 * 4.5 * s, sk, 1.0, false, self.t * 0.7, 0.5);
                cv.clip = old;
                font::draw(cv, "DETALHE", zoom.end_x() - 10.0, zoom.y + 6.0, 1.0, 0x6c6c72, 1.0, 2, None);
            }
            _ => {
                let sk = &BALLS[ctx.set.ball_skin];
                let (x0, y0) = (PREVIEW.x + 64.0, PREVIEW.y + 60.0);
                for n in 0..16 {
                    let num = if n < 15 { n as u8 + 1 } else { 0 };
                    let p = v2(x0 + (n % 8) as f32 * 64.0, y0 + (n / 8) as f32 * 74.0 + round(sin(self.t * 3.0 + n as f32 * 0.5) * 2.0));
                    let q = cv.to_p(p);
                    ball3d::shadow(cv, q + v2(2.0, 3.0) * s, 17.0 * s, 1.0);
                    ball3d::draw(cv, q, 17.0 * s, &self.rots[num as usize], num, sk, 0.0, 1.0, 0.0);
                }
                font::draw(cv, "TAMANHO REAL", x0 - 16.0, y0 + 150.0, 1.0, 0x6c6c72, 1.0, 0, None);
                for n in 0..16u8 { let q = cv.to_p(v2(x0 - 8.0 + n as f32 * 21.0, y0 + 176.0)); ball3d::draw(cv, q, 8.5 * s, &SHOWCASE, n, sk, 0.0, 1.0, 0.0); }
            }
        }
        let (nm, desc) = self.name(eq);
        if self.tab != 0 { font::draw(cv, "3D • SOFTWARE", PREVIEW.end_x() - 18.0, PREVIEW.y + 14.0, 1.0, 0x6c6c72, 1.0, 2, None); }
        font::draw(cv, nm, PREVIEW.x + 24.0, PREVIEW.end_y() - 58.0, 3.0, 0xffffff, 1.0, 0, None);
        font::draw(cv, desc, PREVIEW.x + 24.0, PREVIEW.end_y() - 26.0, 1.0, 0x9a9aa0, 1.0, 0, None);
        font::draw(cv, "EQUIPADO", PREVIEW.end_x() - 24.0, PREVIEW.end_y() - 50.0, 2.0, GOLD, 1.0, 2, None);
        font::draw(cv, &format!("{} / {}", eq + 1, self.count()), PREVIEW.end_x() - 24.0, PREVIEW.end_y() - 26.0, 1.0, 0x6c6c72, 1.0, 2, None);
        font::draw(cv, "Q/E OU ←→ CATEGORIA   ↑↓ ESCOLHER   ESC VOLTAR", 480.0, 508.0, 1.0, 0x6c6c72, 1.0, 1, None);
        if self.change_t < 0.25 { cv.rrect(PREVIEW.grow(-2.0), 8.0, 0xffe699, 0.12 * (1.0 - self.change_t / 0.25)); }
        art::draw_top_buttons(cv, ctx.lay.view(), self.hover_top, ctx.set.music_on, ctx.set.fullscreen);
        art::draw_scanlines(cv, ctx.set.crt);
    }
    fn swatch(&self, cv: &mut Canvas, ctx: &Ctx, i: usize, c: V2) {
        let s = cv.s;
        match self.tab {
            0 => { let sk = &TABLES[i]; let r = rect(c.x - 11.0, c.y - 8.0, 22.0, 16.0); cv.rect_r(r, sk.rail, 1.0); cv.rect_r(r.grow(-3.0), sk.cloth, 1.0); }
            1 => cue3d::draw(cv, cv.to_p(c + v2(-13.2, -7.3)), v2(-1.0, -0.55).norm(), 30.0 * s, 1.7 * 0.8 * s, 3.9 * 0.8 * s, &CUES[i], 1.0, false, 0.0, 0.0),
            _ => {
                let _ = ctx;
                ball3d::draw(cv, cv.to_p(c + v2(-5.0, 0.0)), 6.5 * s, &SHOWCASE, 1, &BALLS[i], 0.0, 1.0, 0.0);
                ball3d::draw(cv, cv.to_p(c + v2(5.0, 0.0)), 6.5 * s, &SHOWCASE, 11, &BALLS[i], 0.0, 1.0, 0.0);
            }
        }
    }
}

// ───────────────────────────── opções ─────────────────────────────
const O_Y0: f32 = 156.0;
const O_SP: f32 = 34.0;
const LABELS: [&str; 6] = ["EFEITOS SONOROS", "MÚSICA", "GUIA DE MIRA", "EFEITO CRT", "TELA CHEIA", "VOLTAR"];
const O_BACK: usize = 5;

struct Options { t: f32, sel: usize, hover_top: Option<&'static str>, from: SceneId }

impl Options {
    fn value(ctx: &Ctx, i: usize) -> String {
        match i {
            0 => format!("{}%", round(ctx.set.sfx_volume * 100.0) as i32),
            1 => (if ctx.set.music_on { "LIGADA" } else { "DESLIGADA" }).into(),
            2 => GUIDE_NAMES[ctx.set.guide_mode].into(),
            3 => (if ctx.set.crt { "LIGADO" } else { "DESLIGADO" }).into(),
            4 => (if ctx.set.fullscreen { "SIM" } else { "NÃO" }).into(),
            _ => String::new(),
        }
    }
    fn row_rect(i: usize) -> Rect { rect(220.0, O_Y0 + i as f32 * O_SP - 8.0, 520.0, 30.0) }
    fn change(&mut self, ctx: &mut Ctx, i: usize, d: i32) {
        match i {
            0 => ctx.set.sfx_volume = (round((ctx.set.sfx_volume + d as f32 * 0.1) * 10.0) / 10.0).clamp(0.0, 1.0),
            1 => ctx.toggle_music(),
            2 => ctx.set.guide_mode = ((ctx.set.guide_mode as i32 + d + 3) % 3) as usize,
            3 => ctx.set.crt = !ctx.set.crt,
            4 => ctx.toggle_fullscreen(),
            _ => { self.back(ctx); return; }
        }
        ctx.save();
        ctx.sfx(Sfx::UiSelect, 1.0);
    }
    fn back(&mut self, ctx: &mut Ctx) { ctx.sfx(Sfx::UiBack, 1.0); ctx.goto(match self.from { SceneId::Play(_) | SceneId::Skins => self.from, _ => SceneId::Menu }); }
    fn motion(&mut self, ctx: &mut Ctx, p: V2) {
        self.hover_top = art::top_button_at(ctx.lay.view(), p);
        for i in 0..LABELS.len() { if Self::row_rect(i).has(p) && self.sel != i { self.sel = i; ctx.sfx(Sfx::UiMove, 0.6); } }
    }
    fn down(&mut self, ctx: &mut Ctx, p: V2) {
        if let Some(id) = art::top_button_at(ctx.lay.view(), p) { if !ctx.handle_top_button(id) { self.back(ctx); } return; }
        for i in 0..LABELS.len() {
            let r = Self::row_rect(i);
            if r.has(p) { self.sel = i; let d = if i == 0 && p.x < r.cx() + 120.0 { -1 } else { 1 }; self.change(ctx, i, d); return; }
        }
    }
    fn key(&mut self, ctx: &mut Ctx, k: Key) {
        let n = LABELS.len();
        match k {
            Key::Up | Key::Ch('W') => { self.sel = (self.sel + n - 1) % n; ctx.sfx(Sfx::UiMove, 1.0); }
            Key::Down | Key::Ch('S') => { self.sel = (self.sel + 1) % n; ctx.sfx(Sfx::UiMove, 1.0); }
            Key::Left => if self.sel != O_BACK { let s = self.sel; self.change(ctx, s, -1) },
            Key::Right => if self.sel != O_BACK { let s = self.sel; self.change(ctx, s, 1) },
            Key::Enter | Key::Space => { let s = self.sel; self.change(ctx, s, 1) }
            Key::Esc => self.back(ctx),
            _ => {}
        }
    }
    fn draw(&self, cv: &mut Canvas, ctx: &Ctx) {
        font::draw(cv, "OPÇÕES", 480.0, 64.0, 5.0, 0xffffff, 1.0, 1, Some((0x6e420a, 1.0)));
        cv.panel(rect(200.0, 132.0, 560.0, 230.0), 0x3c3c40, 0x141416, 12.0);
        for i in 0..LABELS.len() {
            let y = O_Y0 + i as f32 * O_SP;
            let on = i == self.sel;
            let c = if on { 0xffffff } else { 0x7a7a80 };
            if on {
                cv.rrect(Self::row_rect(i), 6.0, 0x232327, 1.0);
                font::draw(cv, "▶", 232.0 + round(sin(self.t * 8.0) * 1.5), y, 2.0, GOLD, 1.0, 0, None);
            }
            if i == O_BACK { font::draw(cv, LABELS[i], 480.0, y, 2.0, c, 1.0, 1, None); continue; }
            font::draw(cv, LABELS[i], 256.0, y, 2.0, c, 1.0, 0, None);
            let v = Self::value(ctx, i);
            if i == 0 {
                for k in 0..10 { let filled = k < round(ctx.set.sfx_volume * 10.0) as i32; cv.rect(560.0 + k as f32 * 12.0, y, 9.0, 14.0, if filled { GOLD } else { 0x2c2c30 }, 1.0); }
                font::draw(cv, &v, 728.0, y, 2.0, c, 1.0, 2, None);
            } else {
                let vc = if on { GOLD } else { 0xb0b0b6 };
                let txt = if on { format!("◀ {} ▶", v) } else { v };
                font::draw(cv, &txt, 724.0, y, 2.0, vc, 1.0, 2, None);
            }
        }
        font::draw(cv, &format!("TELA {}x{}  •  ESCALA {:.2}x  •  DESENHO 3D POR SOFTWARE", ctx.lay.w, ctx.lay.h, ctx.lay.s), 480.0, 382.0, 1.0, 0x8a8a90, 1.0, 1, None);
        font::draw(cv, "TELA CHEIA = O JOGO COBRE A TELA INTEIRA DO FEROS", 480.0, 398.0, 1.0, 0x55555a, 1.0, 1, None);
        font::draw(cv, "↑↓ ESCOLHER   ←→ ALTERAR   ESC VOLTAR", 480.0, 508.0, 1.0, 0x6c6c72, 1.0, 1, None);
        art::draw_top_buttons(cv, ctx.lay.view(), self.hover_top, ctx.set.music_on, ctx.set.fullscreen);
        art::draw_scanlines(cv, ctx.set.crt);
    }
}

// ───────────────────────────── aplicativo ─────────────────────────────
enum Scene { Intro(Intro), Menu(Menu), Skins(Skins), Options(Options), Game(Game) }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LayerKey { Plain, Game(Mode, usize), Menu(usize), Skins(usize, usize) }

pub struct App {
    pub ctx: Ctx,
    scene: Scene,
    scene_id: SceneId,
    fade: f32,
    fading_out: bool,
    bg: Vec<u32>,
    bg_size: (usize, usize),
    layer: Vec<u32>,
    layer_key: Option<(LayerKey, usize, usize)>,
    ptr: V2,
    down: bool,
    /// Partida guardada enquanto as opções estão abertas por cima dela.
    parked: Option<Game>,
}

impl App {
    pub fn new(set: Settings, w: usize, h: usize, seed: u64) -> App {
        let mut ctx = Ctx { set, lay: Layout::new(w, h), t: 0.0, rng: Rng::new(seed), keys: Held::default(), sounds: Vec::new(), last_play: [-1.0; sound::COUNT], requests: Vec::new(), pending: None };
        if ctx.set.music_on { ctx.sounds.push(SoundCmd::MusicOn(0.32)); }
        let intro = Intro::new(&mut ctx);
        App { ctx, scene: Scene::Intro(intro), scene_id: SceneId::Intro, fade: 0.0, fading_out: false, bg: Vec::new(), bg_size: (0, 0), layer: Vec::new(), layer_key: None, ptr: V2::ZERO, down: false, parked: None }
    }

    pub fn scene(&self) -> SceneId { self.scene_id }
    pub fn resize(&mut self, w: usize, h: usize) { if (w, h) != (self.ctx.lay.w, self.ctx.lay.h) { self.ctx.lay = Layout::new(w, h); } }
    pub fn size(&self) -> (usize, usize) { (self.ctx.lay.w, self.ctx.lay.h) }
    pub fn take_sounds(&mut self) -> Vec<SoundCmd> { core::mem::take(&mut self.ctx.sounds) }
    pub fn take_requests(&mut self) -> Vec<Request> { core::mem::take(&mut self.ctx.requests) }
    pub fn settings(&self) -> &Settings { &self.ctx.set }
    pub fn game(&self) -> Option<&Game> { if let Scene::Game(g) = &self.scene { Some(g) } else { None } }
    pub fn game_mut(&mut self) -> Option<(&mut Game, &mut Ctx)> { if let Scene::Game(g) = &mut self.scene { Some((g, &mut self.ctx)) } else { None } }

    fn make(&mut self, id: SceneId) -> Scene {
        match id {
            SceneId::Intro => Scene::Intro(Intro::new(&mut self.ctx)),
            SceneId::Menu => Scene::Menu(Menu::new(&mut self.ctx)),
            SceneId::Skins => Scene::Skins(Skins::new(&mut self.ctx)),
            SceneId::Options => Scene::Options(Options { t: 0.0, sel: 0, hover_top: None, from: self.scene_id }),
            SceneId::Play(m) => {
                if let Some(g) = self.parked.take() { if g.mode == m { return Scene::Game(g); } }
                Scene::Game(Game::new(&mut self.ctx, m))
            }
        }
    }

    pub fn update(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.ctx.t += dt;
        // transição: escurece (0,22 s), troca, clareia (0,28 s)
        if self.ctx.pending.is_some() && !self.fading_out && self.fade <= 0.0 { self.fading_out = true; }
        if self.fading_out {
            self.fade += dt / 0.22;
            if self.fade >= 1.0 {
                self.fade = 1.0;
                self.fading_out = false;
                if let Some(id) = self.ctx.pending.take() {
                    let old = core::mem::replace(&mut self.scene, Scene::Intro(Intro { t: 0.0, blocks: Vec::new(), parts: Vec::new(), origin: V2::ZERO, center: V2::ZERO, leaving: true, burst: true, land: true, roll: true, rot: SHOWCASE, prevx: 0.0 }));
                    // partida aberta por baixo das opções continua de onde estava
                    if let (Scene::Game(g), SceneId::Options) = (old, id) { self.parked = Some(g); }
                    else if !matches!(id, SceneId::Play(_)) && !matches!(id, SceneId::Options) { self.parked = None; }
                    self.scene = self.make(id);
                    self.scene_id = id;
                }
            }
        } else if self.fade > 0.0 { self.fade = (self.fade - dt / 0.28).max(0.0); }
        let ctx = &mut self.ctx;
        match &mut self.scene {
            Scene::Intro(s) => s.update(ctx, dt),
            Scene::Menu(s) => s.update(ctx, dt),
            Scene::Skins(s) => s.update(dt),
            Scene::Options(s) => s.t += dt,
            Scene::Game(g) => g.update(ctx, dt),
        }
    }

    fn busy(&self) -> bool { self.fading_out || self.ctx.pending.is_some() }

    /// Ponteiro em pixels da superfície; `down` = botão/dedo pressionado.
    pub fn pointer(&mut self, x: f32, y: f32, down: bool) {
        let p = self.ctx.lay.to_logical(x, y);
        let rel = p.dist(self.ptr);
        let moved = rel > 0.01;
        self.ptr = p;
        let was = self.down;
        self.down = down;
        if self.busy() { return; }
        let ctx = &mut self.ctx;
        if moved {
            match &mut self.scene {
                Scene::Menu(s) => s.motion(ctx, p),
                Scene::Skins(s) => s.motion(ctx, p),
                Scene::Options(s) => s.motion(ctx, p),
                Scene::Game(g) => g.on_motion(ctx, p, rel),
                Scene::Intro(_) => {}
            }
        }
        if down && !was {
            match &mut self.scene {
                Scene::Intro(s) => s.press(ctx),
                Scene::Menu(s) => s.down(ctx, p),
                Scene::Skins(s) => s.down(ctx, p),
                Scene::Options(s) => s.down(ctx, p),
                Scene::Game(g) => { if g.on_down(ctx, p) { ctx.goto(SceneId::Menu); } }
            }
        } else if !down && was {
            if let Scene::Game(g) = &mut self.scene { g.on_up(ctx, p); }
        }
    }

    /// Roda do mouse (±1 por "dente").
    pub fn wheel(&mut self, dir: i32) {
        if self.busy() { return; }
        let p = self.ptr;
        let ctx = &mut self.ctx;
        match &mut self.scene {
            Scene::Game(g) => g.on_wheel(ctx, p, dir),
            Scene::Skins(s) => s.mv(ctx, dir),
            _ => {}
        }
    }

    pub fn key(&mut self, code: u16, pressed: bool) {
        let k = key_from_code(code);
        match k {
            Key::Up => self.ctx.keys.up = pressed, Key::Down => self.ctx.keys.down = pressed,
            Key::Left => self.ctx.keys.left = pressed, Key::Right => self.ctx.keys.right = pressed,
            Key::Ch('W') => self.ctx.keys.up = pressed, Key::Ch('S') => self.ctx.keys.down = pressed,
            Key::Ch('A') => self.ctx.keys.left = pressed, Key::Ch('D') => self.ctx.keys.right = pressed,
            Key::Shift => self.ctx.keys.shift = pressed,
            _ => {}
        }
        if self.busy() { return; }
        let ctx = &mut self.ctx;
        if pressed && k == Key::Ch('F') && !matches!(self.scene, Scene::Intro(_)) { ctx.toggle_fullscreen(); return; }
        if pressed && k == Key::Ch('M') && !matches!(self.scene, Scene::Intro(_)) { ctx.toggle_music(); return; }
        match &mut self.scene {
            Scene::Intro(s) => if pressed { s.press(ctx) },
            Scene::Menu(s) => if pressed { s.key(ctx, k) },
            Scene::Skins(s) => if pressed { s.key(ctx, k) },
            Scene::Options(s) => if pressed { s.key(ctx, k) },
            Scene::Game(g) => if g.on_key(ctx, k, pressed) { ctx.goto(SceneId::Menu) },
        }
    }

    fn layer_key(&self) -> LayerKey {
        match &self.scene {
            Scene::Game(g) => LayerKey::Game(g.mode, self.ctx.set.table_skin),
            Scene::Menu(_) => LayerKey::Menu(self.ctx.set.table_skin),
            Scene::Skins(s) => LayerKey::Skins(s.tab, if s.tab == 0 { self.ctx.set.table_skin } else { 0 }),
            _ => LayerKey::Plain,
        }
    }

    fn ensure_layers(&mut self) {
        let (w, h) = (self.ctx.lay.w, self.ctx.lay.h);
        if self.bg_size != (w, h) {
            self.bg = vec![0; w * h];
            let lay = self.ctx.lay;
            let mut cv = Canvas::new(&mut self.bg, &lay);
            art::draw_background(&mut cv, lay.view());
            self.bg_size = (w, h);
            self.layer_key = None;
        }
        let key = self.layer_key();
        if self.layer_key != Some((key, w, h)) {
            if self.layer.len() != w * h { self.layer = vec![0; w * h]; }
            self.layer.copy_from_slice(&self.bg);
            let lay = self.ctx.lay;
            let mut cv = Canvas::new(&mut self.layer, &lay);
            match key {
                LayerKey::Game(m, t) => Game::draw_static(&mut cv, m, t),
                LayerKey::Menu(t) => {
                    let (k, o) = mini_fit(MINI);
                    let (ox, oy, s) = (cv.ox, cv.oy, cv.s);
                    cv.ox = ox + o.x * s * (1.0 - k);
                    cv.oy = oy + o.y * s * (1.0 - k);
                    cv.s = s * k;
                    crate::table::draw(&mut cv, o, &TABLES[t]);
                }
                LayerKey::Skins(tab, t) => Skins::draw_static(&mut cv, tab, t),
                LayerKey::Plain => {}
            }
            self.layer_key = Some((key, w, h));
        }
    }

    /// Desenha o quadro inteiro em `px` (`w` × `h` da última `resize`).
    pub fn render(&mut self, px: &mut [u32]) {
        let (w, h) = (self.ctx.lay.w, self.ctx.lay.h);
        if px.len() < w * h { return; }
        self.ensure_layers();
        px[..w * h].copy_from_slice(&self.layer);
        let lay = self.ctx.lay;
        let mut cv = Canvas::new(&mut px[..w * h], &lay);
        let ctx = &self.ctx;
        match &mut self.scene {
            Scene::Intro(s) => s.draw(&mut cv, ctx),
            Scene::Menu(s) => s.draw(&mut cv, ctx),
            Scene::Skins(s) => s.draw(&mut cv, ctx),
            Scene::Options(s) => s.draw(&mut cv, ctx),
            Scene::Game(g) => g.draw(&mut cv, ctx),
        }
        if self.fade > 0.0 { cv.dim(self.fade); }
    }

    /// O banco de sons para o mixer do sistema (só na partida do app).
    pub fn sound_bank() -> Vec<u8> { sound::bank() }
    pub fn diff_name(i: usize) -> &'static str { DIFF_NAMES[i.min(2)] }
}

#[allow(dead_code)]
fn _unused(_: &game::St) {}
