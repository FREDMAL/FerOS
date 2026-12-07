//! Papeis de parede predefinidos (gerados por codigo; sem arquivos de imagem).
use crate::gfx::*;
use alloc::{vec, vec::Vec};

pub const PRESET_NAMES: [&str; 10] = ["Noturno", "Aurora", "Pôr do sol", "Oceano", "Floresta", "Rosa", "Violeta", "Brasa", "Grafite", "Preto"];


/// Predefinidos gerados por codigo. (Até a C3.102 vinham também 30 fotos embutidas do shell original; foram retiradas —
/// uma foto do usuário vira papel de parede pelo app Imagens, e o índice `COUNT` marca essa foto personalizada.)
pub const PRESETS: usize = PRESET_NAMES.len();
/// Papel de parede padrão (sem escolha salva): "Preto".
pub const DEFAULT: usize = 9;
pub const COUNT: usize = PRESETS;

/// Nome do papel de parede `i` (0 = Noturno ...).
pub fn name(i: usize) -> &'static str {
    if i < PRESETS { PRESET_NAMES[i] } else { "Foto escolhida" }
}


/// Papel de parede predefinido `i` ja no tamanho `w`x`h`.
pub fn render(i: usize, w: usize, h: usize) -> Canvas { preset(i.min(PRESETS - 1), w, h) }

/// Miniatura 96x60 para a pagina de papeis de parede.
pub fn thumb(i: usize) -> Canvas { preset(i.min(PRESETS - 1), 96, 60) }



/// Desenha o predefinido `i` num canvas `w`×`h`.
fn preset(i: usize, w: usize, h: usize) -> Canvas {
    let mut c = Canvas::new(w, h);
    let (wf, hf) = (w as f32, h as f32);
    // fundo + brilhos: (cor de fundo, [(cx, cy, rx, ry, cor)])
    type G = (f32, f32, f32, f32, u32);
    let (bg, glows): ((u8, u8, u8), Vec<G>) = match i {
        1 => ((6, 10, 22), vec![(0.3, 1.0, 0.7, 0.5, argb(80, 30, 200, 150)), (0.75, 0.9, 0.5, 0.4, argb(60, 40, 120, 255)), (0.5, -0.05, 0.6, 0.3, argb(40, 60, 220, 180))]),
        2 => ((14, 8, 20), vec![(0.5, 1.05, 0.9, 0.55, argb(110, 255, 110, 40)), (0.2, 0.95, 0.5, 0.4, argb(80, 230, 40, 120)), (0.5, -0.05, 0.6, 0.3, argb(30, 120, 60, 200))]),
        3 => ((4, 12, 26), vec![(0.5, 1.05, 0.9, 0.5, argb(90, 20, 110, 230)), (0.15, 0.6, 0.4, 0.4, argb(50, 0, 170, 200)), (0.85, 0.1, 0.5, 0.3, argb(40, 20, 80, 220))]),
        4 => ((4, 14, 10), vec![(0.3, 1.0, 0.7, 0.5, argb(80, 40, 190, 90)), (0.8, 0.9, 0.5, 0.4, argb(50, 120, 200, 60)), (0.5, -0.05, 0.6, 0.3, argb(30, 20, 140, 100))]),
        5 => ((20, 6, 16), vec![(0.25, 1.0, 0.7, 0.5, argb(90, 255, 70, 160)), (0.8, 0.95, 0.5, 0.4, argb(70, 200, 60, 230)), (0.5, -0.05, 0.6, 0.3, argb(30, 255, 120, 180))]),
        6 => ((10, 6, 24), vec![(0.2, 1.0, 0.7, 0.5, argb(90, 120, 60, 255)), (0.8, 0.9, 0.55, 0.4, argb(70, 190, 70, 240)), (0.5, -0.05, 0.6, 0.3, argb(34, 70, 90, 255))]),
        7 => ((16, 6, 4), vec![(0.5, 1.05, 0.9, 0.5, argb(100, 255, 60, 20)), (0.8, 0.95, 0.5, 0.4, argb(70, 255, 160, 20)), (0.2, 0.2, 0.4, 0.3, argb(24, 200, 40, 20))]),
        8 => ((14, 14, 16), vec![(0.5, 1.0, 0.8, 0.45, argb(40, 150, 150, 160)), (0.5, 0.0, 0.6, 0.25, argb(20, 120, 120, 130))]),
        9 => ((0, 0, 0), vec![]),
        _ => ((0, 0, 0), vec![(0.22, 1.02, 0.55, 0.42, argb(70, 40, 80, 255)), (0.78, 0.98, 0.5, 0.4, argb(60, 150, 60, 230)), (0.5, -0.08, 0.6, 0.28, argb(34, 20, 130, 170)), (0.5, 0.5, 0.4, 0.3, argb(10, 90, 90, 140))]),
    };
    c.fill(rgb(bg.0, bg.1, bg.2));
    for (cx, cy, rx, ry, col) in glows {
        c.glow(wf * cx, hf * cy, wf * rx, hf * ry, col);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_wallpaper_renders_and_has_a_thumb() {
        assert_eq!(COUNT, 10, "só os predefinidos (as fotos embutidas saíram na C3.103)");
        for i in 0..COUNT {
            let w = render(i, 160, 100);
            assert_eq!((w.w, w.h), (160, 100), "{i}");
            let t = thumb(i);
            assert_eq!((t.w, t.h), (96, 60), "{i} {}", name(i));
        }
        // índice fora (antiga foto salva): cai num predefinido, sem pânico
        assert_eq!(render(PRESETS + 3, 20, 10).w, 20);
    }
}
