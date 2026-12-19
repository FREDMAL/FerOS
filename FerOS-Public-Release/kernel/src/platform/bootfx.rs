//! C3.192: o 1º quadro da animação de boot, desenhado PELO KERNEL direto no framebuffer, antes de qualquer outra coisa
//! visível.
//!
//! A animação inteira (órbita, choque, fusão, pulsos que enchem a barra) é da interface
//! (`sdk/fer-core/src/bootanim.rs`) e tem tempo próprio (~7,5 s). O kernel não tem relógio nesta fase: as
//! interrupções estão mascaradas e o desenho anda no ritmo do trabalho. Por isso ele não anima.
//! - Ele desenha o **quadro inicial da mesma cena**, na mesma escala e na mesma posição da interface: núcleo, os dois
//!   cometas parados no ponto de partida, a barra vazia e "0%".
//! - Esse quadro fica na tela até a interface começar a animação a partir dele. A troca kernel → interface não
//!   aparece: a animação começa do repouso, exatamente desse quadro.
//! - Antes (até a C3.191) o kernel animava pulando etapas, a barra saltava de 8% a 56%, e ele apagava a tela no fim.
//!   A interface então ficava em preto enquanto carregava, e a animação parecia interrompida.
//!
//! Tudo em ponto fixo (o kernel não usa SSE nem `f32`). A parte pura (`Poster`) é testada no host; a de hardware fica
//! em `hw`.

pub const STAGE_W: usize = 500;
pub const STAGE_H: usize = 520;
const BG: u8 = 0x05;

// ───────────── matemática de ponto fixo ─────────────
/// Seno com ângulo em "voltas" Q16 (65536 = 2π) e resultado Q14 (±16384). Parábola de Bhaskara/Kuhn com correção (erro < 0,2%).
pub fn sin_q14(a: i32) -> i32 {
    let a = a.rem_euclid(65536);
    let (x, neg) = if a < 32768 { (a as i64, false) } else { ((a - 32768) as i64, true) };
    let p = (x * (32768 - x)) >> 14; // 0..=16384
    let y = p; // Q14: 0..=16384 (parábola; x*(32768-x)>>14 já é Q14)
    let y = y + (((y * (y - 16384)) >> 14) * 3686 >> 14); // correção 0,225
    let y = y as i32;
    if neg { -y } else { y }
}
pub fn cos_q14(a: i32) -> i32 { sin_q14(a.wrapping_add(16384)) }

pub fn isqrt(n: u64) -> u32 {
    if n < 2 { return n as u32; }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x { x = y; y = (x + n / x) / 2; }
    x as u32
}

/// O kernel só desenha onde pode mapear o framebuffer: nos primeiros 1 GiB (já em identidade) ou num único GiB abaixo de 512 GiB.
pub fn fb_mappable(addr: u64, len: u64) -> bool {
    len > 0 && addr.checked_add(len).is_some_and(|e| e <= 512 << 30 && (addr >> 30 == (e - 1) >> 30))
}

/// "NN%" (0..=100) em ASCII; devolve o comprimento.
pub fn fmt_pct(p: u32, out: &mut [u8; 4]) -> usize {
    let p = p.min(100);
    let mut n = 0;
    if p >= 100 { out[n] = b'1'; n += 1; }
    if p >= 10 { out[n] = b'0' + (p / 10 % 10) as u8; n += 1; }
    out[n] = b'0' + (p % 10) as u8; n += 1;
    out[n] = b'%';
    n + 1
}

// ───────────── o quadro inicial da cena ─────────────
// Palco 500x520 em Q8 (x256). Os números são os de `bootanim.rs` no instante 0.
const CX: i32 = 250 << 8;
const CY: i32 = 220 << 8;
/// Núcleo: raio 9, brilho 3,5x com paradas (0: 255, 0,25: 102, 1: 0).
const CORE_R: i32 = 9 << 8;
/// Cabeças dos cometas no ponto de partida: (x, y, tamanho) em Q8 do palco.
/// A: ângulo 0, rx 80, ry 45, inclinação -0,35, tamanho 4,0. B: ângulo π, rx 90, ry 38, inclinação 0,45, tamanho 3,8.
pub const COMET_HEADS: [(i32, i32, i32); 2] = [(83238, 49297, 1024), (43254, 46298, 973)];
/// Barra 320x16 em (90, 430).
const BAR: (i32, i32, i32, i32) = (90, 430, 320, 16);

