//! Pixel art compartilhada pelas telas (porte do `art.gd`): fundo, ícones, botões do topo, logo, brilhos, menus.
use crate::font;
use crate::gfx::*;
use crate::math::*;

pub const GOLD: u32 = 0xe8b030;
pub const TEXT_DIM: u32 = 0x8a8a90;

const LOGO_ROWS: [&str; 7] = [
    ".#####.######.##.#####...####.",
    "##.....##..##.##.##..##.##..##",
    "##.....##..##.##.##..##.##..##",
    "##.###.######.##.##..##..####.",
    "##..##.##.##..##.##..##.##..##",
    "##..##.##..##.##.##..##.##..##",
    ".#####.##..##.##.#####...####.",
];
pub const LOGO_W: f32 = 30.0;
pub const LOGO_H: f32 = 7.0;

pub fn logo_on(x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || y >= 7 || x >= 30 { return false; }
    LOGO_ROWS[y as usize].as_bytes()[x as usize] == b'#'
}
pub fn logo_pixels() -> alloc::vec::Vec<(i32, i32)> {
    let mut v = alloc::vec::Vec::new();
    for y in 0..7 { for x in 0..30 { if logo_on(x, y) { v.push((x, y)); } } }
    v
}

fn icon(name: &str) -> &'static [&'static str] {
    match name {
        "back" => &["...#.....", "..##.....", ".#######.", "#########", ".#######.", "..##.....", "...#....."],
        "settings" => &["....#....", ".#.###.#.", "..#####..", ".##...##.", "###...###", ".##...##.", "..#####..", ".#.###.#.", "....#...."],
        "fullscreen" => &["###...###", "#.......#", "#.......#", ".........", ".........", ".........", "#.......#", "#.......#", "###...###"],
        "undo" => &["..#......", ".##......", "#######..", ".##....#.", "..#.....#", "........#", "........#", ".......#.", "..#####.."],
        "reaim" => &["....#....", "..#####..", ".#..#..#.", ".#.....#.", "####.####", ".#.....#.", ".#..#..#.", "..#####..", "....#...."],
        "new" => &["....#....", "...#.#...", "...#.#...", "..#...#..", "..#...#..", ".#.....#.", ".#.....#.", "#########", "........."],
        "music" => &["...######", "...######", "...#....#", "...#....#", "...#....#", ".###..###", "####.####", "####.####", ".##...##."],
        _ => &[],
    }
}

pub fn draw_icon(cv: &mut Canvas, name: &str, c: V2, sc: f32, col: u32) {
    let rows = icon(name);
    if rows.is_empty() { return; }
    let (w, h) = (rows[0].len() as f32, rows.len() as f32);
    let o = (c - v2(w, h) * (sc * 0.5)).round();
    for (y, row) in rows.iter().enumerate() {
        for (x, b) in row.bytes().enumerate() { if b == b'#' { cv.rect(o.x + x as f32 * sc, o.y + y as f32 * sc, sc, sc, col, 1.0); } }
    }
}

pub const TOP_IDS: [&str; 4] = ["back", "settings", "fullscreen", "music"];

pub fn top_rect(view: Rect, i: usize) -> Rect { rect(view.end_x() - 16.0 - 34.0 - (3 - i) as f32 * 42.0, view.y + 14.0, 34.0, 34.0) }

pub fn top_button_at(view: Rect, p: V2) -> Option<&'static str> {
    (0..4).find(|&i| top_rect(view, i).grow(2.0).has(p)).map(|i| TOP_IDS[i])
}

pub fn draw_top_buttons(cv: &mut Canvas, view: Rect, hover: Option<&str>, music_on: bool, fullscreen: bool) {
    for (i, id) in TOP_IDS.iter().enumerate() {
        let r = top_rect(view, i);
        let hov = hover == Some(*id);
        cv.panel(r, if hov { 0xf0f0f0 } else { 0x3c3c40 }, 0x1a1a1c, 7.0);
        draw_icon(cv, id, r.center(), 2.0, if hov { 0xffffff } else { 0xd8d8d8 });
        if *id == "music" && !music_on { cv.line(v2(r.x + 8.0, r.y + 26.0), v2(r.x + 26.0, r.y + 8.0), 3.0, 0xff4a4a, 1.0); }
        if *id == "fullscreen" && fullscreen { cv.rrect(rect(r.x + 12.0, r.y + 12.0, 10.0, 10.0), 2.0, 0xd8d8d8, 0.35); }
    }
}

/// Fundo escuro com dois brilhos e a grade de pontos (pré-desenhado uma vez por tamanho de tela).
pub fn draw_background(cv: &mut Canvas, view: Rect) {
    cv.rect_r(view, 0x0e0e10, 1.0);
    cv.blob(v2(770.0, 140.0), 230.0, 0xffffff, 0.016);
    cv.blob(v2(190.0, 430.0), 210.0, 0xffffff, 0.012);
    let y0 = 18.0 - ceil(-view.y / 36.0) * 36.0;
    let x0 = 18.0 - ceil(-view.x / 36.0) * 36.0;
    let mut y = y0;
    while y < view.end_y() {
        let mut x = x0;
        while x < view.end_x() { cv.rect(x, y, 2.0, 2.0, 0xffffff, 0.07); x += 36.0; }
        y += 36.0;
    }
}

