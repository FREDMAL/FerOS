//! C32: os controles próprios do estilo FerStyle (o espécime "FERSTYLE"): chave azul ligada e vermelha desligada,
//! controle deslizante com o botão brilhando, botões redondos coloridos da janela e a faixa de arco-íris.
//! No estilo Fer nada daqui é usado (o desenho de sempre continua igual).
use super::*;
use crate::theme::{self, fs};

/// A faixa de arco-íris (gradiente horizontal) dentro de `r`, desenhada sem o mapa de cores.
pub(super) fn rainbow_line(cv: &mut Canvas, r: Rect) {
    if r.w <= 1.0 || r.h <= 0.0 { return; }
    let raw = cv.raw;
    cv.raw = true;
    let n = ((r.w / 6.0) as usize).clamp(8, 160);
    let sw = r.w / n as f32;
    for i in 0..n {
        let c = theme::rainbow((i as f32 + 0.5) / n as f32);
        cv.rrect(Rect::new(r.x + i as f32 * sw, r.y, sw + 0.6, r.h), 0.0, Paint::Solid(c), 1.0);
    }
    cv.raw = raw;
}

/// Chave do FerStyle: trilho azul com o botão à direita (ligada) ou vermelho com o botão à esquerda (desligada),
/// botão branco com sombra e um brilho da cor do trilho.
pub(super) fn ferstyle_toggle(cv: &mut Canvas, cx: f32, cy: f32, on: bool, locked: bool, u: f32) {
    let (tw, th) = (48.0 * u, 26.0 * u);
    let r = Rect::new(cx - tw * 0.5, cy - th * 0.5, tw, th);
    let a = if locked { 0.4 } else { 1.0 };
    let raw = cv.raw;
    cv.raw = true;
    let (c1, c2) = if on { (rgb(0x3d, 0x9a, 0xff), fs::BLUE) } else { (rgb(0xff, 0x6a, 0x60), fs::RED) };
    if !locked { cv.glow(cx, cy, tw * 0.75, th * 1.1, fade(c2, 0.28)); }
    cv.rrect(r, th * 0.5, Paint::VGrad(c1, c2), a);
    cv.rrect_stroke(r, th * 0.5, 1.0 * u, argb((70.0 * a) as u8, 255, 255, 255));
    let kx = if on { r.x + tw - th * 0.5 } else { r.x + th * 0.5 };
    let kr = th * 0.5 - 3.0 * u;
    cv.circle(kx, cy + 1.2 * u, kr + 0.8 * u, Paint::Solid(argb((70.0 * a) as u8, 0, 0, 0)), 1.0);
    cv.circle(kx, cy, kr, Paint::VGrad(WHITE, rgb(0xe6, 0xe6, 0xea)), a);
    cv.raw = raw;
}

/// Controle deslizante: no FerStyle o trilho cinza, a parte cheia em gradiente azul e o botão branco com brilho
/// azul; no Fer, o de sempre (trilho, parte cheia na cor de destaque e o botão branco).
pub(super) fn style_slider(cv: &mut Canvas, t: Rect, f: f32, u: f32) {
    let f = f.clamp(0.0, 1.0);
    let kx = t.x + t.w * f;
    if theme::ferstyle() {
        let raw = cv.raw;
        cv.raw = true;
        cv.rrect(t, t.h * 0.5, Paint::Solid(fs::DARK_GRAY), 1.0);
        if f > 0.0 { cv.rrect(Rect::new(t.x, t.y, (t.w * f).max(t.h), t.h), t.h * 0.5, Paint::VGrad(rgb(0x4d, 0xa3, 0xff), fs::BLUE), 1.0); }
        let kr = (t.h * 1.35).max(9.0 * u);
        cv.glow(kx, t.cy(), kr * 2.4, kr * 2.4, fade(fs::BLUE, 0.45));
        cv.circle(kx, t.cy(), kr, Paint::VGrad(WHITE, rgb(0xe8, 0xe8, 0xec)), 1.0);
        cv.ring(kx, t.cy(), kr - 0.5 * u, 1.2 * u, fade(fs::BLUE, 0.85));
        cv.raw = raw;
    } else {
        cv.rrect(t, t.h * 0.5, Paint::Solid(rgb(0x3a, 0x40, 0x4c)), 1.0);
        cv.rrect(Rect::new(t.x, t.y, (t.w * f).max(1.0), t.h), t.h * 0.5, Paint::Solid(ACCENT), 1.0);
        cv.circle(kx, t.cy(), (t.h * 1.25).max(8.0 * u), Paint::Solid(WHITE), 1.0);
    }
}