#[derive(Clone, Copy)]
enum Prim {
    /// Disco cheio: centro e raio em Q8 da tela, alfa.
    Disc { cx: i32, cy: i32, r: i32, a: i32 },
    /// Brilho radial: centro e raio em Q8 da tela, paradas (posição Q8 do raio, alfa).
    Glow { cx: i32, cy: i32, r: i32, stops: [(i32, i32); 3] },
    /// Retângulo em pixels inteiros `[x0, x1) x [y0, y1)`.
    Rect { x0: i32, y0: i32, x1: i32, y1: i32, a: i32 },
}

/// O quadro inicial para uma tela `w x h`, na mesma escala e centrado como a interface (`BootAnim::new`).
pub struct Poster {
    w: i32,
    h: i32,
    prims: [Prim; 10],
    /// Texto "0%": canto, escala do pixel da fonte.
    tx: i32,
    ty: i32,
    ts: i32,
    /// Região que tem alguma coisa além do fundo (pixels).
    bx0: i32,
    by0: i32,
    bx1: i32,
    by1: i32,
}

const fn rnd8(v: i32) -> i32 { (v + 128) >> 8 }

impl Poster {
    pub fn new(w: u32, h: u32) -> Poster {
        let (w, h) = (w as i32, h as i32);
        // k = min(w/500, h/520), entre 0,4 e 3 (Q16)
        let k = (((w as i64) << 16) / STAGE_W as i64).min(((h as i64) << 16) / STAGE_H as i64).clamp(26_214, 196_608) as i64;
        let ox = (((w as i64) << 8) - (STAGE_W as i64 * k >> 8)) / 2; // Q8
        let oy = (((h as i64) << 8) - (STAGE_H as i64 * k >> 8)) / 2;
        let sx = |x: i32| (ox + (x as i64 * k >> 16)) as i32;
        let sy = |y: i32| (oy + (y as i64 * k >> 16)) as i32;
        let sl = |l: i32| (l as i64 * k >> 16) as i32;
        let core = [(0, 255), (64, 102), (256, 0)];
        let head = [(0, 255), (128, 153), (256, 0)];
        let mut prims = [Prim::Rect { x0: 0, y0: 0, x1: 0, y1: 0, a: 0 }; 10];
        prims[0] = Prim::Glow { cx: sx(CX), cy: sy(CY), r: sl(CORE_R * 7 / 2), stops: core };
        prims[1] = Prim::Disc { cx: sx(CX), cy: sy(CY), r: sl(CORE_R), a: 255 };
        for (i, &(x, y, size)) in COMET_HEADS.iter().enumerate() {
            let (cx, cy) = (sx(x), sy(y));
            prims[2 + i * 3] = Prim::Disc { cx, cy, r: sl(size), a: 255 };
            prims[3 + i * 3] = Prim::Glow { cx, cy, r: sl(size * 28 / 10), stops: head };
            prims[4 + i * 3] = Prim::Disc { cx, cy, r: sl(size * 8 / 10), a: 255 };
        }
        let (bx, by) = (rnd8(sx(BAR.0 << 8)), rnd8(sy(BAR.1 << 8)));
        let (bw, bh) = (rnd8(sl(BAR.2 << 8)), rnd8(sl(BAR.3 << 8)));
        prims[8] = Prim::Rect { x0: bx, y0: by, x1: bx + bw, y1: by + bh, a: 51 };
        prims[9] = Prim::Rect { x0: bx + 1, y0: by + 1, x1: bx + bw - 1, y1: by + bh - 1, a: 26 };
        let ts = ((3 * k + 32_768) >> 16).max(1) as i32;
        let text_w = 2 * 6 * ts - ts;
        let (tx, ty) = (bx + (bw - text_w) / 2, by + bh + rnd8(sl(12 << 8)));
        // tudo cabe no palco escalado
        let (bx0, by0) = ((ox >> 8) as i32 - 1, (oy >> 8) as i32 - 1);
        let (bx1, by1) = (((ox + (STAGE_W as i64 * k >> 8)) >> 8) as i32 + 2, ((oy + (STAGE_H as i64 * k >> 8)) >> 8) as i32 + 2);
        Poster { w, h, prims, tx, ty, ts, bx0: bx0.max(0), by0: by0.max(0), bx1: bx1.min(w), by1: by1.min(h) }
    }