/// Linhas de TV antiga (opção EFEITO CRT; nunca na partida).
pub fn draw_scanlines(cv: &mut Canvas, on: bool) {
    if !on { return; }
    let th = (cv.s * 0.5).max(1.0) as i32;
    let (w, h) = (cv.w as i32, cv.h as i32);
    let mut y = 0;
    while y < h { cv.fill_p(0, y, w, y + th, 0, 0.12); y += th * 3; }
    for i in 0..6 {
        let a = 0.05 * (6 - i) as f32 / 6.0;
        let g = (i as f32 * 6.0 * cv.s) as i32;
        let bh = (6.0 * cv.s) as i32;
        cv.fill_p(0, g, w, g + bh, 0, a);
        cv.fill_p(0, h - bh - g, w, h - g, 0, a);
    }
}

pub fn draw_sparkle(cv: &mut Canvas, c: V2, bs: f32, t: f32, k: f32) {
    let px = (round(bs * 0.32)).max(2.0);
    let arm = round((3.0 + sin(t * 5.0)) * k) as i32;
    let c = c.round();
    cv.rect(c.x - px * 0.5, c.y - px * 0.5, px * 1.5, px * 1.5, 0xffffeb, k);
    for i in 1..=arm {
        let a = k * (1.0 - i as f32 / (arm + 1) as f32);
        let d = i as f32 * px;
        for (dx, dy) in [(d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d)] { cv.rect(c.x + dx, c.y + dy, px, px, 0xffd159, a); }
        if i <= arm - 1 {
            for (dx, dy) in [(d, -d), (-d, d), (d, d), (-d, -d)] { cv.rect(c.x + dx, c.y + dy, px * 0.7, px * 0.7, 0xffd159, a); }
        }
    }
}

/// Logo "GRID8" em blocos com relevo dourado.
pub fn draw_logo(cv: &mut Canvas, origin: V2, bs: f32, t: f32, underline: f32, sparkle: f32, glow: f32) {
    let sz = v2(LOGO_W, LOGO_H) * bs;
    if glow > 0.0 { cv.blob(origin + sz * 0.5, sz.x * 0.62, 0xffb333, 0.022 * glow); }
    let (e1, e2) = (round(bs * 0.34), round(bs * 0.17));
    let pix = logo_pixels();
    for &(x, y) in &pix { cv.rect(origin.x + x as f32 * bs + e1, origin.y + y as f32 * bs + e1, bs, bs, 0x6e420a, 1.0); }
    for &(x, y) in &pix { cv.rect(origin.x + x as f32 * bs + e2, origin.y + y as f32 * bs + e2, bs, bs, 0xe0a020, 1.0); }
    let bev = round(bs * 0.22).max(1.0);
    for &(x, y) in &pix {
        let p = v2(origin.x + x as f32 * bs, origin.y + y as f32 * bs);
        cv.rect(p.x, p.y, bs, bs, 0xfffaf0, 1.0);
        if !logo_on(x, y + 1) { cv.rect(p.x, p.y + bs - bev, bs, bev, 0xf5cf6a, 1.0); }
        if !logo_on(x + 1, y) { cv.rect(p.x + bs - bev, p.y, bev, bs, 0xf5cf6a, 1.0); }
    }
    if underline > 0.0 {
        let y = origin.y + sz.y + bs;
        let full = sz.x + bs * 2.0;
        let len = full * underline.clamp(0.0, 1.0);
        let cx = origin.x + sz.x * 0.5;
        let hh = round(bs * 0.3).max(2.0);
        cv.rect(round(cx - len * 0.5), round(y), round(len), hh, GOLD, 1.0);
        cv.rect(round(cx - len * 0.3), round(y), round(len * 0.6), (hh * 0.5).max(1.0), 0xfff0b0, 1.0);
        for k in 0..4 {
            let dx = len * 0.5 + bs * (0.6 + k as f32 * 0.9);
            let a = 0.8 - k as f32 * 0.2;
            let sq = round(bs * (0.4 - k as f32 * 0.07)).max(2.0);
            cv.rect(round(cx + dx), round(y), sq, sq, 0xf2b333, a * underline);
            cv.rect(round(cx - dx - sq), round(y), sq, sq, 0xf2b333, a * underline);
        }
    }
    if sparkle > 0.0 { draw_sparkle(cv, origin + v2(sz.x + bs * 0.2, -bs * 0.2), bs, t, sparkle); }
}

pub fn menu_item_rect(i: usize, cx: f32, y0: f32, spacing: f32) -> Rect { rect(cx - 150.0, y0 + i as f32 * spacing - 5.0, 300.0, spacing) }

pub fn draw_menu_items(cv: &mut Canvas, items: &[&str], sel: usize, cx: f32, y0: f32, spacing: f32, t: f32, sc: f32, disabled: &[usize]) {
    for (i, txt) in items.iter().enumerate() {
        let y = y0 + i as f32 * spacing;
        let off = disabled.contains(&i);
        if i == sel {
            let w = font::width(txt, sc);
            let bob = round(sin(t * 8.0) * 1.5);
            font::draw(cv, "▶", cx - w * 0.5 - 12.0 * sc + bob, y, sc, 0xffffff, 1.0, 0, None);
            font::draw(cv, txt, cx, y, sc, if off { 0x9a9aa0 } else { 0xffffff }, 1.0, 1, Some((0, 0.6)));
        } else {
            font::draw(cv, txt, cx, y, sc, if off { 0x3c3c42 } else { 0x6c6c72 }, 1.0, 1, None);
        }
    }
}