/// Um botão redondo da janela no FerStyle (vermelho fecha, cinza volta, amarelo e verde nos outros), com o glifo.
pub(super) fn round_button(cv: &mut Canvas, cx: f32, cy: f32, rad: f32, c: Color, glyph: u8, u: f32) {
    let raw = cv.raw;
    cv.raw = true;
    let hi = lerp_color(c, WHITE, 0.25);
    cv.circle(cx, cy + 1.0 * u, rad + 0.6 * u, Paint::Solid(argb(90, 0, 0, 0)), 1.0);
    cv.circle(cx, cy, rad, Paint::VGrad(hi, c), 1.0);
    cv.ring(cx, cy, rad - 0.4 * u, 0.9 * u, argb(70, 255, 255, 255));
    let k = rad * 0.42;
    let gc = argb(230, 255, 255, 255);
    match glyph {
        1 => { cv.line(cx - k, cy - k, cx + k, cy + k, 1.9 * u, gc); cv.line(cx + k, cy - k, cx - k, cy + k, 1.9 * u, gc); }
        2 => cv.polyline(&[(cx + k * 0.45, cy - k), (cx - k * 0.55, cy), (cx + k * 0.45, cy + k)], 2.1 * u, gc),
        3 => cv.line(cx - k, cy, cx + k, cy, 1.9 * u, gc),
        _ => {}
    }
    cv.raw = raw;
}

/// Os quatro botões da janela do espécime (vermelho, cinza, amarelo, verde), para a prévia do estilo; no Fer, o
/// voltar e o X de sempre.
pub(super) fn window_buttons_preview(cv: &mut Canvas, x: f32, cy: f32, u: f32) {
    if theme::ferstyle() {
        let r = 7.0 * u;
        for (i, c) in [fs::RED, fs::MID_GRAY, fs::YELLOW, fs::GREEN].iter().enumerate() {
            round_button(cv, x + i as f32 * (2.0 * r + 5.0 * u) + r, cy, r, *c, 0, u);
        }
    } else {
        let k = 5.0 * u;
        cv.polyline(&[(x + 8.0 * u, cy - k), (x + 3.0 * u, cy), (x + 8.0 * u, cy + k)], 2.0 * u, TEXT);
        let cx = x + 50.0 * u;
        cv.line(cx - k, cy - k, cx + k, cy + k, 2.0 * u, TEXT);
        cv.line(cx + k, cy - k, cx - k, cy + k, 2.0 * u, TEXT);
    }
}

/// Botão de controle deslizante do FerStyle: brilho da cor, botão branco e anel da cor (o "knob" que brilha do
/// espécime). `cor` é a da parte cheia (azul no brilho, vermelho-alaranjado no volume).
pub(super) fn glow_knob(cv: &mut Canvas, kx: f32, ky: f32, r: f32, cor: Color, u: f32) {
    let raw = cv.raw;
    cv.raw = true;
    cv.glow(kx, ky, r * 2.3, r * 2.3, fade(cor, 0.5));
    cv.circle(kx, ky + 1.0 * u, r + 0.8 * u, Paint::Solid(argb(80, 0, 0, 0)), 1.0);
    cv.circle(kx, ky, r, Paint::VGrad(WHITE, rgb(0xe6, 0xe6, 0xea)), 1.0);
    cv.ring(kx, ky, r - 0.6 * u, 1.4 * u, fade(cor, 0.9));
    cv.raw = raw;
}

/// Trilho de controle deslizante do FerStyle (cinza escuro, a parte cheia em gradiente da cor).
pub(super) fn ferstyle_track(cv: &mut Canvas, t: Rect, f: f32, cor: Color) {
    let raw = cv.raw;
    cv.raw = true;
    cv.rrect(t, t.h * 0.5, Paint::Solid(fs::DARK_GRAY), 1.0);
    if f > 0.0 { cv.rrect(Rect::new(t.x, t.y, (t.w * f.clamp(0.0, 1.0)).max(t.h), t.h), t.h * 0.5, Paint::VGrad(lerp_color(cor, WHITE, 0.3), cor), 1.0); }
    cv.raw = raw;
}
/// A cor do volume no FerStyle (o controle vermelho-alaranjado do espécime).
pub(super) const FS_VOLUME: Color = rgb(0xff, 0x5e, 0x3a);