    /// Região com desenho (`x0, y0, x1, y1`); fora dela é tudo fundo.
    pub fn bounds(&self) -> (i32, i32, i32, i32) { (self.bx0, self.by0, self.bx1, self.by1) }
    pub const fn background() -> u8 { BG }

    /// Tom de cinza (0..=255) do pixel `(x, y)` da tela. Cada primitiva é misturada por cima da anterior, na mesma ordem
    /// da interface, sem ler o framebuffer de volta (memória de vídeo lida é lentíssima).
    pub fn pixel(&self, x: i32, y: i32) -> u8 {
        let mut v = BG as i32;
        if x < self.bx0 || y < self.by0 || x >= self.bx1 || y >= self.by1 { return BG; }
        let (px, py) = ((x << 8) + 128, (y << 8) + 128);
        for p in self.prims.iter() {
            let a = match *p {
                Prim::Disc { cx, cy, r, a } => {
                    if r <= 0 || (px - cx).abs() > r + 384 || (py - cy).abs() > r + 384 { continue; }
                    let d = dist(px - cx, py - cy);
                    a * (r + 128 - d).clamp(0, 256) >> 8
                }
                Prim::Glow { cx, cy, r, stops } => {
                    if r <= 0 || (px - cx).abs() > r + 384 || (py - cy).abs() > r + 384 { continue; }
                    let d = dist(px - cx, py - cy);
                    if d > r + 128 { continue; }
                    let t = ((d as i64 * 256) / r as i64).min(256) as i32;
                    let mut al = stops[2].1;
                    if t <= stops[0].0 { al = stops[0].1; } else {
                        for w in stops.windows(2) {
                            let ((t0, a0), (t1, a1)) = (w[0], w[1]);
                            if t >= t0 && t <= t1 { al = a0 + ((a1 - a0) * (t - t0) * 2 + (t1 - t0).max(1)) / (2 * (t1 - t0).max(1)); break; }
                        }
                    }
                    al * (r + 128 - d).clamp(0, 256) >> 8
                }
                Prim::Rect { x0, y0, x1, y1, a } => if x >= x0 && x < x1 && y >= y0 && y < y1 { a } else { continue },
            };
            if a > 0 { v += ((255 - v) * a.min(255) + 127) / 255; }
        }
        // "0%"
        let (tw, th) = (12 * self.ts, 7 * self.ts);
        if x >= self.tx && y >= self.ty && x < self.tx + tw && y < self.ty + th {
            let (cx, cy) = ((x - self.tx) / self.ts, (y - self.ty) / self.ts);
            let (ch, col) = ((cx / 6) as usize, cx % 6);
            let bits = if ch == 0 { DIGITS[0] } else { PERCENT };
            if col < 5 && (bits[cy as usize] >> (4 - col)) & 1 != 0 { v += ((255 - v) * 230 + 127) / 255; }
        }
        v.clamp(0, 255) as u8
    }

    pub fn size(&self) -> (i32, i32) { (self.w, self.h) }
}

fn dist(dx: i32, dy: i32) -> i32 { isqrt((dx as i64 * dx as i64 + dy as i64 * dy as i64) as u64) as i32 }

