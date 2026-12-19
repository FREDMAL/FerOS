//! App **Relógio** do Fer original: mostrador analógico, hora e data e cartão de alarme.
//! O alarme é só o cartão (liga/desliga): **não toca**, porque o Fer ainda não tem driver de som.
use super::*;
use core::f32::consts::{PI, TAU};

pub(super) struct ClockLay { pub cx: f32, pub cy: f32, pub rad: f32, pub ty: f32, pub card: Rect }
pub(super) fn lay(r: Rect, u: f32) -> ClockLay {
    let rad = (r.w * 0.36).min(r.h * 0.26);
    let (cx, cy) = (r.cx(), r.y + 28.0 * u + rad);
    let ty = cy + rad + 34.0 * u;
    ClockLay { cx, cy, rad, ty, card: Rect::new(r.x + 20.0 * u, ty + 112.0 * u, r.w - 40.0 * u, 72.0 * u) }
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, r: Rect, ctx: &Civil, alarm_on: bool) {
    let l = lay(r, u);
    let (cx, cy, rad) = (l.cx, l.cy, l.rad);
    let orange = rgb(0xff, 0x9f, 0x0a);
    cv.circle(cx, cy, rad + 10.0 * u, Paint::VGrad(rgb(0x24, 0x24, 0x2a), rgb(0x12, 0x12, 0x16)), 1.0);
    cv.ring(cx, cy, rad + 10.0 * u, 1.5, argb(60, 255, 255, 255));
    for k in 0..60 {
        let a = k as f32 / 60.0 * TAU - PI / 2.0;
        let major = k % 5 == 0;
        let (r0, w, col) = if major { (rad - 14.0 * u, 3.0 * u, TEXT) } else { (rad - 7.0 * u, 1.5, DIM) };
        cv.line(cx + a.cos() * r0, cy + a.sin() * r0, cx + a.cos() * (rad - 1.0), cy + a.sin() * (rad - 1.0), w, col);
    }
    let h_ang = ((ctx.hour % 12) as f32 + ctx.min as f32 / 60.0) / 12.0 * TAU - PI / 2.0;
    let m_ang = (ctx.min as f32 + ctx.sec as f32 / 60.0) / 60.0 * TAU - PI / 2.0;
    let s_ang = ctx.sec as f32 / 60.0 * TAU - PI / 2.0;
    cv.line(cx, cy, cx + h_ang.cos() * rad * 0.5, cy + h_ang.sin() * rad * 0.5, 6.0 * u, TEXT);
    cv.line(cx, cy, cx + m_ang.cos() * rad * 0.78, cy + m_ang.sin() * rad * 0.78, 4.0 * u, TEXT);
    cv.line(cx - s_ang.cos() * 18.0 * u, cy - s_ang.sin() * 18.0 * u, cx + s_ang.cos() * rad * 0.86, cy + s_ang.sin() * rad * 0.86, 2.0 * u, orange);
    cv.circle(cx, cy, 6.0 * u, Paint::Solid(orange), 1.0);
    cv.circle(cx, cy, 2.5 * u, Paint::Solid(rgb(0x0b, 0x0b, 0x0e)), 1.0);
    let t = format!("{:02}:{:02}:{:02}", ctx.hour, ctx.min, ctx.sec);
    cv.text(fonts, Weight::Light, 58.0 * u, &t, cx, l.ty, Align::Center, TEXT);
    let d = format!("{}, {}", WEEKDAYS[ctx.wday % 7], ctx.date_long());
    cv.text(fonts, Weight::Regular, 16.0 * u, &d, cx, l.ty + 72.0 * u, Align::Center, DIM);
    // cartão de alarme
    let card = l.card;
    cv.rrect(card, 18.0 * u, Paint::Solid(rgb(0x1b, 0x1b, 0x20)), 1.0);
    cv.text(fonts, Weight::Light, 34.0 * u, "06:30", card.x + 20.0 * u, card.y + 10.0 * u, Align::Left, if alarm_on { TEXT } else { DIM });
    cv.text(fonts, Weight::Regular, 13.0 * u, "Alarme · dias úteis", card.x + 22.0 * u, card.y + 49.0 * u, Align::Left, DIM);
    let sw = Rect::new(card.x + card.w - 74.0 * u, card.cy() - 16.0 * u, 54.0 * u, 32.0 * u);
    if crate::theme::ferstyle() { return super::ferstyle_toggle(cv, sw.cx(), sw.cy(), alarm_on, false, u * 1.18); }
    let k = if alarm_on { 1.0 } else { 0.0 };
    cv.rrect(sw, sw.h * 0.5, Paint::Solid(lerp_color(rgb(0x3a, 0x3a, 0x42), ACCENT, k)), 1.0);
    let kr = sw.h * 0.5 - 3.0;
    let kx = sw.x + sw.h * 0.5 + (sw.w - sw.h) * k;
    cv.circle(kx, sw.cy() + 1.5, kr, Paint::Solid(argb(70, 0, 0, 0)), 1.0);
    cv.circle(kx, sw.cy(), kr, Paint::Solid(WHITE), 1.0);
}

impl Shell {
    pub(super) fn clock_active(&self) -> bool { self.foreground() == Some(AppId::Clock) }
    pub(super) fn clock_tap(&mut self, x: f32, y: f32) {
        let l = lay(win::body_rect(self.w as f32, self.h as f32, self.u), self.u);
        if l.card.contains(x, y) { self.alarm_on = !self.alarm_on; self.dirty = true; }
    }
    pub fn alarm_on(&self) -> bool { self.alarm_on }
}
