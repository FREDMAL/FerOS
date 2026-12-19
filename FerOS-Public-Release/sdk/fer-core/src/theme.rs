//! C32: estilos do sistema. **Fer** é o de sempre (o padrão); **FerStyle** troca a paleta, a fonte, os cantos, os
//! ícones e os controles de uma vez, como o espécime de design "FERSTYLE":
//! * paleta: preto, cinzas neutros (#4A4A4A, #8A8A8A, #CFCFCF), branco e as cores vivas #007AFF (azul), #FF3B30
//!   (vermelho), #FF2D55 (rosa), #9C27B0 (roxo), #FFCC00 (amarelo), mais o verde #34C759 e o laranja #FF9500;
//! * fonte: FerStyle Sans (derivada da Ubuntu, mais compacta: `assets/README.md`) nos quatro pesos da interface;
//! * cantos 35 % mais redondos (botões viram pílulas, ícones quase "squircle");
//! * ícones em ladrilhos com gradiente vivo e glifos próprios, chaves e botões de janela coloridos, a faixa de arco-íris
//!   embaixo das barras.
//!
//! O estilo é um valor do processo (`set`/`get`): a interface o grava nas preferências e manda aos apps separados
//! (`webproto::EV_STYLE`). O desenho de conteúdo (páginas da web, fotos, vídeo) fica fora: o `Canvas` e as `Fonts`
//! com `raw = true` não passam pelo estilo.
use crate::gfx::{rgb, Color, Weight};
#[allow(unused_imports)]
use crate::fmath::F32Ext;
use core::sync::atomic::{AtomicU8, Ordering};

pub const FER: u8 = 0;
pub const FERSTYLE: u8 = 1;
pub const COUNT: u8 = 2;

#[cfg(not(test))]
static STYLE: AtomicU8 = AtomicU8::new(FER);
// nos testes (que rodam em paralelo) cada thread tem o seu: um teste do FerStyle não muda o desenho dos outros
#[cfg(test)]
std::thread_local! { static STYLE: AtomicU8 = const { AtomicU8::new(FER) }; }

#[cfg(not(test))]
pub fn get() -> u8 { STYLE.load(Ordering::Relaxed) }
#[cfg(not(test))]
pub fn set(s: u8) { STYLE.store(if s < COUNT { s } else { FER }, Ordering::Relaxed); }
#[cfg(test)]
pub fn get() -> u8 { STYLE.with(|x| x.load(Ordering::Relaxed)) }
#[cfg(test)]
pub fn set(s: u8) { STYLE.with(|x| x.store(if s < COUNT { s } else { FER }, Ordering::Relaxed)); }
#[inline]
pub fn ferstyle() -> bool { get() == FERSTYLE }
/// Nome mostrado em Configurações.
pub fn name(s: u8) -> &'static str { match s { FERSTYLE => "FerStyle", _ => "Fer (padrão)" } }
/// Nome curto gravado nas preferências.
pub fn key(s: u8) -> &'static str { match s { FERSTYLE => "ferstyle", _ => "fer" } }
pub fn from_key(k: &str) -> u8 { match k { "ferstyle" => FERSTYLE, _ => FER } }

/// A paleta do FerStyle.
pub mod fs {
    use crate::gfx::{rgb, Color};
    pub const BLACK: Color = rgb(0x00, 0x00, 0x00);
    pub const DARK_GRAY: Color = rgb(0x4a, 0x4a, 0x4a);
    pub const MID_GRAY: Color = rgb(0x8a, 0x8a, 0x8a);
    pub const SILVER: Color = rgb(0xcf, 0xcf, 0xcf);
    pub const WHITE: Color = rgb(0xff, 0xff, 0xff);
    pub const BLUE: Color = rgb(0x00, 0x7a, 0xff);
    pub const RED: Color = rgb(0xff, 0x3b, 0x30);
    pub const PINK: Color = rgb(0xff, 0x2d, 0x55);
    pub const PURPLE: Color = rgb(0x9c, 0x27, 0xb0);
    pub const YELLOW: Color = rgb(0xff, 0xcc, 0x00);
    pub const GREEN: Color = rgb(0x34, 0xc7, 0x59);
    pub const ORANGE: Color = rgb(0xff, 0x95, 0x00);
    pub const CYAN: Color = rgb(0x32, 0xad, 0xe6);
    /// Painéis (cartões) e o fundo das janelas.
    pub const PANEL: Color = rgb(0x1c, 0x1c, 0x1e);
    pub const PANEL_HI: Color = rgb(0x2c, 0x2c, 0x2e);
    pub const BORDER: Color = rgb(0x3a, 0x3a, 0x3c);
    /// Cores da faixa de arco-íris, da esquerda para a direita.
    pub const RAINBOW: [Color; 7] = [BLUE, CYAN, GREEN, YELLOW, ORANGE, RED, PURPLE];
}

/// Cor de destaque do estilo atual (azul do Fer ou #007AFF).
pub fn accent() -> Color { if ferstyle() { fs::BLUE } else { crate::shell::ACCENT } }

/// Cor da faixa de arco-íris em `t` (0..1).
pub fn rainbow(t: f32) -> Color {
    let n = fs::RAINBOW.len() - 1;
    let x = t.clamp(0.0, 1.0) * n as f32;
    let i = (x as usize).min(n - 1);
    crate::gfx::lerp_color(fs::RAINBOW[i], fs::RAINBOW[i + 1], x - i as f32)
}

