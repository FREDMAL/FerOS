//! Resolucoes: lista de predefinidos, proporcao, escolha automatica e escalonamento por software.
//!
//! O Fer ainda NAO muda o modo da placa de video (isso e o futuro driver Intel): o framebuffer fisico e o que o GRUB/UEFI
//! entrega. Aqui a interface e desenhada numa resolucao INTERNA (a escolhida) e escalonada para a tela fisica ao copiar para
//! o framebuffer (`present_scaled`), com barras pretas quando a proporcao difere.
#[allow(unused_imports)] // so e usado no alvo bare-metal (no host o f32 do std ja tem os metodos)
use crate::fmath::F32Ext;
use crate::gfx::Canvas;
use crate::present::{dim, rotate_point, Fmt};
use alloc::{vec, vec::Vec};

/// Um predefinido da lista de resolucoes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    /// Nome curto exibido no botao.
    pub name: &'static str,
    pub w: u32,
    pub h: u32,
}

/// A lista pedida (do menor ao maior) + XGA, a resolucao que o GRUB entregava ate a v0.20.
pub const PRESETS: [Preset; 9] = [
    Preset { name: "XGA", w: 1024, h: 768 },
    Preset { name: "HD 720p", w: 1280, h: 720 },
    Preset { name: "Full HD", w: 1920, h: 1080 },
    Preset { name: "QHD 1440p", w: 2560, h: 1440 },
    Preset { name: "UW-QHD", w: 3440, h: 1440 },
    Preset { name: "4K UHD", w: 3840, h: 2160 },
    Preset { name: "DCI 4K", w: 4096, h: 2160 },
    Preset { name: "5K", w: 5120, h: 2880 },
    Preset { name: "8K UHD", w: 7680, h: 4320 },
];

/// Proporcao da imagem interna.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aspect {
    /// A do predefinido escolhido (ex.: 3440x1440 = 21:9).
    Preset,
    /// A da tela fisica: preenche tudo, sem barras.
    Panel,
    R16x9,
    R16x10,
    R3x2,
    R4x3,
    R21x9,
}

pub const ASPECTS: [Aspect; 7] = [Aspect::Preset, Aspect::Panel, Aspect::R16x9, Aspect::R16x10, Aspect::R3x2, Aspect::R4x3, Aspect::R21x9];

impl Aspect {
    pub fn label(self) -> &'static str {
        match self { Aspect::Preset => "Da resolução", Aspect::Panel => "Da tela", Aspect::R16x9 => "16:9", Aspect::R16x10 => "16:10", Aspect::R3x2 => "3:2", Aspect::R4x3 => "4:3", Aspect::R21x9 => "21:9" }
    }
    fn ratio(self) -> Option<f32> {
        match self { Aspect::R16x9 => Some(16.0 / 9.0), Aspect::R16x10 => Some(1.6), Aspect::R3x2 => Some(1.5), Aspect::R4x3 => Some(4.0 / 3.0), Aspect::R21x9 => Some(21.0 / 9.0), _ => None }
    }
}

/// Escolha do usuario. `preset: None` = automatica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayCfg {
    pub preset: Option<usize>,
    pub aspect: Aspect,
    /// Interpolacao bilinear ao escalonar (mais bonita, mais lenta). `None` = automatico pelo tamanho da tela.
    pub smooth: Option<bool>,
}

impl Default for DisplayCfg {
    /// C22.3: padrão = resolução NATIVA da tela e qualidade Alta (interpolação suave, se algum dia houver escala).
    fn default() -> Self { DisplayCfg { preset: None, aspect: Aspect::Panel, smooth: Some(true) } }
}

/// O que o sistema sabe sobre a tela e a memoria para decidir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayEnv {
    /// Tamanho fisico do framebuffer (como o GRUB/UEFI entregou).
    pub panel: (usize, usize),
    /// Heap do processo da GUI, em bytes.
    pub heap_limit: usize,
}

/// Bytes de heap por pixel interno: canvas + papel de parede + sprites/janelas + folga.
pub const BYTES_PER_PIXEL: usize = 4 * 5;
/// Pixels internos acima disto ficam lentos demais neste hardware (Pentium Gold 4415Y: ~2 Mpx ja passa de 16 ms/quadro).
pub const SLOW_PIXELS: usize = 2_300_000;
/// Alvo da escolha automatica (~1280x720): o desenho custa tempo proporcional aos pixels.
pub const AUTO_PIXELS: usize = 1_000_000;

