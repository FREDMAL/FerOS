//! Ícones procedurais no estilo MeeGo Harmattan: quadrados arredondados com
//! gradiente, brilho de vidro no topo e glifos brancos desenhados por código.

use alloc::{string::ToString, vec, vec::Vec};
#[allow(unused_imports)]
use crate::fmath::F32Ext;
use crate::gfx::*;
use core::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AppId {
    Phone,
    Contacts,
    Search,
    Web,
    Messages,
    Mail,
    Calendar,
    Clock,
    Camera,
    Gallery,
    Music,
    Videos,
    Maps,
    Drive,
    Android,
    Accounts,
    Files,
    Notes,
    Calc,
    Settings,
    Terminal,
    Tasks,
    Feeds,
    Weather,
    Manual,
    Installer,
    /// C30: GRID8 (sinuca), aplicativo `.fer` nativo: o ícone abre `/apps/grid8.fer`.
    Grid8,
}

pub struct AppInfo {
    pub id: AppId,
    pub name: &'static str,
    pub c1: Color,
    pub c2: Color,
}

const fn ai(id: AppId, name: &'static str, c1: Color, c2: Color) -> AppInfo {
    AppInfo { id, name, c1, c2 }
}

// Ordem fixa da tela inicial: preserve os apps existentes e acrescente novos itens no final,
// para que instalações futuras apareçam nas linhas inferiores sem deslocar os primeiros ícones.
pub const APPS: [AppInfo; 27] = [
    ai(AppId::Phone, "Telefone", rgb(0x7c, 0xdc, 0x3e), rgb(0x2a, 0x84, 0x14)),
    ai(AppId::Contacts, "Contatos", rgb(0x6a, 0xa8, 0xf0), rgb(0x2a, 0x5a, 0xb0)),
    ai(AppId::Search, "Busca", rgb(0x8a, 0x90, 0xa6), rgb(0x3c, 0x40, 0x52)),
    ai(AppId::Web, "Navegador", rgb(0x3a, 0x40, 0x4e), rgb(0x0e, 0x10, 0x16)),
    ai(AppId::Messages, "Mensagens", rgb(0x78, 0xb0, 0xf8), rgb(0x34, 0x5c, 0xcc)),
    ai(AppId::Mail, "E-mail", rgb(0x62, 0x92, 0xf4), rgb(0x28, 0x48, 0xb8)),
    ai(AppId::Calendar, "Calendário", rgb(0xff, 0xff, 0xff), rgb(0xd0, 0xd0, 0xd6)),
    ai(AppId::Clock, "Relógio", rgb(0xff, 0xff, 0xff), rgb(0xd0, 0xd0, 0xd6)),
    ai(AppId::Camera, "Câmera", rgb(0x82, 0x82, 0x8a), rgb(0x2c, 0x2c, 0x32)),
    ai(AppId::Gallery, "Imagens", rgb(0xb8, 0x72, 0xf0), rgb(0x66, 0x28, 0xb4)),
    ai(AppId::Music, "Música", rgb(0xff, 0x62, 0xd0), rgb(0xae, 0x18, 0x88)),
    ai(AppId::Videos, "Vídeos", rgb(0xc8, 0x66, 0xf4), rgb(0x78, 0x2c, 0xc8)),
    ai(AppId::Maps, "Mapas", rgb(0x68, 0xc4, 0x56), rgb(0x28, 0x7c, 0x30)),
    ai(AppId::Drive, "Dirigir", rgb(0x46, 0xb4, 0x46), rgb(0x1c, 0x66, 0x2a)),
    ai(AppId::Android, "Apps APK", rgb(0x5c, 0xd0, 0x8a), rgb(0x1a, 0x78, 0x4c)),
    ai(AppId::Accounts, "Contas", rgb(0x5a, 0x9c, 0xf4), rgb(0x24, 0x4c, 0xb0)),
    ai(AppId::Files, "Arquivos", rgb(0xff, 0xba, 0x48), rgb(0xd6, 0x78, 0x10)),
    ai(AppId::Notes, "Texto", rgb(0xff, 0xe8, 0x62), rgb(0xe0, 0xae, 0x1c)),
    ai(AppId::Calc, "Calculadora", rgb(0x3a, 0x3c, 0x46), rgb(0x16, 0x17, 0x1c)),
    ai(AppId::Settings, "Config.", rgb(0xa6, 0xa6, 0xae), rgb(0x44, 0x44, 0x4c)),
    ai(AppId::Terminal, "Terminal", rgb(0x34, 0x34, 0x3c), rgb(0x0c, 0x0c, 0x10)),
    ai(AppId::Installer, "Instalador", rgb(0xff, 0xb0, 0x40), rgb(0xc4, 0x5a, 0x00)),
    ai(AppId::Tasks, "Monitor", rgb(0x4c, 0xd9, 0xa4), rgb(0x12, 0x7a, 0x62)),
    ai(AppId::Feeds, "Feeds", rgb(0xff, 0xa8, 0x44), rgb(0xe0, 0x58, 0x10)),
    ai(AppId::Weather, "Clima", rgb(0x62, 0xcc, 0xfa), rgb(0x1e, 0x74, 0xd0)),
    ai(AppId::Manual, "Manual", rgb(0xcc, 0xcc, 0xd6), rgb(0x6c, 0x6c, 0x78)),
    ai(AppId::Grid8, "GRID8", rgb(0x3a, 0x8c, 0x5a), rgb(0x16, 0x4a, 0x2c)),
];

