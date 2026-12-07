//! Animação de boot do Fer (C3.192): uma coreografia com tempo próprio, tocada inteira como um vídeo.
//!
//! 1. **Órbita** (0 → 2,6 s): o núcleo pulsa e os dois cometas, com rastro, dão exatamente uma volta nas suas órbitas
//!    inclinadas (saem do repouso e ganham velocidade).
//! 2. **Mergulho** (2,6 → 3,6 s): os dois espiralam para o meio e se chocam no núcleo ao mesmo tempo.
//! 3. **Fusão** (3,6 → 4,0 s): clarão, onda de choque, os rastros são sugados e o núcleo incha e vira o planeta de luz.
//! 4. **Pulsos** (4,0 → 6,7 s): o planeta pulsa 4 vezes. A cada batida uma gota de luz sai dele e cai na ponta da barra,
//!    que avança 15%. O planeta vai diminuindo a cada gota e se apaga exatamente quando a barra chega a 100%.
//! 5. **Fim**: segura um instante em 100% e apaga suavemente (total ~7,5 s).
//!
//! A barra segue o relógio da animação, não o boot. Ela começa no 1º quadro, o mesmo que o kernel deixa na tela
//! (`kernel/src/platform/bootfx.rs`), então a troca kernel → interface não aparece.
//! - Um quadro lento não pula pedaços: cada passo vale no máximo 1/15 s (a cena desacelera em vez de saltar).
//! - Não há como pular a animação.
//! - Se a interface ainda não estiver pronta antes da última batida, o planeta fica batendo em 85% até ela ficar pronta.
//!   Depois a última batida sai inteira.
#[allow(unused_imports)] // com std os metodos inerentes ja existem
use crate::fmath::F32Ext;
use crate::gfx::Canvas;
use core::f32::consts::PI;

pub const STAGE_W: f32 = 500.0;
pub const STAGE_H: f32 = 520.0;
/// Centro da cena (núcleo/planeta) no palco 500x520.
pub const CX: f32 = 250.0;
pub const CY: f32 = 220.0;
const CORE_R: f32 = 9.0;
/// Barra 320x16 abaixo da cena.
pub const BAR_X: f32 = 90.0;
pub const BAR_Y: f32 = 430.0;
pub const BAR_W: f32 = 320.0;
pub const BAR_H: f32 = 16.0;
const MAX_TRAIL: usize = 35;
const TRAIL_DT: f32 = 1.0 / 60.0;

// ───── linha do tempo (segundos) ─────
/// Uma volta inteira na órbita (com a partida suave de `RAMP`).
pub const T_ORBIT: f32 = 2.6;
const RAMP: f32 = 0.6;
/// Mergulho em espiral até o choque.
const T_DIVE: f32 = 1.0;
pub const T_HIT: f32 = T_ORBIT + T_DIVE;
/// Fusão: o núcleo incha até o tamanho do planeta.
const T_SETTLE: f32 = 0.4;
pub const T_PULSES: f32 = T_HIT + T_SETTLE;
pub const PULSE: f32 = 0.7;
pub const PULSES: usize = 4;
/// Início da última batida: aqui a animação espera a interface ficar pronta.
pub const T_WAIT: f32 = T_PULSES + (PULSES - 1) as f32 * PULSE;
/// Dentro de cada batida: a gota sai, chega à barra, a barra termina de crescer.
const DROP_OUT: f32 = 0.08;
const DROP_IN: f32 = 0.45;
const BAR_DONE: f32 = 0.85;
/// A barra chega a 100%.
pub const T_FULL: f32 = T_WAIT + BAR_DONE * PULSE;
const T_HOLD: f32 = 0.35;
const T_FADE: f32 = 0.5;
pub const T_END: f32 = T_FULL + T_HOLD + T_FADE;
/// Passo máximo por quadro: um quadro atrasado desacelera a cena em vez de pular pedaços dela.
const MAX_STEP: f32 = 1.0 / 15.0;
/// Barra no choque e quanto cada batida acrescenta.
const BAR_AT_HIT: f32 = 40.0;
const BAR_PER_PULSE: f32 = (100.0 - BAR_AT_HIT) / PULSES as f32;
/// Raio do planeta logo depois da fusão.
const PLANET_R: f32 = 24.0;

const DIGIT_BITS: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
    [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
    [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110],
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
];
const PERCENT_BITS: [u8; 7] = [0b11001, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b10011];