fn align(v: f32, a: usize) -> usize { (((v / a as f32) + 0.5) as usize).max(1) * a }

/// Tamanho interno (w, h) para um predefinido numa proporcao, dado o tamanho fisico da tela.
/// Mantem a contagem de pixels do predefinido; w multiplo de 8 e h par.
pub fn shape(p: Preset, aspect: Aspect, panel: (usize, usize)) -> (usize, usize) {
    let target = match aspect {
        Aspect::Preset => return (p.w as usize, p.h as usize),
        Aspect::Panel => panel.0 as f32 / panel.1.max(1) as f32,
        a => a.ratio().unwrap_or(1.0),
    };
    let px = p.w as f32 * p.h as f32;
    let w = align((px * target).sqrt(), 8);
    let h = (((w as f32 / target) + 0.5) as usize).max(2) & !1;
    (w, h)
}

/// Estado de um predefinido nesta maquina.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Cabe e e rapido.
    Light,
    /// Cabe, mas e pesado (menos quadros por segundo).
    Heavy,
    /// Nao cabe no heap.
    NoMemory,
}

pub fn fit(w: usize, h: usize, env: &DisplayEnv) -> Fit {
    let px = w * h;
    if px * BYTES_PER_PIXEL > env.heap_limit * 85 / 100 { Fit::NoMemory } else if px > SLOW_PIXELS { Fit::Heavy } else { Fit::Light }
}

/// Tamanho interno escolhido. C22.3: Automática = a resolução NATIVA da tela (o desenho sai 1:1, a cópia para a tela
/// leva só as linhas que mudaram e não há escala nenhuma); só se não couber na memória cai para ~1 Mpx com a proporção
/// da tela. Se o predefinido escolhido não cabe na memória, cai para o automático.
pub fn choose(cfg: &DisplayCfg, env: &DisplayEnv) -> (usize, usize) {
    let (pw, ph) = (env.panel.0.max(64), env.panel.1.max(64));
    let auto = || {
        if fit(pw, ph, env) != Fit::NoMemory { return (pw, ph); }
        let target = pw as f32 / ph as f32;
        let w = align((AUTO_PIXELS as f32 * target).sqrt(), 8);
        let h = (((w as f32 / target) + 0.5) as usize).max(2) & !1;
        // nunca maior que a propria tela (nao ha ganho em desenhar mais que os pixels que existem)
        if w * h > pw * ph { (pw, ph) } else { (w, h) }
    };
    match cfg.preset {
        None => auto(),
        Some(i) => {
            let p = PRESETS[i.min(PRESETS.len() - 1)];
            let (w, h) = shape(p, cfg.aspect, env.panel);
            if fit(w, h, env) == Fit::NoMemory { auto() } else { (w, h) }
        }
    }
}

/// Retangulo de destino (x, y, w, h) da imagem `iw`x`ih` dentro da tela fisica `fw`x`fh`, mantendo a proporcao (barras).
pub fn dest_rect(iw: usize, ih: usize, fw: usize, fh: usize) -> (usize, usize, usize, usize) {
    if iw == 0 || ih == 0 || fw == 0 || fh == 0 { return (0, 0, fw, fh); }
    // compara iw/ih com fw/fh sem ponto flutuante
    if iw * fh >= ih * fw {
        let dh = (ih * fw / iw).clamp(1, fh);
        (0, (fh - dh) / 2, fw, dh)
    } else {
        let dw = (iw * fh / ih).clamp(1, fw);
        ((fw - dw) / 2, 0, dw, fh)
    }
}

/// Texto de uma linha com o estado atual, para as Configuracoes e o Monitor.
pub fn describe(internal: (usize, usize), env: &DisplayEnv, rot: u8) -> alloc::string::String {
    let (fw, fh) = env.panel;
    let (iw, ih) = if rot % 2 == 1 { (internal.1, internal.0) } else { internal };
    let (dx, dy, dw, dh) = dest_rect(iw, ih, fw, fh);
    let _ = (dx, dy);
    if (iw, ih) == (fw, fh) {
        alloc::format!("{} × {} na tela de {} × {} (1:1, sem escalonar)", internal.0, internal.1, fw, fh)
    } else {
        alloc::format!("{} × {} escalonado para {} × {} dentro da tela de {} × {} ({:.2}×)", internal.0, internal.1, dw, dh, fw, fh, dw as f32 / iw as f32)
    }
}