const DIGITS: [[u8; 7]; 10] = [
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
const PERCENT: [u8; 7] = [0b11001, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b10011];

// ───────────── hardware (só no kernel real) ─────────────
#[cfg(target_os = "none")]
pub use hw::*;

#[cfg(target_os = "none")]
mod hw {
    use super::*;
    use crate::runtime::Global;
    use crate::boot::mbinfo::FbInfo;

    struct State { active: bool, shown: bool, last_pct: u32 }
    static ST: Global<Option<State>> = Global::new(None);

    /// O kernel só desenha se o framebuffer é de 32 bpp e tem um tamanho razoável.
    pub fn fits(fb: &FbInfo) -> bool { fb.bpp == 32 && fb.width >= 64 && fb.height >= 64 }

    /// Pinta o quadro inicial: fundo na tela inteira e a cena por cima (um pixel calculado e escrito por vez).
    unsafe fn paint(fb: &FbInfo, poster: &Poster) { unsafe {
        let base = fb.addr as *mut u8;
        let (rp, gp, bp) = (fb.red_pos as u32, fb.green_pos as u32, fb.blue_pos as u32);
        let gray = |v: u8| (v as u32) << rp | (v as u32) << gp | (v as u32) << bp;
        let bg = gray(Poster::background());
        let (x0, y0, x1, y1) = poster.bounds();
        for y in 0..fb.height as i32 {
            let row = base.add(y as usize * fb.pitch as usize) as *mut u32;
            let inside = y >= y0 && y < y1;
            for x in 0..fb.width as i32 {
                let v = if inside && x >= x0 && x < x1 { gray(poster.pixel(x, y)) } else { bg };
                core::ptr::write_volatile(row.add(x as usize), v);
            }
        }
        // o framebuffer do kernel é write-combining (PAT) quando a CPU tem PAT: descarrega para o quadro aparecer inteiro
        core::arch::asm!("sfence", options(nostack, preserves_flags));
    }}

    /// Chamar logo depois de mapear o framebuffer no kernel (`mm::init_kernel_paging`).
    pub unsafe fn start(fb: FbInfo) { unsafe {
        let active = fits(&fb);
        *ST.get() = Some(State { active, shown: false, last_pct: 0 });
        if active {
            paint(&fb, &Poster::new(fb.width, fb.height));
            (*ST.get()).as_mut().unwrap().shown = true;
            crate::platform::tela::attach(fb); // C27.4: daqui em diante a tela diz a etapa e o motivo de uma parada
            kprintln!("[BOOTFX] 1o quadro da animacao de boot na tela ({}x{}); a interface continua dele", fb.width, fb.height);
        } else {
            kprintln!("[BOOTFX] sem animacao: framebuffer ausente, nao-32bpp ou pequeno demais");
        }
    }}

    /// Etapa do boot (`pct` = 0..=100). C3.192: nao desenha mais nada (a animacao com tempo e da interface); so guarda a
    /// etapa para o registro.
    pub fn progress(pct: u32) {
        unsafe { if let Some(st) = (*ST.get()).as_mut() { st.last_pct = st.last_pct.max(pct.min(100)); } }
    }

    /// Fim do boot do kernel. C3.192: o quadro fica na tela (antes apagava para preto e a interface carregava no escuro).
    pub fn finish() {
        unsafe {
            if let Some(st) = (*ST.get()).as_ref() {
                if st.active { kprintln!("[BOOTFX] kernel pronto (ultima etapa {}%); o quadro fica para a interface animar", st.last_pct); }
            }
        }
    }

    /// `true` se o 1o quadro da animacao esta na tela (a interface comeca dele).
    pub fn was_shown() -> bool { unsafe { (*ST.get()).as_ref().is_some_and(|s| s.shown) } }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn fixed_point_sine_is_close_to_the_real_one() {
        let mut worst = 0.0f64;
        for a in (-70000..70000).step_by(37) {
            let want = (a as f64 / 65536.0 * 2.0 * core::f64::consts::PI).sin() * 16384.0;
            worst = worst.max((sin_q14(a) as f64 - want).abs());
        }
        assert!(worst < 60.0, "erro máximo {worst} (de 16384)");
        assert_eq!((sin_q14(0), sin_q14(32768)), (0, 0));
        assert_eq!(sin_q14(16384), 16384);
        assert_eq!(sin_q14(49152), -16384);
        assert!((cos_q14(0) - 16384).abs() < 8);
    }

    #[test]
    fn integer_sqrt_is_exact() {
        for n in [0u64, 1, 2, 3, 4, 15, 16, 17, 99, 100, 1 << 32, (1 << 40) + 12345, u32::MAX as u64 * 3] {
            let r = isqrt(n) as u64;
            assert!(r * r <= n && (r + 1) * (r + 1) > n, "{n}: {r}");
        }
    }

    #[test]
    fn mappable_framebuffer_ranges() {
        let gib = 1u64 << 30;
        assert!(fb_mappable(0xfd00_0000, 3 << 20), "o do QEMU/GRUB (3 MiB em ~3,95 GiB)");
        assert!(fb_mappable(0xe000_0000, 8 << 20));
        assert!(fb_mappable(0x1000_0000, 3 << 20), "abaixo de 1 GiB também vale");
        assert!(!fb_mappable(gib - 1024, 4096), "cruza a fronteira de 1 GiB");
        assert!(!fb_mappable(0xfd00_0000, 0), "tamanho zero");
        assert!(!fb_mappable(512 * gib, 4096), "fora dos 512 GiB da PML4[0]");
        assert!(!fb_mappable(u64::MAX - 10, 100), "estouro");
    }

    #[test]
    fn percent_text() {
        let mut b = [0u8; 4];
        for (p, s) in [(0, "0%"), (7, "7%"), (42, "42%"), (100, "100%"), (250, "100%")] {
            let n = fmt_pct(p, &mut b);
            assert_eq!(core::str::from_utf8(&b[..n]).unwrap(), s);
        }
    }

    /// As cabeças dos cometas são as de `bootanim.rs` no instante 0 (mesma conta, em ponto flutuante aqui no teste).
    #[test]
    fn comet_heads_match_the_interface_orbits_at_time_zero() {
        let orbits = [(0.0f64, 80.0, 45.0, -0.35f64, 4.0), (core::f64::consts::PI, 90.0, 38.0, 0.45, 3.8)];
        for (i, (a, rx, ry, tilt, size)) in orbits.into_iter().enumerate() {
            let (lx, ly) = (a.cos() * rx, a.sin() * ry);
            let (x, y) = (250.0 + lx * tilt.cos() - ly * tilt.sin(), 220.0 + lx * tilt.sin() + ly * tilt.cos());
            let (kx, ky, ks) = COMET_HEADS[i];
            assert!((kx as f64 / 256.0 - x).abs() < 0.01 && (ky as f64 / 256.0 - y).abs() < 0.01, "cometa {i}: {x},{y}");
            assert!((ks as f64 / 256.0 - size).abs() < 0.01);
        }
    }

    fn render(w: u32, h: u32) -> std::vec::Vec<u8> {
        let p = Poster::new(w, h);
        let mut g = std::vec![0u8; (w * h) as usize];
        for y in 0..h as i32 { for x in 0..w as i32 { g[(y as u32 * w + x as u32) as usize] = p.pixel(x, y); } }
        g
    }

    #[test]
    fn the_poster_is_the_interface_first_frame_scaled_and_centered() {
        for (w, h) in [(1800u32, 1200u32), (1024, 768), (1920, 1280), (500, 520), (640, 480)] {
            let g = render(w, h);
            let at = |x: f64, y: f64| g[y as usize * w as usize + x as usize];
            let k = (w as f64 / 500.0).min(h as f64 / 520.0).clamp(0.4, 3.0);
            let (ox, oy) = ((w as f64 - 500.0 * k) / 2.0, (h as f64 - 520.0 * k) / 2.0);
            assert_eq!(g[0], BG, "{w}x{h}: fundo nos cantos");
            assert_eq!(g[g.len() - 1], BG);
            assert!(at(ox + 250.0 * k, oy + 220.0 * k) > 240, "{w}x{h}: nucleo no centro");
            for &(x, y, _) in COMET_HEADS.iter() {
                assert!(at(ox + x as f64 / 256.0 * k, oy + y as f64 / 256.0 * k) > 240, "{w}x{h}: cabeca do cometa");
            }
            // barra vazia: borda (alfa 51+26) e sem preenchimento branco
            let v = at(ox + 200.0 * k, oy + 438.0 * k);
            assert!((60..120).contains(&v), "{w}x{h}: barra vazia {v}");
            // longe de tudo: fundo
            assert_eq!(at(ox + 20.0 * k, oy + 100.0 * k), BG);
        }
    }

    #[test]
    fn the_zero_percent_text_is_drawn_under_the_bar() {
        let (w, h) = (1800u32, 1200u32);
        let g = render(w, h);
        let p = Poster::new(w, h);
        let lit = (p.ty..p.ty + 7 * p.ts).flat_map(|y| (p.tx..p.tx + 12 * p.ts).map(move |x| (x, y)))
            .filter(|&(x, y)| g[(y as u32 * w + x as u32) as usize] > 200).count() as i32;
        // "0" tem 19 pixels de fonte acesos e "%" tem 15
        assert_eq!(lit, 34 * p.ts * p.ts, "texto 0% na escala {}", p.ts);
    }

    /// `BOOTFX_DUMP=/caminho.pgm cargo test ... dump_poster`: grava o quadro do kernel em 1800x1200 para comparar com o
    /// 1o quadro da interface (`BOOTANIM_DUMP`).
    #[test]
    fn dump_poster() {
        let Ok(path) = std::env::var("BOOTFX_DUMP") else { return };
        let g = render(1800, 1200);
        let mut out = std::format!("P5\n1800 1200\n255\n").into_bytes();
        out.extend_from_slice(&g);
        std::fs::write(path, out).unwrap();
    }
}