/// Órbita de um cometa (a geometria do programa original).
#[derive(Clone, Copy)]
pub struct Orbit { pub start: f32, pub dir: f32, pub rx: f32, pub ry: f32, pub tilt: f32, pub size: f32 }
pub const COMETS: [Orbit; 2] = [
    Orbit { start: 0.0, dir: 1.0, rx: 80.0, ry: 45.0, tilt: -0.35, size: 4.0 },
    Orbit { start: PI, dir: -1.0, rx: 90.0, ry: 38.0, tilt: 0.45, size: 3.8 },
];

/// Fase atual (registro e testes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Orbit, Dive, Fusion, Pulses, Waiting, Hold, Fade, Done }

pub struct BootAnim {
    /// Tempo da animação (s). Para em `T_WAIT` enquanto a interface não fica pronta.
    t: f32,
    /// Esperando a interface: tempo dentro da batida de espera (0..PULSE).
    idle: f32,
    waiting: bool,
    ready: bool,
    k: f32,
    ox: f32,
    oy: f32,
}

type Rgba = [u8; 4];

fn blend(cv: &mut Canvas, x: i32, y: i32, c: Rgba) {
    if c[3] == 0 || x < 0 || y < 0 || x as usize >= cv.w || y as usize >= cv.h { return; }
    let i = y as usize * cv.w + x as usize;
    let d = cv.px[i];
    let af = c[3] as f32 / 255.0;
    let mix = |s: u8, sh: u32| (s as f32 * af + ((d >> sh) & 0xFF) as f32 * (1.0 - af)) as u32;
    cv.px[i] = 0xFF00_0000 | (mix(c[0], 16) << 16) | (mix(c[1], 8) << 8) | mix(c[2], 0);
}

fn fill_circle(cv: &mut Canvas, cx: f32, cy: f32, r: f32, c: Rgba) {
    if r <= 0.0 || c[3] == 0 { return; }
    for y in (cy - r - 1.0).floor() as i32..=(cy + r + 1.0).ceil() as i32 {
        for x in (cx - r - 1.0).floor() as i32..=(cx + r + 1.0).ceil() as i32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let aa = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            if aa > 0.0 { blend(cv, x, y, [c[0], c[1], c[2], (c[3] as f32 * aa) as u8]); }
        }
    }
}

/// Anel de raio `r` e espessura `w` com bordas suaves.
fn ring(cv: &mut Canvas, cx: f32, cy: f32, r: f32, w: f32, a: u8) {
    if r <= 0.0 || a == 0 { return; }
    let out = r + w / 2.0;
    for y in (cy - out - 1.0).floor() as i32..=(cy + out + 1.0).ceil() as i32 {
        for x in (cx - out - 1.0).floor() as i32..=(cx + out + 1.0).ceil() as i32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            let aa = (w / 2.0 + 0.5 - (d - r).abs()).clamp(0.0, 1.0);
            if aa > 0.0 { blend(cv, x, y, [255, 255, 255, (a as f32 * aa) as u8]); }
        }
    }
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 { (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8 }

fn sample(stops: &[(f32, Rgba)], t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].0 { return stops[0].1; }
    for w in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (w[0], w[1]);
        if t >= t0 && t <= t1 {
            let l = if (t1 - t0).abs() < 1e-6 { 0.0 } else { (t - t0) / (t1 - t0) };
            return [lerp_u8(c0[0], c1[0], l), lerp_u8(c0[1], c1[1], l), lerp_u8(c0[2], c1[2], l), lerp_u8(c0[3], c1[3], l)];
        }
    }
    stops[stops.len() - 1].1
}

fn radial_glow(cv: &mut Canvas, cx: f32, cy: f32, radius: f32, stops: &[(f32, Rgba)]) {
    if radius <= 0.0 { return; }
    for y in (cy - radius).floor() as i32..=(cy + radius).ceil() as i32 {
        for x in (cx - radius).floor() as i32..=(cx + radius).ceil() as i32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d > radius + 0.5 { continue; }
            let c = sample(stops, d / radius);
            let a = (c[3] as f32 * (radius + 0.5 - d).clamp(0.0, 1.0)) as u8;
            if a > 0 { blend(cv, x, y, [c[0], c[1], c[2], a]); }
        }
    }
}