/// C3.121: retangulo FISICO (no framebuffer `fw`x`fh`) que corresponde ao retangulo `r = (x, y, w, h)` do canvas interno
/// `iw`x`ih` (sem rotacao), pelo mesmo `dest_rect` de `present_scaled`. Arredonda PARA DENTRO: o plano de video cobre
/// exatamente as colunas/linhas que o apresentador pula (`hole`), sem fresta. `None` se nao sobra nenhum pixel.
pub fn map_rect(r: (usize, usize, usize, usize), iw: usize, ih: usize, fw: usize, fh: usize) -> Option<(usize, usize, usize, usize)> {
    let (x, y, w, h) = r;
    if iw == 0 || ih == 0 || w == 0 || h == 0 || x + w > iw || y + h > ih { return None; }
    let (dx, dy, dw, dh) = dest_rect(iw, ih, fw, fh);
    let x0 = dx + (x * dw).div_ceil(iw);
    let x1 = dx + (x + w) * dw / iw;
    let y0 = dy + (y * dh).div_ceil(ih);
    let y1 = dy + (y + h) * dh / ih;
    if x1 <= x0 || y1 <= y0 { return None; }
    Some((x0, y0, x1 - x0, y1 - y0))
}

/// Faixas `[a, b)` de uma linha de `len` pixels (que comeca na coluna fisica `x0`) a escrever, sem as colunas do buraco.
#[inline]
pub(crate) fn outside_hole(len: usize, x0: usize, hole_cols: Option<(usize, usize)>) -> [(usize, usize); 2] {
    match hole_cols {
        None => [(0, len), (0, 0)],
        Some((h0, h1)) => {
            let a = h0.saturating_sub(x0).min(len);
            let b = h1.saturating_sub(x0).min(len).max(a);
            [(0, a), (b, len)]
        }
    }
}

/// Copia `src` (canvas LOGICO, ja girado para `rot`) para a tela fisica `fw`x`fh`, escalonando para caber (com barras pretas),
/// aplicando brilho e o formato de cor. Devolve os pixels escritos. `smooth` so vale para rot 0 (bilinear); girado usa vizinho.
pub fn present_scaled(src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32, fw: usize, fh: usize, smooth: bool, scratch: &mut Scratch) -> usize {
    present_scaled_hole(src, dst, pitch_px, fmt, rot, brightness, fw, fh, smooth, scratch, None)
}