fn hsv(c: Color) -> (f32, f32, f32) {
    let (r, g, b) = (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let s = if mx > 0.0 { d / mx } else { 0.0 };
    let h = if d <= 0.0 { 0.0 } else if mx == r { 60.0 * (((g - b) / d) % 6.0) } else if mx == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    (if h < 0.0 { h + 360.0 } else { h }, s, mx)
}
fn from_hsv(h: f32, s: f32, v: f32) -> u32 {
    let c = v * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let (r, g, b) = match hp as u32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    let m = v - c;
    let q = |f: f32| ((f + m) * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
    (q(r) << 16) | (q(g) << 8) | q(b)
}

/// Tons de referência do FerStyle (matiz, saturação) para onde cada cor do Fer é levada.
const HUES: [(f32, f32); 9] = [(3.0, 0.81), (35.0, 1.0), (48.0, 1.0), (135.0, 0.74), (199.0, 0.78), (211.0, 1.0), (241.0, 0.6), (291.0, 0.78), (348.0, 0.82)];

/// A cor do Fer como fica no FerStyle: cinzas azulados viram cinzas neutros (o FerStyle é preto e cinza puro) e as
/// cores vivas vão para o tom mais próximo da paleta (mais saturadas), mantendo o brilho — assim os gradientes e as
/// sombras continuam, só no tom novo. O azul do Fer vira exatamente #007AFF.
pub fn map(c: Color) -> Color {
    let a = c & 0xff00_0000;
    let rgb_ = c & 0x00ff_ffff;
    if rgb_ == crate::shell::ACCENT & 0x00ff_ffff { return a | (fs::BLUE & 0x00ff_ffff); }
    if rgb_ == 0 || rgb_ == 0x00ff_ffff { return c; }
    let (h, s, v) = hsv(c);
    if s < 0.36 || (v < 0.22 && s < 0.5) {
        // neutro: a mesma luminância, sem a tinta azulada do Fer
        let (r, g, b) = (((c >> 16) & 255) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32);
        let l = 0.299 * r + 0.587 * g + 0.114 * b;
        // os fundos e painéis escuros descem para perto do preto do FerStyle (o contraste entre eles fica)
        let k = 0.62 + 0.38 * ((l - 40.0) / 100.0).clamp(0.0, 1.0);
        let l = (l * k + 0.5).min(255.0) as u32;
        return a | (l << 16) | (l << 8) | l;
    }
    let mut best = HUES[0];
    let mut bd = f32::MAX;
    for t in HUES {
        let d = (h - t.0).abs();
        let d = d.min(360.0 - d);
        if d < bd { bd = d; best = t; }
    }
    let s2 = s + (best.1 - s) * 0.6;
    a | from_hsv(best.0, s2.clamp(0.0, 1.0), v)
}

/// Raio dos cantos no estilo atual (nunca passa da metade do lado).
#[inline]
pub fn radius(rad: f32, w: f32, h: f32) -> f32 {
    if rad <= 0.0 || !ferstyle() { return rad; }
    (rad * 1.35).min(w * 0.5).min(h * 0.5)
}

/// Fonte do estilo para um peso da interface (a FerStyle Sans no lugar da FerUi; documentos e código ficam).
/// Devolve o índice do arquivo em `gfx::FONT_FILES`.
pub fn font_index(w: Weight) -> Option<usize> {
    if !ferstyle() { return None; }
    match w { Weight::Light => Some(8), Weight::Regular => Some(9), Weight::Semi => Some(10), Weight::Bold => Some(11), _ => None }
}

/// O texto principal, o apagado e a superfície dos painéis no estilo atual.
pub fn text() -> Color { if ferstyle() { fs::WHITE } else { crate::shell::TEXT } }
pub fn dim() -> Color { if ferstyle() { rgb(0x98, 0x98, 0x9d) } else { crate::shell::DIM } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c32_mapa_de_cores() {
        set(FERSTYLE);
        assert_eq!(map(crate::shell::ACCENT), fs::BLUE, "o azul do Fer vira o #007AFF");
        let g = map(rgb(0x1a, 0x1d, 0x24));
        assert!(g & 0xff == (g >> 8) & 0xff && g & 0xff == (g >> 16) & 0xff, "cinza azulado vira neutro: {g:06x}");
        assert!(g & 0xff < 0x1a, "e mais perto do preto: {g:06x}");
        assert!(map(rgb(0x25, 0x2a, 0x33)) & 0xff > g & 0xff, "o cartão continua mais claro que o fundo");
        let r = map(rgb(0xe4, 0x30, 0x2a));
        assert!((r >> 16) & 255 > 200 && (r >> 8) & 255 < 80, "vermelho continua vermelho: {r:06x}");
        assert_eq!(map(crate::gfx::argb(40, 255, 255, 255)), crate::gfx::argb(40, 255, 255, 255), "branco translúcido fica");
        assert_eq!(radius(10.0, 100.0, 100.0), 13.5);
        assert_eq!(radius(10.0, 100.0, 12.0), 6.0, "nunca passa da metade");
        set(FER);
        assert_eq!(radius(10.0, 100.0, 100.0), 10.0, "o Fer não muda");
        assert_eq!(from_key(key(FERSTYLE)), FERSTYLE);
        assert_eq!(from_key("x"), FER);
    }
}