/// C30: apps de ícone que são pacotes `.fer` (o ícone pede ao laço principal para iniciar o processo).
pub fn fer_package(id: AppId) -> Option<&'static str> { match id { AppId::Grid8 => Some("/apps/grid8.fer"), _ => None } }

pub fn info(id: AppId) -> &'static AppInfo {
    APPS.iter().find(|a| a.id == id).unwrap()
}

/// Dados dinâmicos usados por alguns ícones (calendário e relógio).
#[derive(Clone, Copy)]
pub struct IconCtx {
    pub hour: f32,
    pub min: f32,
    pub sec: f32,
    pub day: u32,
    pub wday: &'static str,
}

/// C32: o gradiente de cada ícone no estilo FerStyle (do espécime: Arquivos amarelo, Navegador azul, Config. cinza,
/// Música vermelho, Monitor roxo, Terminal escuro com borda violeta, Câmera arco-íris) e a cor da borda brilhante.
pub fn ferstyle_colors(id: AppId) -> (Color, Color, Color) {
    let h = |x: u32| rgb((x >> 16) as u8, (x >> 8) as u8, x as u8);
    let (a, b) = match id {
        AppId::Phone => (0x5ee46e, 0x1a9a3a),
        AppId::Contacts => (0xffb340, 0xff6a00),
        AppId::Search => (0x9a9a9e, 0x4a4a4a),
        AppId::Web => (0x4aa8ff, 0x0058e0),
        AppId::Messages => (0x62ef80, 0x1fb84a),
        AppId::Mail => (0x5ac8fa, 0x007aff),
        AppId::Calendar | AppId::Clock => (0xffffff, 0xdcdcdc),
        AppId::Camera => (0x3a3a3c, 0x111111),
        AppId::Gallery => (0xff4f7b, 0x9c27b0),
        AppId::Music => (0xff6a5f, 0xd7001a),
        AppId::Videos => (0xc65ce0, 0x7b1fa2),
        AppId::Maps => (0x6fdc4a, 0x0f9a4a),
        AppId::Drive => (0x3ad868, 0x1c7a34),
        AppId::Android => (0x48e090, 0x0f9d58),
        AppId::Accounts => (0x6cb8ff, 0x0a60d8),
        AppId::Files => (0xffdc3a, 0xffa200),
        AppId::Notes => (0xffe866, 0xffc000),
        AppId::Calc => (0x4a4a4a, 0x161616),
        AppId::Settings => (0xbcbcc0, 0x5e5e62),
        AppId::Terminal => (0x2c2c2e, 0x000000),
        AppId::Installer => (0xffb84a, 0xff7a00),
        AppId::Tasks => (0xc066f4, 0x7a22e0),
        AppId::Feeds => (0xffa020, 0xff3b30),
        AppId::Weather => (0x6ad6ff, 0x0a84ff),
        AppId::Manual => (0x7472f0, 0x3a38b0),
        AppId::Grid8 => (0x38d66a, 0x0b6e2e),
    };
    let border = match id { AppId::Terminal => h(0xb36bff), AppId::Calendar | AppId::Clock => h(0xffffff), _ => lerp_color(h(a), WHITE, 0.5) };
    (h(a), h(b), border)
}