/// Como `present_scaled`, mas NAO escreve no retangulo fisico `hole` (x, y, w, h): ali esta o plano de video (C3.121), que
/// e escrito direto do YUV. A interface pode ser reapresentada sem apagar o video e sem obrigar a reconverte-lo.
pub fn present_scaled_hole(src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32, fw: usize, fh: usize, smooth: bool, scratch: &mut Scratch, hole: Option<(usize, usize, usize, usize)>) -> usize {
    let b = ((if brightness.is_finite() { brightness } else { 1.0 }).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
    let rot = rot % 4;
    let (iw, ih) = if rot % 2 == 1 { (src.h, src.w) } else { (src.w, src.h) };
    if pitch_px < fw || iw == 0 || ih == 0 { return 0; }
    let fh = fh.min(dst.len() / pitch_px);
    let (dx, dy, dw, dh) = dest_rect(iw, ih, fw, fh);
    let hole = if rot == 0 { hole } else { None }; // o plano de video so existe sem rotacao
    // colunas fisicas do buraco na linha fisica `py` (ou nenhuma)
    let hole_at = |py: usize| hole.and_then(|(hx, hy, hw, hh)| if py >= hy && py < hy + hh { Some((hx, hx + hw)) } else { None });
    let native = (fmt.red, fmt.green, fmt.blue) == (16, 8, 0);
    let conv = |p: u32| -> u32 {
        let p = dim(p, b);
        if native { p } else { (((p >> 16) & 255) << fmt.red) | (((p >> 8) & 255) << fmt.green) | ((p & 255) << fmt.blue) }
    };
    // barras pretas (so as faixas fora do retangulo; o miolo e sobrescrito)
    let black = conv(0xFF00_0000);
    if dy > 0 || dy + dh < fh || dx > 0 || dx + dw < fw {
        for y in 0..fh {
            let row = &mut dst[y * pitch_px..y * pitch_px + fw];
            if y < dy || y >= dy + dh { row.fill(black); } else { row[..dx].fill(black); row[dx + dw..].fill(black); }
        }
    }
    // tabela de colunas: coluna de destino -> coluna da imagem (e peso, para o bilinear)
    scratch.xs.clear();
    scratch.xw.clear();
    for x in 0..dw {
        let sx = ((x as u64 * 2 + 1) * iw as u64 * 128 / dw as u64) as i64 - 128; // centro do pixel, em 1/256
        let sx = sx.max(0);
        scratch.xs.push((sx >> 8).min(iw as i64 - 1) as u32);
        scratch.xw.push((sx & 255) as u8);
    }
    let mut written = 0;
    if rot == 0 && smooth && iw >= 2 && ih >= 2 {
        // bilinear: mistura as duas linhas de origem (vertical) e depois as duas colunas (horizontal)
        scratch.row.resize(iw, 0);
        for y in 0..dh {
            let sy = ((y as u64 * 2 + 1) * ih as u64 * 128 / dh as u64) as i64 - 128;
            let sy = sy.max(0);
            let (y0, wy) = (((sy >> 8) as usize).min(ih - 1), (sy & 255) as u32);
            let y1 = (y0 + 1).min(ih - 1);
            let (r0, r1) = (&src.px[y0 * src.w..y0 * src.w + iw], &src.px[y1 * src.w..y1 * src.w + iw]);
            if wy == 0 { scratch.row.copy_from_slice(r0); } else { for i in 0..iw { scratch.row[i] = lerp(r0[i], r1[i], wy); } }
            let out = &mut dst[(dy + y) * pitch_px + dx..(dy + y) * pitch_px + dx + dw];
            for (a0, a1) in outside_hole(dw, dx, hole_at(dy + y)) {
                for x in a0..a1 {
                    let i = scratch.xs[x] as usize;
                    let a = scratch.row[i];
                    let p = if scratch.xw[x] == 0 || i + 1 >= iw { a } else { lerp(a, scratch.row[i + 1], scratch.xw[x] as u32) };
                    out[x] = conv(p);
                }
                written += a1 - a0;
            }
        }
        return written;
    }
    // vizinho mais proximo (com rotacao pela inversa de `rotate_point`)
    scratch.ys.clear();
    for y in 0..dh { scratch.ys.push(((y as u64 * 2 + 1) * ih as u64 / (dh as u64 * 2)).min(ih as u64 - 1) as u32); }
    for y in 0..dh {
        let iy = scratch.ys[y] as usize;
        let out = &mut dst[(dy + y) * pitch_px + dx..(dy + y) * pitch_px + dx + dw];
        if rot == 0 {
            let row = &src.px[iy * src.w..iy * src.w + iw];
            for (a0, a1) in outside_hole(dw, dx, hole_at(dy + y)) {
                for x in a0..a1 { out[x] = conv(row[scratch.xs[x] as usize]); }
                written += a1 - a0;
            }
        } else {
            for (x, o) in out.iter_mut().enumerate() {
                let ix = scratch.xs[x] as usize;
                let (lx, ly) = match rot { 1 => (iy, iw - 1 - ix), 2 => (iw - 1 - ix, ih - 1 - iy), _ => (ih - 1 - iy, ix) };
                *o = conv(src.px[ly * src.w + lx]);
            }
            written += dw;
        }
    }
    let _ = rotate_point; // a inversa acima e a de `rotate_point`; o teste confere
    written
}

/// Memoria de trabalho do escalonador (evita alocar a cada quadro).
#[derive(Default)]
pub struct Scratch { xs: Vec<u32>, xw: Vec<u8>, ys: Vec<u32>, row: Vec<u32> }

#[inline]
fn lerp(a: u32, b: u32, t: u32) -> u32 {
    let (rb, g) = (
        (((a & 0x00FF_00FF) * (256 - t) + (b & 0x00FF_00FF) * t) >> 8) & 0x00FF_00FF,
        (((a & 0x0000_FF00) * (256 - t) + (b & 0x0000_FF00) * t) >> 8) & 0x0000_FF00,
    );
    0xFF00_0000 | rb | g
}

/// So para testes: tamanho de tela que um predefinido de fato ocupa.
#[allow(dead_code)]
fn _unused() -> Vec<u32> { vec![] }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::present_ex;

    const ENV: DisplayEnv = DisplayEnv { panel: (1800, 1200), heap_limit: 96 << 20 };

    #[test]
    fn auto_is_the_native_resolution_and_falls_back_to_one_megapixel_without_memory() {
        // C22.3: automática = a resolução nativa da tela (1:1, sem escala)
        assert_eq!(choose(&DisplayCfg::default(), &ENV), ENV.panel);
        assert_eq!(choose(&DisplayCfg::default(), &DisplayEnv { panel: (1024, 768), heap_limit: 32 << 20 }), (1024, 768));
        assert_eq!(DisplayCfg::default().smooth, Some(true), "qualidade Alta por padrão");
        // sem memória para a nativa: ~1 Mpx na proporção da tela
        let tight = DisplayEnv { panel: ENV.panel, heap_limit: 6 << 20 };
        let (w, h) = choose(&DisplayCfg::default(), &tight);
        assert!((w * h) as f32 > 0.9e6 && ((w * h) as f32) < 1.1e6, "{w}x{h}");
        assert!((w as f32 / h as f32 - 1.5).abs() < 0.02, "3:2 da tela do Surface: {w}x{h}");
    }

    #[test]
    fn preset_with_own_aspect_is_exact_and_other_aspects_keep_the_pixel_count() {
        let hd = PRESETS[1];
        assert_eq!(shape(hd, Aspect::Preset, ENV.panel), (1280, 720));
        let (w, h) = shape(hd, Aspect::R4x3, ENV.panel);
        assert!(w % 8 == 0 && h % 2 == 0);
        assert!((w as f32 / h as f32 - 4.0 / 3.0).abs() < 0.02);
        assert!(((w * h) as f32 / (1280.0 * 720.0) - 1.0).abs() < 0.03, "{w}x{h}");
    }

    #[test]
    fn what_does_not_fit_is_marked_and_never_chosen() {
        let env = ENV; // 96 MiB
        assert_eq!(fit(1280, 720, &env), Fit::Light);
        assert_eq!(fit(1920, 1080, &env), Fit::Light);
        assert_eq!(fit(2560, 1440, &env), Fit::Heavy);
        for p in &PRESETS[5..] { assert_eq!(fit(p.w as usize, p.h as usize, &env), Fit::NoMemory, "{}", p.name); }
        // pedir 8K cai na escolha automatica em vez de estourar o heap
        let c = choose(&DisplayCfg { preset: Some(8), aspect: Aspect::Preset, smooth: None }, &env);
        assert_eq!(c, choose(&DisplayCfg::default(), &env));
    }

    #[test]
    fn dest_rect_letterboxes_without_distorting() {
        assert_eq!(dest_rect(1280, 720, 1800, 1200), (0, 94, 1800, 1012)); // 16:9 na tela 3:2: barras em cima e embaixo
        assert_eq!(dest_rect(1024, 768, 1920, 1080), (240, 0, 1440, 1080)); // 4:3 na 16:9: barras laterais
        assert_eq!(dest_rect(900, 600, 1800, 1200), (0, 0, 1800, 1200)); // mesma proporcao: preenche
    }

    #[test]
    fn c3121_map_rect_rounds_inward_and_matches_identity_at_1_to_1() {
        assert_eq!(map_rect((10, 20, 300, 200), 1024, 768, 1024, 768), Some((10, 20, 300, 200)));
        // 1200x800 escalado para 1800x1200 (1,5x)
        assert_eq!(map_rect((1, 1, 10, 10), 1200, 800, 1800, 1200), Some((2, 2, 14, 14)));
        // com barras (16:9 na 3:2): o deslocamento vertical entra
        let (x, y, w, h) = map_rect((0, 0, 1280, 720), 1280, 720, 1800, 1200).unwrap();
        assert_eq!((x, y, w, h), (0, 94, 1800, 1012));
        assert_eq!(map_rect((5, 5, 0, 10), 100, 100, 200, 200), None);
        assert_eq!(map_rect((95, 5, 10, 10), 100, 100, 200, 200), None, "fora do canvas");
    }

    #[test]
    fn c3121_scaled_present_skips_exactly_the_hole_and_is_identical_elsewhere() {
        let src = pattern(120, 80);
        let (fw, fh) = (180, 120);
        for smooth in [false, true] {
            let mut sc = Scratch::default();
            let mut full = vec![0u32; fw * fh];
            present_scaled(&src, &mut full, fw, Fmt { red: 16, green: 8, blue: 0 }, 0, 0.8, fw, fh, smooth, &mut sc);
            let hole = map_rect((30, 20, 50, 40), 120, 80, fw, fh).unwrap();
            let mut holed = vec![0x1234_5678u32; fw * fh];
            let n = present_scaled_hole(&src, &mut holed, fw, Fmt { red: 16, green: 8, blue: 0 }, 0, 0.8, fw, fh, smooth, &mut sc, Some(hole));
            assert_eq!(n, fw * fh - hole.2 * hole.3);
            for y in 0..fh { for x in 0..fw {
                let inside = x >= hole.0 && x < hole.0 + hole.2 && y >= hole.1 && y < hole.1 + hole.3;
                if inside { assert_eq!(holed[y * fw + x], 0x1234_5678, "buraco intacto em ({x},{y})"); }
                else { assert_eq!(holed[y * fw + x], full[y * fw + x], "fora do buraco igual em ({x},{y})"); }
            } }
        }
    }

    fn pattern(w: usize, h: usize) -> Canvas {
        let mut c = Canvas::new(w, h);
        for (i, p) in c.px.iter_mut().enumerate() { *p = 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) & 0x00FF_FFFF; }
        c
    }

    #[test]
    fn identity_scale_matches_present_ex_for_every_rotation() {
        for rot in 0..4u8 {
            let src = pattern(48, 32);
            let (pw, ph) = if rot % 2 == 1 { (32, 48) } else { (48, 32) };
            let (mut a, mut b) = (vec![0u32; pw * ph], vec![0u32; pw * ph]);
            let fmt = Fmt { red: 16, green: 8, blue: 0 };
            present_ex(&src, &mut a, pw, fmt, rot, 1.0);
            let n = present_scaled(&src, &mut b, pw, fmt, rot, 1.0, pw, ph, false, &mut Scratch::default());
            assert_eq!(n, pw * ph);
            assert_eq!(a, b, "rot {rot}");
        }
    }

    #[test]
    fn scaling_up_fills_the_rect_and_draws_black_bars() {
        let mut src = Canvas::new(16, 9);
        src.fill(0xFF11_2233);
        let (fw, fh) = (40, 40);
        let mut d = vec![0xDEADu32; fw * fh];
        let fmt = Fmt { red: 16, green: 8, blue: 0 };
        for smooth in [false, true] {
            d.fill(0xDEAD);
            present_scaled(&src, &mut d, fw, fmt, 0, 1.0, fw, fh, smooth, &mut Scratch::default());
            let (_, dy, _, dh) = dest_rect(16, 9, fw, fh);
            assert_eq!(d[0], 0xFF00_0000, "barra");
            assert_eq!(d[(dy + dh / 2) * fw + fw / 2], 0xFF11_2233, "miolo (smooth={smooth})");
            assert_eq!(d[(fh - 1) * fw], 0xFF00_0000, "barra de baixo");
            assert!(d.iter().all(|&p| p != 0xDEAD), "todo pixel foi escrito");
        }
    }

    #[test]
    fn bilinear_blends_neighbours_and_nearest_does_not() {
        let mut src = Canvas::new(2, 2);
        src.px.copy_from_slice(&[0xFF00_0000, 0xFFFF_FFFF, 0xFF00_0000, 0xFFFF_FFFF]);
        let fmt = Fmt { red: 16, green: 8, blue: 0 };
        let (mut n, mut s) = (vec![0u32; 8 * 8], vec![0u32; 8 * 8]);
        present_scaled(&src, &mut n, 8, fmt, 0, 1.0, 8, 8, false, &mut Scratch::default());
        present_scaled(&src, &mut s, 8, fmt, 0, 1.0, 8, 8, true, &mut Scratch::default());
        assert!(n.iter().all(|&p| p == 0xFF00_0000 || p == 0xFFFF_FFFF), "vizinho: so preto e branco");
        assert!(s.iter().any(|&p| p != 0xFF00_0000 && p != 0xFFFF_FFFF), "bilinear: tons intermediarios");
    }

    #[test]
    fn describe_mentions_scale() {
        let t = describe((1280, 853), &ENV, 0);
        assert!(t.contains("1280 × 853") && t.contains("1800 × 1200"), "{t}");
        assert!(describe((1024, 768), &DisplayEnv { panel: (1024, 768), heap_limit: 1 << 25 }, 0).contains("1:1"));
    }
}