/// Brilho com intensidade `gain` (0..1) multiplicando o alfa das paradas.
fn glow_gain(cv: &mut Canvas, cx: f32, cy: f32, radius: f32, stops: &[(f32, u8)], gain: f32) {
    let g = gain.clamp(0.0, 1.0);
    if g <= 0.0 { return; }
    let mut s = [(0.0, [255u8, 255, 255, 0]); 4];
    let n = stops.len().min(4);
    for (d, &(p, a)) in s.iter_mut().zip(stops.iter()) { *d = (p, [255, 255, 255, (a as f32 * g) as u8]); }
    radial_glow(cv, cx, cy, radius, &s[..n]);
}

fn fill_rect(cv: &mut Canvas, x: i32, y: i32, w: i32, h: i32, c: Rgba) {
    for yy in y.max(0)..(y + h).min(cv.h as i32) { for xx in x.max(0)..(x + w).min(cv.w as i32) { blend(cv, xx, yy, c); } }
}

fn draw_text(cv: &mut Canvas, text: &str, x: i32, y: i32, scale: i32, c: Rgba) {
    let mut cx = x;
    for ch in text.chars() {
        let bits = match ch { '0'..='9' => Some(DIGIT_BITS[(ch as u8 - b'0') as usize]), '%' => Some(PERCENT_BITS), _ => None };
        if let Some(b) = bits {
            for (row, &line) in b.iter().enumerate() {
                for col in 0..5 { if (line >> (4 - col)) & 1 != 0 { fill_rect(cv, cx + col * scale, y + row as i32 * scale, scale, scale, c); } }
            }
        }
        cx += 6 * scale;
    }
}

// ───── curvas ─────
fn clamp01(x: f32) -> f32 { x.clamp(0.0, 1.0) }
fn smooth(x: f32) -> f32 { let x = clamp01(x); x * x * (3.0 - 2.0 * x) }
fn ease_out(x: f32) -> f32 { let x = clamp01(x); 1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x) }
fn ease_out_back(x: f32) -> f32 { let x = clamp01(x); let c = 1.70158; 1.0 + (c + 1.0) * (x - 1.0).powi(3) + c * (x - 1.0).powi(2) }
/// Batida do coração: sobe rápido (0..0,18) e desce devagar; 0 no começo e no fim.
pub fn beat(phi: f32) -> f32 {
    let p = clamp01(phi);
    if p < 0.18 { (p / 0.18 * PI / 2.0).sin() } else { let q = (1.0 - p) / 0.82; q * q }
}

/// Velocidade angular da volta: `RAMP` de partida + parte constante = exatamente 2π em `T_ORBIT`.
const OMEGA: f32 = 2.0 * PI / (T_ORBIT - RAMP / 2.0);

/// Ângulo percorrido (rad, sempre positivo) e fator do raio (1 na órbita, 0 no choque) no instante `t`.
pub fn travel(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, T_HIT);
    if t <= RAMP { return (OMEGA * t * t / (2.0 * RAMP), 1.0); }
    if t <= T_ORBIT { return (OMEGA * (t - RAMP / 2.0), 1.0); }
    let tau = t - T_ORBIT;
    let u = tau / T_DIVE;
    (2.0 * PI + OMEGA * tau, (u * PI / 2.0).cos().max(0.0))
}

/// Posição de um cometa no palco no instante `t` (`None` depois do choque).
pub fn comet_pos(o: &Orbit, t: f32) -> Option<(f32, f32)> {
    if !(0.0..T_HIT).contains(&t) { return None; }
    let (a, rho) = travel(t);
    let ang = o.start + o.dir * a;
    let (lx, ly) = (ang.cos() * o.rx * rho, ang.sin() * o.ry * rho);
    let (st, ct) = (o.tilt.sin(), o.tilt.cos());
    Some((CX + lx * ct - ly * st, CY + lx * st + ly * ct))
}

/// Raio do núcleo antes do choque (pulso suave do original; cresce um pouco no mergulho).
fn core_r(t: f32) -> f32 {
    let dive = clamp01((t - T_ORBIT) / T_DIVE);
    CORE_R + (1.8 * t).sin() + 3.0 * dive * dive
}

/// Raio do planeta: antes de cada batida `k`, `PLANET_R * (1 - k/PULSES)`.
fn planet_base(k: usize) -> f32 { PLANET_R * (1.0 - k as f32 / PULSES as f32) }