pub fn draw_icon(c: &mut Canvas, f: &mut Fonts, id: AppId, r: Rect, alpha: f32, press: f32, ic: &IconCtx) {
    let fs = crate::theme::ferstyle() && !c.raw;
    let a0 = info(id);
    let fsc = ferstyle_colors(id);
    let ai_fs = AppInfo { id, name: a0.name, c1: fsc.0, c2: fsc.1 };
    let a = if fs { &ai_fs } else { a0 };
    let s = r.w;
    let rad = s * 0.225;
    c.shadow(r, rad, s * 0.07, s * 0.05, argb((130.0 * alpha) as u8, 0, 0, 0));
    if fs {
        // C32: ladrilho "squircle" com o gradiente vivo do FerStyle (sem passar pelo mapa de cores), brilho e borda
        c.raw = true;
        let rad = crate::theme::radius(rad, s, s);
        c.rrect(r, rad, Paint::VGrad(a.c1, a.c2), alpha);
        if id == AppId::Camera {
            // a lente arco-íris: faixas de cor por baixo do vidro
            let saved = c.get_clip();
            let n = 7;
            for k in 0..n {
                let y0 = r.y + r.h * k as f32 / n as f32;
                c.set_clip_raw(saved);
                c.clip_intersect(Rect::new(r.x, y0, r.w, r.h / n as f32 + 1.0));
                let t0 = k as f32 / n as f32;
                c.rrect(r.inset(s * 0.015), rad * 0.95, Paint::VGrad(crate::theme::rainbow(t0), crate::theme::rainbow(t0 + 1.0 / n as f32)), alpha * 0.92);
            }
            c.set_clip_raw(saved);
        }
        let g = Rect::new(r.x + s * 0.04, r.y + s * 0.03, s * 0.92, s * 0.46);
        c.rrect(g, rad * 0.85, Paint::VGrad(argb(80, 255, 255, 255), argb(0, 255, 255, 255)), alpha);
        c.rrect_stroke(r.inset(s * 0.012), rad - s * 0.012, (s * 0.022).max(1.0), fade(fsc.2, alpha * 0.85));
        c.raw = false;
    } else {
        c.rrect(r, rad, Paint::VGrad(a.c1, a.c2), alpha);
        // brilho de vidro
        let g = Rect::new(r.x + s * 0.03, r.y + s * 0.03, s * 0.94, s * 0.5);
        c.rrect(g, rad * 0.8, Paint::VGrad(argb(110, 255, 255, 255), argb(8, 255, 255, 255)), alpha);
        c.rrect_stroke(r, rad, 1.0, argb((60.0 * alpha) as u8, 255, 255, 255));
    }

    let saved = c.get_clip();
    c.clip_intersect(r);
    let cx = r.cx();
    let cy = r.cy();
    let p = |x: f32, y: f32| (cx + x * s, cy + y * s);
    let wc = fade(WHITE, alpha * 0.97);
    let base = lerp_color(a.c1, a.c2, 0.55);
    match id {
        AppId::Phone => {
            let (ax, ay) = p(0.1, -0.1);
            c.arc(ax, ay, 0.3 * s, 95f32.to_radians(), 175f32.to_radians(), 0.13 * s, wc);
        }
        AppId::Contacts => {
            let (hx, hy) = p(0.0, -0.1);
            c.circle(hx, hy, 0.13 * s, Paint::Solid(wc), 1.0);
            c.rrect(Rect::new(cx - 0.25 * s, cy + 0.07 * s, 0.5 * s, 0.34 * s), 0.16 * s, Paint::Solid(wc), 1.0);
        }
        AppId::Search => {
            let (lx, ly) = p(-0.06, -0.06);
            c.circle(lx, ly, 0.19 * s, Paint::Solid(argb(60, 180, 210, 255)), alpha);
            c.ring(lx, ly, 0.19 * s, 0.07 * s, wc);
            let (x0, y0) = p(0.08, 0.08);
            let (x1, y1) = p(0.26, 0.26);
            c.line(x0, y0, x1, y1, 0.1 * s, wc);
        }
        AppId::Web => {
            c.ring(cx, cy, 0.27 * s, 0.045 * s, wc);
            let pts: Vec<(f32, f32)> = (0..=28)
                .map(|i| {
                    let t = i as f32 / 28.0 * TAU;
                    (cx + 0.12 * s * t.cos(), cy + 0.27 * s * t.sin())
                })
                .collect();
            c.polyline(&pts, 0.04 * s, wc);
            c.line(cx - 0.27 * s, cy, cx + 0.27 * s, cy, 0.04 * s, wc);
            for dy in [-0.13f32, 0.13] {
                let hw = (0.27f32.powi(2) - dy * dy).sqrt();
                c.line(cx - hw * s, cy + dy * s, cx + hw * s, cy + dy * s, 0.035 * s, wc);
            }
        }
        AppId::Messages => {
            c.rrect(Rect::new(cx - 0.29 * s, cy - 0.24 * s, 0.58 * s, 0.38 * s), 0.14 * s, Paint::Solid(wc), 1.0);
            c.tri(p(-0.13, 0.1), p(-0.17, 0.3), p(0.03, 0.1), wc);
            for dx in [-0.12f32, 0.0, 0.12] {
                let (x, y) = p(dx, -0.05);
                c.circle(x, y, 0.035 * s, Paint::Solid(fade(base, alpha)), 1.0);
            }
        }
        AppId::Mail => {
            c.text(f, Weight::Semi, s * 0.66, "@", cx, cy - s * 0.43, Align::Center, wc);
        }
        AppId::Calendar => {
            c.text(f, Weight::Semi, s * 0.15, ic.wday, cx, cy - s * 0.36, Align::Center, fade(rgb(0x90, 0x90, 0x98), alpha));
            c.text(f, Weight::Semi, s * 0.52, &ic.day.to_string(), cx, cy - s * 0.27, Align::Center, fade(rgb(0xe4, 0x30, 0x2a), alpha));
        }
        AppId::Clock => {
            let dark = fade(rgb(0x50, 0x50, 0x58), alpha);
            for k in 0..12 {
                let ang = k as f32 / 12.0 * TAU;
                let (r0, r1) = if k % 3 == 0 { (0.32, 0.4) } else { (0.36, 0.4) };
                c.line(cx + ang.cos() * r0 * s, cy + ang.sin() * r0 * s, cx + ang.cos() * r1 * s, cy + ang.sin() * r1 * s, 0.025 * s, dark);
            }
            let hang = (ic.hour % 12.0 + ic.min / 60.0) / 12.0 * TAU - PI / 2.0;
            let mang = (ic.min + ic.sec / 60.0) / 60.0 * TAU - PI / 2.0;
            c.line(cx, cy, cx + hang.cos() * 0.2 * s, cy + hang.sin() * 0.2 * s, 0.05 * s, dark);
            c.line(cx, cy, cx + mang.cos() * 0.3 * s, cy + mang.sin() * 0.3 * s, 0.035 * s, dark);
            c.circle(cx, cy, 0.035 * s, Paint::Solid(fade(rgb(0xe4, 0x30, 0x2a), alpha)), 1.0);
        }
        AppId::Camera => {
            c.circle(cx, cy, 0.27 * s, Paint::Solid(fade(rgb(0x26, 0x26, 0x2a), alpha)), 1.0);
            c.ring(cx, cy, 0.27 * s, 0.075 * s, fade(rgb(0xea, 0xea, 0xee), alpha));
            c.circle(cx, cy, 0.12 * s, Paint::VGrad(fade(rgb(0x70, 0x70, 0x84), alpha), fade(rgb(0x20, 0x20, 0x2c), alpha)), 1.0);
            c.circle(cx - 0.05 * s, cy - 0.06 * s, 0.035 * s, Paint::Solid(argb(200, 255, 255, 255)), alpha);
        }
        AppId::Gallery => {
            let mut v = Vec::new();
            for i in 0..10 {
                let ang = i as f32 / 10.0 * TAU - PI / 2.0;
                let rr = if i % 2 == 0 { 0.3 } else { 0.125 };
                v.push((cx + ang.cos() * rr * s, cy + 0.02 * s + ang.sin() * rr * s));
            }
            let tris: Vec<Vec<(f32, f32)>> = (0..10)
                .map(|i| {
                    let (a, b) = (v[i], v[(i + 1) % 10]);
                    let cc = (cx, cy + 0.02 * s);
                    let area = (a.0 - cc.0) * (b.1 - cc.1) - (a.1 - cc.1) * (b.0 - cc.0);
                    if area > 0.0 { vec![cc, a, b] } else { vec![cc, b, a] }
                })
                .collect();
            c.polys(&tris, wc, 1.0);
        }
        AppId::Music => {
            let (h1x, h1y) = p(-0.14, 0.2);
            let (h2x, h2y) = p(0.16, 0.14);
            c.circle(h1x, h1y, 0.09 * s, Paint::Solid(wc), 1.0);
            c.circle(h2x, h2y, 0.09 * s, Paint::Solid(wc), 1.0);
            let (a0, a1) = (p(-0.06, 0.2), p(-0.06, -0.2));
            c.line(a0.0, a0.1, a1.0, a1.1, 0.05 * s, wc);
            let (b0, b1) = (p(0.24, 0.14), p(0.24, -0.26));
            c.line(b0.0, b0.1, b1.0, b1.1, 0.05 * s, wc);
            c.polys(&[vec![p(-0.08, -0.2), p(0.26, -0.28), p(0.26, -0.14), p(-0.08, -0.06)]], wc, 1.0);
        }
        AppId::Videos => {
            c.tri(p(-0.12, -0.21), p(0.23, 0.0), p(-0.12, 0.21), wc);
        }
        AppId::Maps => {
            c.ring(cx, cy, 0.3 * s, 0.04 * s, fade(WHITE, alpha * 0.9));
            c.tri(p(0.0, -0.25), p(-0.09, 0.0), p(0.09, 0.0), fade(rgb(0xe8, 0x40, 0x2c), alpha));
            c.tri(p(0.0, 0.25), p(-0.09, 0.0), p(0.09, 0.0), wc);
            c.circle(cx, cy, 0.03 * s, Paint::Solid(fade(base, alpha)), 1.0);
        }
        AppId::Drive => {
            c.polys(&[vec![p(-0.21, -0.02), p(-0.13, -0.19), p(0.13, -0.19), p(0.21, -0.02)]], wc, 1.0);
            c.rrect(Rect::new(cx - 0.31 * s, cy - 0.04 * s, 0.62 * s, 0.22 * s), 0.07 * s, Paint::Solid(wc), 1.0);
            for dx in [-0.17f32, 0.17] {
                let (x, y) = p(dx, 0.18);
                c.circle(x, y, 0.09 * s, Paint::Solid(wc), 1.0);
                c.circle(x, y, 0.045 * s, Paint::Solid(fade(base, alpha)), 1.0);
            }
        }
        AppId::Android => {
            // pacote (cubo): losango de cima e duas faces, com uma fita
            c.polys(&[vec![p(0.0, -0.3), p(0.26, -0.15), p(0.0, 0.0), p(-0.26, -0.15)]], wc, 1.0);
            c.polys(&[vec![p(-0.26, -0.09), p(-0.02, 0.05), p(-0.02, 0.32), p(-0.26, 0.18)]], fade(WHITE, alpha * 0.78), 1.0);
            c.polys(&[vec![p(0.02, 0.05), p(0.26, -0.09), p(0.26, 0.18), p(0.02, 0.32)]], fade(WHITE, alpha * 0.55), 1.0);
        }
        AppId::Accounts => {
            let (kx, ky) = p(-0.14, -0.12);
            c.ring(kx, ky, 0.12 * s, 0.07 * s, wc);
            let (a, b) = (p(-0.06, -0.04), p(0.26, 0.28));
            c.line(a.0, a.1, b.0, b.1, 0.07 * s, wc);
            let (t0, t1) = (p(0.14, 0.16), p(0.23, 0.07));
            c.line(t0.0, t0.1, t1.0, t1.1, 0.055 * s, wc);
            let (u0, u1) = (p(0.2, 0.22), p(0.29, 0.13));
            c.line(u0.0, u0.1, u1.0, u1.1, 0.055 * s, wc);
        }
        AppId::Files => {
            c.rrect(Rect::new(cx - 0.3 * s, cy - 0.22 * s, 0.24 * s, 0.14 * s), 0.04 * s, Paint::Solid(fade(WHITE, alpha * 0.8)), 1.0);
            c.rrect(Rect::new(cx - 0.3 * s, cy - 0.14 * s, 0.6 * s, 0.38 * s), 0.06 * s, Paint::Solid(wc), 1.0);
        }
        AppId::Notes => {
            c.rrect(Rect::new(cx - 0.24 * s, cy - 0.29 * s, 0.48 * s, 0.58 * s), 0.05 * s, Paint::Solid(fade(WHITE, alpha * 0.95)), 1.0);
            for dy in [-0.14f32, -0.02, 0.1] {
                c.line(cx - 0.13 * s, cy + dy * s, cx + 0.13 * s, cy + dy * s, 0.035 * s, fade(a.c2, alpha));
            }
        }
        AppId::Calc => {
            // C20: quatro teclas (+ − × =) com o "=" roxo, sobre fundo escuro
            let (k, g) = (0.30 * s, 0.05 * s);
            let x0 = cx - k - g / 2.0;
            let y0 = cy - k - g / 2.0;
            let key = |c: &mut Canvas, col: f32, row: f32, purple: bool| {
                let r = Rect::new(x0 + col * (k + g), y0 + row * (k + g), k, k);
                let (a1, a2) = if purple { (rgb(0x9a, 0x80, 0xff), rgb(0x6a, 0x4c, 0xf0)) } else { (rgb(0x50, 0x52, 0x5e), rgb(0x34, 0x36, 0x40)) };
                c.rrect(r, 0.08 * s, Paint::VGrad(a1, a2), alpha);
                r
            };
            let lw = 0.045 * s;
            let r = key(c, 0.0, 0.0, false); // +
            c.line(r.cx() - 0.08 * s, r.cy(), r.cx() + 0.08 * s, r.cy(), lw, wc);
            c.line(r.cx(), r.cy() - 0.08 * s, r.cx(), r.cy() + 0.08 * s, lw, wc);
            let r = key(c, 1.0, 0.0, false); // −
            c.line(r.cx() - 0.08 * s, r.cy(), r.cx() + 0.08 * s, r.cy(), lw, wc);
            let r = key(c, 0.0, 1.0, false); // ×
            c.line(r.cx() - 0.06 * s, r.cy() - 0.06 * s, r.cx() + 0.06 * s, r.cy() + 0.06 * s, lw, wc);
            c.line(r.cx() + 0.06 * s, r.cy() - 0.06 * s, r.cx() - 0.06 * s, r.cy() + 0.06 * s, lw, wc);
            let r = key(c, 1.0, 1.0, true); // =
            c.line(r.cx() - 0.075 * s, r.cy() - 0.035 * s, r.cx() + 0.075 * s, r.cy() - 0.035 * s, lw, wc);
            c.line(r.cx() - 0.075 * s, r.cy() + 0.035 * s, r.cx() + 0.075 * s, r.cy() + 0.035 * s, lw, wc);
        }
        AppId::Settings => {
            for k in 0..8 {
                let ang = k as f32 / 8.0 * TAU;
                c.line(cx + ang.cos() * 0.2 * s, cy + ang.sin() * 0.2 * s, cx + ang.cos() * 0.3 * s, cy + ang.sin() * 0.3 * s, 0.1 * s, wc);
            }
            c.circle(cx, cy, 0.23 * s, Paint::Solid(wc), 1.0);
            c.circle(cx, cy, 0.1 * s, Paint::Solid(fade(base, alpha)), 1.0);
        }
        AppId::Terminal => {
            let tc = if fs { rgb(0xd0, 0x9c, 0xff) } else { rgb(0x5c, 0xf0, 0x70) };
            c.text(f, Weight::Mono, s * 0.4, ">_", cx, cy - s * 0.27, Align::Center, fade(tc, alpha));
        }
        AppId::Installer => {
            // disco com seta para baixo
            c.rrect_stroke(Rect::new(cx - 0.26 * s, cy - 0.04 * s, 0.52 * s, 0.26 * s), 0.07 * s, 0.05 * s, wc);
            c.circle(cx + 0.16 * s, cy + 0.09 * s, 0.025 * s, Paint::Solid(wc), alpha);
            c.line(cx, cy - 0.30 * s, cx, cy - 0.04 * s, 0.07 * s, wc);
            c.polyline(&[(cx - 0.11 * s, cy - 0.13 * s), (cx, cy - 0.03 * s), (cx + 0.11 * s, cy - 0.13 * s)], 0.07 * s, wc);
        }
        AppId::Tasks => {
            // gráfico de barras de atividade
            for (i, h) in [0.14f32, 0.30, 0.22, 0.38].iter().enumerate() {
                let x = -0.24 + i as f32 * 0.16;
                let (bx, by) = p(x, 0.2 - h);
                c.rrect(Rect::new(bx - 0.05 * s, by, 0.1 * s, h * s), 0.03 * s, Paint::Solid(wc), 1.0);
            }
        }
        AppId::Feeds => {
            let (dx, dy) = p(-0.2, 0.2);
            c.circle(dx, dy, 0.065 * s, Paint::Solid(wc), 1.0);
            c.arc(dx, dy, 0.2 * s, -PI / 2.0, 0.0, 0.065 * s, wc);
            c.arc(dx, dy, 0.36 * s, -PI / 2.0, 0.0, 0.065 * s, wc);
        }
        AppId::Weather => {
            let (sx, sy) = p(-0.1, -0.12);
            c.circle(sx, sy, 0.12 * s, Paint::Solid(fade(rgb(0xff, 0xd8, 0x4a), alpha)), 1.0);
            for (x, y, r2) in [(0.0, 0.1, 0.13), (0.15, 0.14, 0.095), (-0.13, 0.15, 0.085)] {
                let (x, y) = p(x, y);
                c.circle(x, y, r2 * s, Paint::Solid(wc), 1.0);
            }
            c.rrect(Rect::new(cx - 0.21 * s, cy + 0.1 * s, 0.42 * s, 0.13 * s), 0.065 * s, Paint::Solid(wc), 1.0);
        }
        AppId::Manual => {
            let (x, y) = p(0.0, -0.2);
            c.circle(x, y, 0.06 * s, Paint::Solid(wc), 1.0);
            c.rrect(Rect::new(cx - 0.055 * s, cy - 0.1 * s, 0.11 * s, 0.34 * s), 0.03 * s, Paint::Solid(wc), 1.0);
        }
        AppId::Grid8 => {
            // bola 8 sobre o feltro: sombra, esfera preta, disco branco com o 8 e o brilho
            let (bx, by) = p(0.0, 0.02);
            c.circle(bx + 0.04 * s, by + 0.06 * s, 0.29 * s, Paint::Solid(fade(BLACK, alpha * 0.35)), 1.0);
            c.circle(bx, by, 0.29 * s, Paint::Solid(fade(rgb(0x14, 0x14, 0x16), alpha)), 1.0);
            c.circle(bx - 0.05 * s, by - 0.06 * s, 0.2 * s, Paint::Solid(fade(rgb(0x2c, 0x2c, 0x30), alpha * 0.8)), 1.0);
            c.circle(bx, by - 0.01 * s, 0.13 * s, Paint::Solid(fade(rgb(0xf2, 0xee, 0xe2), alpha)), 1.0);
            c.text(f, Weight::Semi, s * 0.2, "8", bx, by - 0.115 * s, Align::Center, fade(rgb(0x14, 0x14, 0x14), alpha));
            c.circle(bx - 0.14 * s, by - 0.16 * s, 0.035 * s, Paint::Solid(fade(WHITE, alpha * 0.85)), 1.0);
        }
    }
    c.set_clip_raw(saved);
    if press > 0.0 {
        c.rrect(r, rad, Paint::Solid(BLACK), 0.35 * press);
    }
}
