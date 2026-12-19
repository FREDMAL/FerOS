//! Fonte bitmap 5x7 do GRID8 (porte do `pixel_font.gd`), com acentos do português.
use crate::gfx::Canvas;

/// Linhas de 5 bits (bit 4 = coluna da esquerda).
pub fn glyph(c: char) -> Option<[u8; 7]> {
    Some(match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 17, 25, 21, 19, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 27, 17],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '.' => [0, 0, 0, 0, 0, 0, 4],
        ',' => [0, 0, 0, 0, 0, 4, 8],
        ':' => [0, 4, 0, 0, 0, 4, 0],
        ';' => [0, 4, 0, 0, 0, 4, 8],
        '!' => [4, 4, 4, 4, 4, 0, 4],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        '-' => [0, 0, 0, 14, 0, 0, 0],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '/' => [1, 1, 2, 4, 8, 16, 16],
        '%' => [25, 25, 2, 4, 8, 19, 19],
        '\'' => [4, 4, 0, 0, 0, 0, 0],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '[' => [14, 8, 8, 8, 8, 8, 14],
        ']' => [14, 2, 2, 2, 2, 2, 14],
        '<' => [2, 4, 8, 16, 8, 4, 2],
        '>' => [8, 4, 2, 1, 2, 4, 8],
        '=' => [0, 0, 31, 0, 31, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '*' => [0, 21, 14, 31, 14, 21, 0],
        '#' => [10, 10, 31, 10, 31, 10, 10],
        '©' => [14, 17, 21, 25, 21, 17, 14],
        '▶' => [16, 24, 28, 30, 28, 24, 16],
        '◀' => [1, 3, 7, 15, 7, 3, 1],
        '↑' => [4, 14, 21, 4, 4, 4, 4],
        '↓' => [4, 4, 4, 4, 21, 14, 4],
        '←' => [0, 4, 8, 31, 8, 4, 0],
        '→' => [0, 4, 2, 31, 2, 4, 0],
        '✓' => [0, 1, 3, 22, 28, 8, 0],
        '•' => [0, 0, 14, 14, 14, 0, 0],
        '—' => [0, 0, 0, 31, 0, 0, 0],
        _ => return None,
    })
}

fn base_and_mark(c: char) -> (char, &'static [(i8, i8)]) {
    const ACUTE: &[(i8, i8)] = &[(3, -3), (2, -2)];
    const GRAVE: &[(i8, i8)] = &[(1, -3), (2, -2)];
    const CIRC: &[(i8, i8)] = &[(2, -3), (1, -2), (3, -2)];
    const TILDE: &[(i8, i8)] = &[(1, -3), (2, -3), (4, -3), (0, -2), (3, -2)];
    const CEDIL: &[(i8, i8)] = &[(2, 7), (1, 8)];
    match c {
        'Á' => ('A', ACUTE), 'À' => ('A', GRAVE), 'Â' => ('A', CIRC), 'Ã' => ('A', TILDE),
        'É' => ('E', ACUTE), 'Ê' => ('E', CIRC), 'Í' => ('I', ACUTE), 'Ó' => ('O', ACUTE),
        'Ô' => ('O', CIRC), 'Õ' => ('O', TILDE), 'Ú' => ('U', ACUTE), 'Ç' => ('C', CEDIL),
        c => (c, &[]),
    }
}

fn upper(c: char) -> char {
    match c {
        'á' => 'Á', 'à' => 'À', 'â' => 'Â', 'ã' => 'Ã', 'é' => 'É', 'ê' => 'Ê', 'í' => 'Í', 'ó' => 'Ó', 'ô' => 'Ô', 'õ' => 'Õ', 'ú' => 'Ú', 'ç' => 'Ç',
        c => c.to_ascii_uppercase(),
    }
}

/// Largura do texto em pixels lógicos (como o `PixelFont.width`).
pub fn width(text: &str, scale: f32) -> f32 {
    let w: i32 = text.chars().map(|c| if c == ' ' { 4 } else { 6 }).sum();
    (w - 1).max(0) as f32 * scale
}

/// `align`: 0 esquerda, 1 centro, 2 direita. `shadow`: cor e opacidade da sombra (deslocada um pixel da fonte).
pub fn draw(cv: &mut Canvas, text: &str, x: f32, y: f32, scale: f32, color: u32, alpha: f32, align: u8, shadow: Option<(u32, f32)>) {
    let mut x = match align { 1 => x - width(text, scale) * 0.5, 2 => x - width(text, scale), _ => x };
    x = libm::roundf(x);
    let y = libm::roundf(y);
    for ch in text.chars() {
        if ch == ' ' { x += 4.0 * scale; continue; }
        let (base, marks) = base_and_mark(upper(ch));
        let rows = glyph(base).or_else(|| glyph('?')).unwrap_or([0; 7]);
        let runs = |cv: &mut Canvas, dx: f32, dy: f32, col: u32, a: f32| {
            for (ry, bits) in rows.iter().enumerate() {
                let mut rx = 0;
                while rx < 5 {
                    if bits & (1 << (4 - rx)) != 0 {
                        let r0 = rx;
                        while rx < 5 && bits & (1 << (4 - rx)) != 0 { rx += 1; }
                        cv.rect(x + dx + r0 as f32 * scale, y + dy + ry as f32 * scale, (rx - r0) as f32 * scale, scale, col, a);
                    } else { rx += 1; }
                }
            }
            for &(mx, my) in marks { cv.rect(x + dx + mx as f32 * scale, y + dy + my as f32 * scale, scale, scale, col, a); }
        };
        if let Some((sc, sa)) = shadow { runs(cv, scale, scale, sc, sa * alpha); }
        runs(cv, 0.0, 0.0, color, alpha);
        x += 6.0 * scale;
    }
}