impl BootAnim {
    pub fn new(w: usize, h: usize) -> BootAnim {
        let k = (w as f32 / STAGE_W).min(h as f32 / STAGE_H).clamp(0.4, 3.0);
        BootAnim { t: 0.0, idle: 0.0, waiting: false, ready: false, k, ox: (w as f32 - STAGE_W * k) / 2.0, oy: (h as f32 - STAGE_H * k) / 2.0 }
    }

    /// A interface terminou de carregar: a última batida pode sair.
    pub fn set_ready(&mut self) { self.ready = true; }
    pub fn time(&self) -> f32 { self.t }
    pub fn done(&self) -> bool { self.t >= T_END }

    pub fn phase(&self) -> Phase {
        let t = self.t;
        if self.waiting { Phase::Waiting }
        else if t < T_ORBIT { Phase::Orbit } else if t < T_HIT { Phase::Dive } else if t < T_PULSES { Phase::Fusion }
        else if t < T_FULL { Phase::Pulses } else if t < T_FULL + T_HOLD { Phase::Hold } else if t < T_END { Phase::Fade } else { Phase::Done }
    }

    /// `secs`: segundos reais desde o último quadro.
    pub fn update(&mut self, secs: f32) {
        let mut dt = secs.clamp(0.0, MAX_STEP);
        if self.waiting {
            // termina a batida de espera em curso; pronto e no fim dela, a animação continua de onde parou
            let left = PULSE - self.idle;
            if self.ready && dt >= left { self.waiting = false; self.idle = 0.0; dt -= left; } else { self.idle = (self.idle + dt) % PULSE; return; }
        }
        if !self.ready && self.t < T_WAIT && self.t + dt >= T_WAIT {
            self.idle = self.t + dt - T_WAIT;
            self.t = T_WAIT;
            self.waiting = true;
            return;
        }
        self.t = (self.t + dt).min(T_END);
    }

    /// Porcentagem da barra (0..=100, com fração).
    pub fn progress(&self) -> f32 {
        let t = self.t;
        if t < T_HIT { return BAR_AT_HIT * t / T_HIT; }
        if t < T_PULSES { return BAR_AT_HIT; }
        if t >= T_FULL { return 100.0; }
        let k = (((t - T_PULSES) / PULSE) as usize).min(PULSES - 1);
        let phi = (t - T_PULSES - k as f32 * PULSE) / PULSE;
        let grow = ease_out((phi - DROP_IN) / (BAR_DONE - DROP_IN));
        (BAR_AT_HIT + BAR_PER_PULSE * (k as f32 + grow)).min(100.0)
    }
    pub fn percent(&self) -> u32 { (self.progress() + 1e-3).floor() as u32 }

    /// Batida em curso: (índice, fase 0..1). Esperando, a batida de espera (sem gota) no índice da última.
    fn pulse_now(&self) -> Option<(usize, f32, bool)> {
        if self.waiting { return Some((PULSES - 1, self.idle / PULSE, true)); }
        let t = self.t;
        if t < T_PULSES || t >= T_PULSES + PULSES as f32 * PULSE { return None; }
        let k = (((t - T_PULSES) / PULSE) as usize).min(PULSES - 1);
        Some((k, (t - T_PULSES - k as f32 * PULSE) / PULSE, false))
    }

    /// Raio do planeta/núcleo (palco) e o brilho dele (0..1).
    pub fn planet(&self) -> (f32, f32) {
        let t = self.t;
        if !self.waiting && t < T_HIT { return (core_r(t), 1.0); }
        if !self.waiting && t < T_PULSES {
            let r0 = core_r(T_HIT);
            return (r0 + (PLANET_R - r0) * ease_out_back((t - T_HIT) / T_SETTLE), 1.0);
        }
        match self.pulse_now() {
            Some((k, phi, idle)) => {
                let shrink = if idle { 0.0 } else { smooth((phi - DROP_OUT) / (BAR_DONE - DROP_OUT)) };
                let base = planet_base(k) + (planet_base(k + 1) - planet_base(k)) * shrink;
                (base * (1.0 + 0.28 * beat(phi)), 1.0)
            }
            None => (0.0, 0.0),
        }
    }

    /// Ponta da barra (palco) quando ela está em `pct`.
    fn bar_tip(pct: f32) -> (f32, f32) { (BAR_X + 3.0 + (BAR_W - 6.0) * pct / 100.0, BAR_Y + BAR_H / 2.0) }

    /// Gota da batida `k` na fase `phi` (posição no palco), se ela está no ar.
    fn drop_at(k: usize, phi: f32) -> Option<(f32, f32)> {
        if !(DROP_OUT..=DROP_IN).contains(&phi) { return None; }
        let s = smooth((phi - DROP_OUT) / (DROP_IN - DROP_OUT));
        let (x2, y2) = Self::bar_tip(BAR_AT_HIT + BAR_PER_PULSE * k as f32);
        let (x0, y0) = (CX, CY + planet_base(k) * 0.6);
        let (x1, y1) = (CX + (x2 - CX) * 0.15, CY + 150.0);
        let u = 1.0 - s;
        Some((u * u * x0 + 2.0 * u * s * x1 + s * s * x2, u * u * y0 + 2.0 * u * s * y1 + s * s * y2))
    }

    pub fn render(&self, cv: &mut Canvas) {
        let k = self.k;
        cv.fill(0xFF05_0505);
        let (sx, sy) = (|x: f32| self.ox + x * k, |y: f32| self.oy + y * k);
        let t = self.t;
        let white = [255u8, 255, 255, 255];

        // clarão e onda de choque da fusão (atrás do planeta)
        let tau = t - T_HIT;
        if !self.waiting && (0.0..0.7).contains(&tau) {
            let u = tau / 0.7;
            glow_gain(cv, sx(CX), sy(CY), (20.0 + 80.0 * ease_out(u)) * k, &[(0.0, 255), (0.35, 120), (1.0, 0)], (1.0 - u) * (1.0 - u));
            ring(cv, sx(CX), sy(CY), (12.0 + 140.0 * ease_out(u)) * k, 2.5 * k, (200.0 * (1.0 - u)) as u8);
        }

        // núcleo / planeta
        let (r, _) = self.planet();
        if r > 0.05 {
            let pulse = self.pulse_now();
            let stops: &[(f32, Rgba)] = if t < T_HIT && !self.waiting { &[(0.0, white), (0.25, [255, 255, 255, 102]), (1.0, [255, 255, 255, 0])] }
                else { &[(0.0, white), (0.3, [255, 255, 255, 110]), (1.0, [255, 255, 255, 0])] };
            let gr = if t < T_HIT && !self.waiting { 3.5 } else { 3.2 };
            radial_glow(cv, sx(CX), sy(CY), r * gr * k, stops);
            fill_circle(cv, sx(CX), sy(CY), r * k, white);
            // cada batida solta um anel de energia
            if let Some((_, phi, _)) = pulse {
                if phi < 0.45 { let u = phi / 0.45; ring(cv, sx(CX), sy(CY), r * (1.2 + 1.8 * ease_out(u)) * k, 1.6 * k, (90.0 * (1.0 - u)) as u8); }
            }
        }

        // cometas: rastro amostrado no tempo (o mesmo em qualquer ritmo de quadros) e cabeça com brilho
        if !self.waiting {
            for o in COMETS.iter() {
                for i in (1..=MAX_TRAIL).rev() {
                    let Some((x, y)) = comet_pos(o, t - i as f32 * TRAIL_DT) else { continue };
                    let factor = 1.0 - i as f32 / MAX_TRAIL as f32;
                    if factor <= 0.0 { continue; }
                    fill_circle(cv, sx(x), sy(y), o.size * factor * k, [255, 255, 255, (factor.powf(1.8) * 255.0) as u8]);
                }
                if let Some((x, y)) = comet_pos(o, t) {
                    let size = o.size * (1.0 + 0.4 * clamp01((t - T_ORBIT) / T_DIVE));
                    fill_circle(cv, sx(x), sy(y), size * k, white);
                    radial_glow(cv, sx(x), sy(y), size * 2.8 * k, &[(0.0, white), (0.5, [255, 255, 255, 153]), (1.0, [255, 255, 255, 0])]);
                    fill_circle(cv, sx(x), sy(y), size * 0.8 * k, white);
                }
            }
        }

        // a gota que leva a luz do planeta para a barra (com um rastro curto)
        if let Some((pk, phi, false)) = self.pulse_now() {
            for i in (0..24).rev() {
                let Some((x, y)) = Self::drop_at(pk, phi - i as f32 * TRAIL_DT / (3.0 * PULSE)) else { continue };
                let f = 1.0 - i as f32 / 24.0;
                if i == 0 {
                    radial_glow(cv, sx(x), sy(y), 9.0 * k, &[(0.0, white), (0.4, [255, 255, 255, 140]), (1.0, [255, 255, 255, 0])]);
                    fill_circle(cv, sx(x), sy(y), 3.2 * k, white);
                } else {
                    fill_circle(cv, sx(x), sy(y), 2.6 * f * k, [255, 255, 255, (f * f * 200.0) as u8]);
                }
            }
        }

        // barra de progresso (320x16 abaixo da animação)
        let (bx, by) = (sx(BAR_X).round() as i32, sy(BAR_Y).round() as i32);
        let (bw, bh) = ((BAR_W * k).round() as i32, (BAR_H * k).round() as i32);
        fill_rect(cv, bx, by, bw, bh, [255, 255, 255, 51]);
        fill_rect(cv, bx + 1, by + 1, bw - 2, bh - 2, [255, 255, 255, 26]);
        let pad = (3.0 * k).round() as i32;
        let (tx, ty, tw, th) = (bx + pad, by + pad, bw - 2 * pad, bh - 2 * pad);
        let p = self.progress();
        let fill_w = (tw as f32 * p / 100.0).round() as i32;
        if fill_w > 0 { fill_rect(cv, tx, ty, fill_w, th, white); }
        // a ponta acende quando a gota chega
        if let Some((_, phi, false)) = self.pulse_now() {
            if (DROP_IN..BAR_DONE + 0.1).contains(&phi) {
                let g = 1.0 - (phi - DROP_IN) / (BAR_DONE + 0.1 - DROP_IN);
                glow_gain(cv, (tx + fill_w) as f32, (ty + th / 2) as f32, 14.0 * k, &[(0.0, 255), (0.4, 120), (1.0, 0)], g);
            }
        }
        let text = alloc::format!("{}%", self.percent());
        let scale = ((3.0 * k).round() as i32).max(1);
        let text_w = text.len() as i32 * 6 * scale - scale;
        draw_text(cv, &text, bx + (bw - text_w) / 2, by + bh + (12.0 * k).round() as i32, scale, [255, 255, 255, 230]);

        // apagar suavemente no fim
        if t > T_FULL + T_HOLD {
            let keep = 1.0 - clamp01((t - T_FULL - T_HOLD) / T_FADE);
            for p in cv.px.iter_mut() {
                let ch = |sh: u32| (((*p >> sh) & 0xFF) as f32 * keep) as u32;
                *p = 0xFF00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &mut BootAnim, secs: f32, step: f32) { let mut t = 0.0; while t < secs - 1e-6 { a.update(step); t += step; } }
    fn ready_anim(w: usize, h: usize) -> BootAnim { let mut a = BootAnim::new(w, h); a.set_ready(); a }

    #[test]
    fn the_choreography_runs_in_order_and_ends_at_its_own_time() {
        let mut a = ready_anim(1024, 768);
        let mut seen = alloc::vec::Vec::new();
        let mut n = 0;
        while !a.done() {
            if seen.last() != Some(&a.phase()) { seen.push(a.phase()); }
            a.update(1.0 / 60.0);
            n += 1;
            assert!(n < 2000);
        }
        assert_eq!(seen, [Phase::Orbit, Phase::Dive, Phase::Fusion, Phase::Pulses, Phase::Hold, Phase::Fade]);
        let secs = n as f32 / 60.0;
        assert!((secs - T_END).abs() < 0.05, "dura o tempo dela: {secs} s (T_END {T_END})");
        assert!((7.0..8.0).contains(&T_END), "{T_END}");
        assert_eq!(a.percent(), 100);
    }

    #[test]
    fn comets_do_exactly_one_lap_and_then_meet_in_the_middle() {
        for o in COMETS.iter() {
            let p0 = comet_pos(o, 0.0).unwrap();
            let p1 = comet_pos(o, T_ORBIT).unwrap();
            assert!((p0.0 - p1.0).abs() < 0.01 && (p0.1 - p1.1).abs() < 0.01, "uma volta inteira volta ao ponto de partida");
            let half = comet_pos(o, RAMP + (T_ORBIT - RAMP) * 0.4).unwrap();
            assert!(((half.0 - p0.0).powi(2) + (half.1 - p0.1).powi(2)).sqrt() > 50.0, "no meio da volta esta longe da partida");
            let near = comet_pos(o, T_HIT - 0.01).unwrap();
            assert!(((near.0 - CX).powi(2) + (near.1 - CY).powi(2)).sqrt() < 2.0, "chega ao centro no choque: {near:?}");
            assert!(comet_pos(o, T_HIT).is_none(), "depois do choque o cometa nao existe mais");
        }
        // partem do repouso: o primeiro quadro e quase igual ao poster
        let a = comet_pos(&COMETS[0], 0.0).unwrap();
        let b = comet_pos(&COMETS[0], 1.0 / 60.0).unwrap();
        assert!(((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() < 0.05);
        // e giram em sentidos opostos
        assert!(COMETS[0].dir * COMETS[1].dir < 0.0);
    }

    #[test]
    fn the_bar_is_fed_by_the_pulses_and_the_planet_runs_out_at_100() {
        let mut a = ready_anim(1024, 768);
        let mut last = 0.0f32;
        let (mut big, mut prev_r) = (0.0f32, 0.0f32);
        let mut shrinking_steps = 0;
        while !a.done() {
            a.update(1.0 / 120.0);
            let p = a.progress();
            assert!(p + 1e-4 >= last, "a barra nunca volta: {last} -> {p}");
            last = p;
            let (r, _) = a.planet();
            if a.phase() == Phase::Fusion { big = big.max(r); }
            if a.phase() == Phase::Pulses && r < prev_r { shrinking_steps += 1; }
            prev_r = r;
        }
        assert!(big >= PLANET_R, "a fusao incha o nucleo ate o planeta: {big}");
        assert!(shrinking_steps > 50, "o planeta diminui enquanto alimenta a barra");
        // no choque a barra esta em 40%; cada batida da 15%
        let mut a = ready_anim(1024, 768);
        run(&mut a, T_HIT + 0.1, 0.01);
        assert_eq!(a.percent(), 40);
        for k in 0..PULSES {
            let mut b = ready_anim(1024, 768);
            run(&mut b, T_PULSES + k as f32 * PULSE + DROP_IN * PULSE - 0.02, 0.005);
            assert_eq!(b.percent(), 40 + 15 * k as u32, "antes de a gota {k} chegar");
            run(&mut b, (BAR_DONE - DROP_IN) * PULSE + 0.03, 0.005);
            assert_eq!(b.percent(), 40 + 15 * (k as u32 + 1), "depois da gota {k}");
        }
        // o planeta se apaga exatamente quando a barra chega a 100%
        let mut c = ready_anim(1024, 768);
        run(&mut c, T_FULL - 0.05, 0.005);
        assert!(c.percent() < 100 && c.planet().0 > 0.0);
        run(&mut c, 0.06, 0.005);
        assert_eq!(c.percent(), 100);
        assert!(c.planet().0 < 0.05, "{}", c.planet().0);
    }

    #[test]
    fn a_slow_frame_slows_the_scene_instead_of_skipping_it() {
        let mut a = ready_anim(320, 240);
        a.update(5.0); // um travamento de 5 s
        assert!(a.time() <= MAX_STEP + 1e-6, "{}", a.time());
        assert_eq!(a.phase(), Phase::Orbit);
    }

    #[test]
    fn without_the_shell_ready_it_beats_at_85_and_then_finishes_the_last_beat_whole() {
        let mut a = BootAnim::new(640, 480);
        run(&mut a, 20.0, 1.0 / 60.0);
        assert_eq!(a.phase(), Phase::Waiting);
        assert_eq!(a.percent(), 85);
        assert!(!a.done());
        // batendo: o raio muda enquanto espera
        let mut rs = alloc::vec::Vec::new();
        for _ in 0..42 { a.update(1.0 / 60.0); rs.push(a.planet().0); }
        let (lo, hi) = rs.iter().fold((f32::MAX, 0.0f32), |(l, h), &r| (l.min(r), h.max(r)));
        assert!(hi > lo * 1.15, "pulsa esperando: {lo}..{hi}");
        a.set_ready();
        let mut n = 0;
        while a.phase() == Phase::Waiting { a.update(1.0 / 60.0); n += 1; assert!(n <= 45, "a batida de espera termina"); }
        assert!((a.time() - T_WAIT).abs() < 0.03, "continua do comeco da ultima batida: {}", a.time());
        while !a.done() { a.update(1.0 / 60.0); }
        assert_eq!(a.percent(), 100);
        // pronto antes: nunca espera
        let mut b = BootAnim::new(640, 480);
        run(&mut b, 2.0, 1.0 / 60.0);
        b.set_ready();
        while !b.done() { assert_ne!(b.phase(), Phase::Waiting); b.update(1.0 / 60.0); }
    }

    fn lum(cv: &Canvas, x0: usize, y0: usize, w: usize, h: usize) -> u64 {
        let mut s = 0u64;
        for y in y0..y0 + h { for x in x0..x0 + w { s += (cv.px[y * cv.w + x] & 0xFF) as u64; } }
        s
    }

    #[test]
    fn first_frame_is_the_kernel_poster_and_the_scene_is_centered() {
        let a = ready_anim(1024, 768);
        let mut cv = Canvas::new(1024, 768);
        a.render(&mut cv);
        assert!(cv.px.iter().all(|p| p >> 24 == 0xFF));
        assert_eq!(cv.px[0] & 0xFFFFFF, 0x050505);
        let k = a.k;
        assert!((a.ox + 250.0 * k - 512.0).abs() < 1.0 && (a.oy + 260.0 * k - 384.0).abs() < 1.0, "palco centrado na tela");
        let at = |x: f32, y: f32| cv.px[(a.oy + y * k) as usize * 1024 + (a.ox + x * k) as usize] & 0xFF;
        assert!(at(CX, CY) > 0xF0, "nucleo claro");
        for o in COMETS.iter() { let (x, y) = comet_pos(o, 0.0).unwrap(); assert!(at(x, y) > 0xF0, "cabeca do cometa em {x},{y}"); }
        // barra vazia (0%) e o texto embaixo
        let by = (a.oy + (BAR_Y + 8.0) * k) as usize;
        assert!((cv.px[by * 1024 + (a.ox + 200.0 * k) as usize] & 0xFF) < 0x70, "barra vazia");
        assert!(lum(&cv, (a.ox + 230.0 * k) as usize, (a.oy + 458.0 * k) as usize, (40.0 * k) as usize, (21.0 * k) as usize) > 20_000, "texto 0%");
    }

    #[test]
    fn fusion_flashes_and_the_end_is_black() {
        let mut a = ready_anim(640, 480);
        run(&mut a, T_HIT - 0.3, 1.0 / 60.0);
        let mut cv = Canvas::new(640, 480);
        a.render(&mut cv);
        let before = lum(&cv, 0, 0, 640, 300);
        run(&mut a, 0.36, 1.0 / 60.0);
        a.render(&mut cv);
        let flash = lum(&cv, 0, 0, 640, 300);
        assert!(flash > before + before / 3, "clarao da fusao: {before} -> {flash}");
        while !a.done() { a.update(1.0 / 60.0); }
        a.render(&mut cv);
        assert!(cv.px.iter().all(|p| p & 0xFFFFFF == 0), "no fim a tela fica preta para a interface");
    }

    #[test]
    fn renders_at_any_size_through_every_phase() {
        for (w, h) in [(64, 64), (200, 120), (500, 520), (1024, 768), (1800, 1200)] {
            let mut a = ready_anim(w, h);
            let mut cv = Canvas::new(w, h);
            while !a.done() { a.update(0.25); a.render(&mut cv); }
        }
    }

    /// `BOOTANIM_DUMP=/pasta cargo test -p fer-core bootanim::tests::dump` grava quadros PPM para olhar a cena.
    #[test]
    fn dump() {
        let Ok(dir) = std::env::var("BOOTANIM_DUMP") else { return };
        let (w, h) = (1800, 1200);
        let mut a = ready_anim(w, h);
        let mut cv = Canvas::new(w, h);
        let mut next = 0.0f32;
        let mut n = 0;
        loop {
            if a.time() >= next - 1e-4 || a.done() {
                a.render(&mut cv);
                let mut out = std::format!("P6\n{} {}\n255\n", w, h).into_bytes();
                for p in &cv.px { out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
                std::fs::write(std::format!("{dir}/f{n:03}_{:05.2}.ppm", a.time()), out).unwrap();
                n += 1;
                next += 0.1;
            }
            if a.done() { break; }
            a.update(1.0 / 60.0);
        }
    }
}
