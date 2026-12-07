//! **Plano de vídeo por software** (C3.121): um quadro YUV 4:2:0 vai **direto** para um retângulo do framebuffer linear,
//! numa passada só: escala (vizinho mais próximo, a mesma amostragem de `video::to_rgb`), BT.601, brilho por software e a
//! ordem de cor do framebuffer. Sem buffer RGB intermediário, sem passar pelo canvas do shell, sem uma segunda conversão.
//!
//! O framebuffer linear é a base universal (sempre há imagem); este é o "plano" que o compositor da GUI usa quando o
//! retângulo do vídeo não está coberto por nada da interface. Um plano de hardware (Intel, NV12) poderia consumir os mesmos
//! quadros: por isso a origem é uma *vista* (`YuvView`) que aceita os dois arranjos de croma, I420 (o que os
//! decodificadores entregam) e NV12 (semi-planar, o que os planos de exibição Intel leem).
use crate::video::{convert_row, convert_row_dim, YuvFrame};
use alloc::vec::Vec;

/// Arranjo do croma 4:2:0.
#[derive(Clone, Copy)]
pub enum Chroma<'a> {
    /// Planos U e V separados, `c_stride` bytes por linha cada.
    I420 { u: &'a [u8], v: &'a [u8] },
    /// U e V intercalados (UVUV…), `c_stride` bytes por linha.
    Nv12 { uv: &'a [u8] },
}

/// Vista emprestada de um quadro YUV 4:2:0 (nenhum byte é copiado).
#[derive(Clone, Copy)]
pub struct YuvView<'a> {
    pub width: usize,
    pub height: usize,
    pub y: &'a [u8],
    pub y_stride: usize,
    pub c_stride: usize,
    pub chroma: Chroma<'a>,
}

impl<'a> YuvView<'a> {
    /// O quadro dos decodificadores (I420 compacto).
    pub fn i420(f: &'a YuvFrame) -> YuvView<'a> {
        YuvView { width: f.width, height: f.height, y: &f.y, y_stride: f.width, c_stride: f.width.div_ceil(2), chroma: Chroma::I420 { u: &f.u, v: &f.v } }
    }
    /// Todos os planos têm os bytes que a geometria promete.
    pub fn valid(&self) -> bool {
        let (w, h) = (self.width, self.height);
        if w == 0 || h == 0 || self.y_stride < w { return false; }
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let y_ok = self.y.len() >= self.y_stride * (h - 1) + w;
        let c_need = |row_bytes: usize| self.c_stride * (ch - 1) + row_bytes;
        y_ok && match self.chroma {
            Chroma::I420 { u, v } => self.c_stride >= cw && u.len() >= c_need(cw) && v.len() >= c_need(cw),
            Chroma::Nv12 { uv } => self.c_stride >= 2 * cw && uv.len() >= c_need(2 * cw),
        }
    }
}

/// C3.126: a mesma passada (escala + BT.601) para um buffer RGB `dw`×`dh` (o canvas do shell quando a interface cobre o
/// vídeo). Serve a qualquer vista: I420 dos decodificadores ou NV12 das superfícies do FerMedia.
pub fn view_to_rgb(src: &YuvView, dw: usize, dh: usize, out: &mut Vec<u32>, work: &mut PlaneWork) {
    if out.len() != dw * dh { out.clear(); out.resize(dw * dh, 0xFF00_0000); }
    if blit_to_fb(src, out, dw, (0, 0, dw, dh), FbFormat::NATIVE, work) == 0 { out.fill(0xFF00_0000); }
}

/// Como escrever no framebuffer: posição (bits) de R, G e B e brilho por software (0..=256; 256 = sem mudança).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FbFormat { pub red: u8, pub green: u8, pub blue: u8, pub brightness: u32 }

impl FbFormat {
    pub const NATIVE: FbFormat = FbFormat { red: 16, green: 8, blue: 0, brightness: 256 };
    #[allow(dead_code)]
    fn identity(&self) -> bool { (self.red, self.green, self.blue) == (16, 8, 0) && self.brightness >= 256 }
    /// `0xFFRRGGBB` → pixel do framebuffer (mesma regra de `fer_core::present`: escurece e depois reordena).
    #[inline]
    pub fn pixel(&self, p: u32) -> u32 {
        let b = self.brightness;
        let p = if b >= 256 { p } else { (((p & 0x00FF_00FF) * b >> 8) & 0x00FF_00FF) | (((p & 0x0000_FF00) * b >> 8) & 0x0000_FF00) };
        if (self.red, self.green, self.blue) == (16, 8, 0) { p } else { (((p >> 16) & 255) << self.red) | (((p >> 8) & 255) << self.green) | ((p & 255) << self.blue) }
    }
}

/// Memória de trabalho persistente (tabela de colunas e uma linha), para não alocar a cada quadro.
#[derive(Default)]
pub struct PlaneWork { xs: Vec<(u32, u32)>, xs_key: (usize, usize), ry: Vec<u8>, ru: Vec<u8>, rv: Vec<u8>, row: Vec<u32> }

/// Escreve `src` escalado para o retângulo `(x, y, w, h)` do framebuffer (`pitch_px` pixels por linha). O retângulo é
/// recortado ao framebuffer. Devolve os pixels escritos (0 se a vista é inválida ou o retângulo ficou vazio).
///
/// Cada pixel do retângulo é escrito exatamente uma vez, com escritas de 128 bits; as linhas de origem repetidas
/// (ampliação) reaproveitam a linha já convertida, que está na RAM — nunca se lê de volta o framebuffer.
pub fn blit_to_fb(src: &YuvView, dst: &mut [u32], pitch_px: usize, rect: (usize, usize, usize, usize), fmt: FbFormat, work: &mut PlaneWork) -> usize {
    let Some((vw, vh)) = visible(src, dst.len(), pitch_px, rect) else { return 0 };
    blit_rows(src, dst, 0, pitch_px, rect, (vw, vh), fmt, work, 0, vh);
    vw * vh
}

/// Parte visível `(colunas, linhas)` do retângulo no framebuffer de `dst_len` pixels, ou `None` se não sobra nada.
fn visible(src: &YuvView, dst_len: usize, pitch_px: usize, rect: (usize, usize, usize, usize)) -> Option<(usize, usize)> {
    let (rx, ry, rw, rh) = rect;
    if !src.valid() || pitch_px == 0 || rw == 0 || rh == 0 { return None; }
    let rows_fb = dst_len / pitch_px;
    if rx >= pitch_px || ry >= rows_fb { return None; }
    // colunas/linhas visíveis (o retângulo pode passar da borda; a escala continua sendo a do retângulo inteiro)
    Some(((rx + rw).min(pitch_px) - rx, (ry + rh).min(rows_fb) - ry))
}

/// C3.134: uma faixa de linhas do retângulo, com a sua parte do framebuffer e a sua memória de trabalho: faixas
/// diferentes não dividem nada, então cada uma pode ser escrita por uma thread.
pub struct Band<'a> { dst: &'a mut [u32], row0: usize, yy: (usize, usize), work: &'a mut PlaneWork }

/// C3.134: divide o retângulo visível em `works.len()` faixas de linhas (uma por memória de trabalho). Devolve os pixels
/// que as faixas juntas vão escrever (0 = nada a fazer; `out` fica vazio).
pub fn plan_bands<'a>(src: &YuvView, dst: &'a mut [u32], pitch_px: usize, rect: (usize, usize, usize, usize), works: &'a mut [PlaneWork], out: &mut Vec<Band<'a>>) -> usize {
    out.clear();
    let Some((vw, vh)) = visible(src, dst.len(), pitch_px, rect) else { return 0 };
    if works.is_empty() { return 0; }
    let ry = rect.1;
    let n = works.len().min(vh);
    // o framebuffer a partir da primeira linha do retângulo, cortado em fatias de linhas inteiras (sem sobreposição)
    let mut rest: &'a mut [u32] = &mut dst[ry * pitch_px..];
    let mut done = 0;
    for (k, work) in works.iter_mut().take(n).enumerate() {
        let end = vh * (k + 1) / n;
        let take = ((end - done) * pitch_px).min(rest.len());
        let (band, tail) = core::mem::take(&mut rest).split_at_mut(take);
        rest = tail;
        out.push(Band { dst: band, row0: ry + done, yy: (done, end), work });
        done = end;
    }
    vw * vh
}

/// C3.134: escreve uma faixa planejada por `plan_bands` (mesmos `src`, `pitch_px`, `rect` e `fmt`).
pub fn run_band(src: &YuvView, b: &mut Band, pitch_px: usize, rect: (usize, usize, usize, usize), fmt: FbFormat) {
    let vw = (rect.0 + rect.2).min(pitch_px).saturating_sub(rect.0);
    let vh = b.yy.1;
    blit_rows(src, b.dst, b.row0, pitch_px, rect, (vw, vh), fmt, b.work, b.yy.0, b.yy.1);
}

/// O laço do plano: linhas `yy0..yy1` do retângulo (relativas ao topo), em `dst`, cuja primeira linha é a linha `dst_row0`
/// do framebuffer.
#[allow(clippy::too_many_arguments)]
fn blit_rows(src: &YuvView, dst: &mut [u32], dst_row0: usize, pitch_px: usize, rect: (usize, usize, usize, usize), vis: (usize, usize), fmt: FbFormat, work: &mut PlaneWork, yy0: usize, yy1: usize) {
    let (rx, ry, rw, rh) = rect;
    let (vw, _) = vis;
    let (w, h) = (src.width, src.height);
    if work.xs_key != (w, rw) || work.xs.len() != rw {
        work.xs.clear();
        work.xs.extend((0..rw).map(|x| { let sx = (x * w / rw).min(w - 1); (sx as u32, (sx / 2) as u32) }));
        work.xs_key = (w, rw);
    }
    work.ry.resize(vw, 0);
    work.ru.resize(vw, 0);
    work.rv.resize(vw, 0);
    work.row.resize(vw, 0);
    // C3.176: na ordem de cor nativa o brilho vai dentro do SSE2 (sem passada escalar por pixel); em outra ordem, como antes
    let native = (fmt.red, fmt.green, fmt.blue) == (16, 8, 0);
    let b = fmt.brightness.min(256);
    let mut prev_sy = usize::MAX;
    for yy in yy0..yy1 {
        let sy = (yy * h / rh).min(h - 1);
        let o = (ry + yy - dst_row0) * pitch_px + rx;
        if sy == prev_sy { store_row(&mut dst[o..o + vw], &work.row); continue; }
        prev_sy = sy;
        gather_row(src, sy, &work.xs[..vw], &mut work.ry, &mut work.ru, &mut work.rv);
        // C3.176: linha que nao se repete (reducao, o caso da tela cheia com 1080p) vai convertida direto para o
        // destino, sem passar por `work.row` e sem a copia depois; so a ampliacao guarda a linha para reaproveitar
        let reused = yy + 1 < yy1 && ((yy + 1) * h / rh).min(h - 1) == sy;
        if native && !reused {
            convert_row_dim(&work.ry, &work.ru, &work.rv, &mut dst[o..o + vw], b);
            continue;
        }
        if native { convert_row_dim(&work.ry, &work.ru, &work.rv, &mut work.row, b); }
        else {
            convert_row(&work.ry, &work.ru, &work.rv, &mut work.row);
            for p in work.row.iter_mut() { *p = fmt.pixel(*p); }
        }
        store_row(&mut dst[o..o + vw], &work.row);
    }
}

/// C3.176: amostras Y, U e V de uma linha de origem nas colunas da tabela, sem conferência de limites por pixel: os
/// limites são conferidos uma vez aqui (a tabela só tem colunas `< width` e `valid()` garantiu os planos).
#[inline]
fn gather_row(src: &YuvView, sy: usize, xs: &[(u32, u32)], ry: &mut [u8], ru: &mut [u8], rv: &mut [u8]) {
    let n = xs.len().min(ry.len()).min(ru.len()).min(rv.len());
    let w = src.width;
    let yrow = &src.y[sy * src.y_stride..sy * src.y_stride + w];
    let c0 = (sy / 2) * src.c_stride;
    let cw = w.div_ceil(2);
    debug_assert!(xs[..n].iter().all(|&(sx, cx)| (sx as usize) < w && (cx as usize) < cw));
    match src.chroma {
        Chroma::I420 { u, v } => {
            let (ur, vr) = (&u[c0..c0 + cw], &v[c0..c0 + cw]);
            for k in 0..n {
                // SEGURANCA: k < n <= len de xs/ry/ru/rv; sx < w = len(yrow) e cx < cw = len(ur) = len(vr) (tabela de colunas)
                unsafe {
                    let (sx, cx) = *xs.get_unchecked(k);
                    *ry.get_unchecked_mut(k) = *yrow.get_unchecked(sx as usize);
                    *ru.get_unchecked_mut(k) = *ur.get_unchecked(cx as usize);
                    *rv.get_unchecked_mut(k) = *vr.get_unchecked(cx as usize);
                }
            }
        }
        Chroma::Nv12 { uv } => {
            let uvr = &uv[c0..c0 + 2 * cw];
            for k in 0..n {
                // SEGURANCA: como acima; 2·cx + 1 < 2·cw = len(uvr)
                unsafe {
                    let (sx, cx) = *xs.get_unchecked(k);
                    *ry.get_unchecked_mut(k) = *yrow.get_unchecked(sx as usize);
                    let p = uvr.as_ptr().add(2 * cx as usize) as *const [u8; 2];
                    let [cu, cv] = p.read_unaligned();
                    *ru.get_unchecked_mut(k) = cu;
                    *rv.get_unchecked_mut(k) = cv;
                }
            }
        }
    }
}

/// Cópia com escritas de 128 bits (a memória de vídeo é write-combining ou sem cache; 16 bytes por vez rendem mais).
#[inline]
fn store_row(dst: &mut [u32], src: &[u32]) {
    let n = dst.len().min(src.len());
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{__m128i, _mm_loadu_si128, _mm_storeu_si128};
        let (d, s) = (dst.as_mut_ptr(), src.as_ptr());
        let mut i = 0;
        // SAFETY: `i + 4 <= n` e `n` não passa de nenhum dos dois tamanhos; loadu/storeu não exigem alinhamento.
        unsafe {
            while i + 4 <= n { _mm_storeu_si128(d.add(i) as *mut __m128i, _mm_loadu_si128(s.add(i) as *const __m128i)); i += 4; }
            while i < n { *d.add(i) = *s.add(i); i += 1; }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    dst[..n].copy_from_slice(&src[..n]);
}

/// I420 compacto → NV12 compacto (intercala U e V). Para quem precisa entregar a um plano de hardware.
pub fn i420_to_nv12(f: &YuvFrame, uv: &mut Vec<u8>) {
    let n = f.u.len().min(f.v.len());
    uv.clear();
    uv.reserve(2 * n);
    for i in 0..n { uv.push(f.u[i]); uv.push(f.v[i]); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::to_rgb;
    use alloc::vec;

    fn frame(w: usize, h: usize, seed: u32) -> YuvFrame {
        let mut x = seed.wrapping_mul(2_654_435_761).max(1);
        let mut r = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; (x >> 3) as u8 };
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        YuvFrame { width: w, height: h, y: (0..w * h).map(|_| r()).collect(), u: (0..cw * ch).map(|_| r()).collect(), v: (0..cw * ch).map(|_| r()).collect() }
    }

    /// Referência: o caminho antigo (RGB intermediário + cópia com brilho/formato) no mesmo retângulo.
    fn reference(f: &YuvFrame, pitch: usize, rows: usize, rect: (usize, usize, usize, usize), fmt: FbFormat) -> Vec<u32> {
        let mut rgb = Vec::new();
        to_rgb(f, rect.2, rect.3, &mut rgb);
        let mut fb = vec![0xDEAD_BEEFu32; pitch * rows];
        for y in 0..rect.3 { for x in 0..rect.2 {
            let (fx, fy) = (rect.0 + x, rect.1 + y);
            if fx < pitch && fy < rows { fb[fy * pitch + fx] = fmt.pixel(rgb[y * rect.2 + x]); }
        } }
        fb
    }

    #[test]
    fn one_pass_matches_rgb_buffer_then_copy_for_every_scale_format_and_brightness() {
        let fmts = [FbFormat::NATIVE, FbFormat { red: 0, green: 8, blue: 16, brightness: 256 }, FbFormat { red: 16, green: 8, blue: 0, brightness: 140 }];
        for (w, h) in [(64, 36), (33, 17), (160, 90)] {
            let f = frame(w, h, (w * h) as u32);
            for rect in [(0, 0, w, h), (5, 3, w / 2 + 1, h / 2 + 1), (7, 2, w * 2 + 3, h * 2 + 1)] {
                for fmt in fmts {
                    let (pitch, rows) = (rect.0 + rect.2 + 9, rect.1 + rect.3 + 4);
                    let mut fb = vec![0xDEAD_BEEFu32; pitch * rows];
                    let n = blit_to_fb(&YuvView::i420(&f), &mut fb, pitch, rect, fmt, &mut PlaneWork::default());
                    assert_eq!(n, rect.2 * rect.3);
                    assert!(fb == reference(&f, pitch, rows, rect, fmt), "{w}x{h} rect {rect:?} fmt {fmt:?}");
                }
            }
        }
    }

    #[test]
    fn nv12_and_i420_views_give_the_same_pixels() {
        let f = frame(48, 30, 7);
        let mut uv = Vec::new();
        i420_to_nv12(&f, &mut uv);
        let nv = YuvView { width: 48, height: 30, y: &f.y, y_stride: 48, c_stride: 48, chroma: Chroma::Nv12 { uv: &uv } };
        let (mut a, mut b) = (vec![0u32; 100 * 60], vec![0u32; 100 * 60]);
        let mut work = PlaneWork::default();
        blit_to_fb(&YuvView::i420(&f), &mut a, 100, (3, 4, 90, 50), FbFormat::NATIVE, &mut work);
        blit_to_fb(&nv, &mut b, 100, (3, 4, 90, 50), FbFormat::NATIVE, &mut work);
        assert!(a == b);
    }

    #[test]
    fn strides_wider_than_the_image_are_respected() {
        let f = frame(20, 10, 3);
        let (ys, cs) = (32, 16);
        let mut y = vec![0u8; ys * 10];
        let (mut u, mut v) = (vec![0u8; cs * 5], vec![0u8; cs * 5]);
        for r in 0..10 { y[r * ys..r * ys + 20].copy_from_slice(&f.y[r * 20..r * 20 + 20]); }
        for r in 0..5 { u[r * cs..r * cs + 10].copy_from_slice(&f.u[r * 10..r * 10 + 10]); v[r * cs..r * cs + 10].copy_from_slice(&f.v[r * 10..r * 10 + 10]); }
        let padded = YuvView { width: 20, height: 10, y: &y, y_stride: ys, c_stride: cs, chroma: Chroma::I420 { u: &u, v: &v } };
        let (mut a, mut b) = (vec![0u32; 40 * 20], vec![0u32; 40 * 20]);
        let mut work = PlaneWork::default();
        blit_to_fb(&YuvView::i420(&f), &mut a, 40, (1, 1, 37, 17), FbFormat::NATIVE, &mut work);
        blit_to_fb(&padded, &mut b, 40, (1, 1, 37, 17), FbFormat::NATIVE, &mut work);
        assert!(a == b);
    }

    #[test]
    fn only_the_rectangle_is_touched_and_it_is_clipped_to_the_framebuffer() {
        let f = frame(16, 16, 9);
        let mut fb = vec![7u32; 30 * 20];
        let n = blit_to_fb(&YuvView::i420(&f), &mut fb, 30, (20, 12, 16, 16), FbFormat::NATIVE, &mut PlaneWork::default());
        assert_eq!(n, 10 * 8, "recortado a 10 colunas x 8 linhas");
        for y in 0..20 { for x in 0..30 {
            let inside = (20..30).contains(&x) && (12..20).contains(&y);
            assert_eq!(fb[y * 30 + x] != 7, inside, "({x},{y})");
        } }
        assert_eq!(blit_to_fb(&YuvView::i420(&f), &mut fb, 30, (30, 0, 4, 4), FbFormat::NATIVE, &mut PlaneWork::default()), 0);
    }

    #[test]
    fn bands_written_one_by_one_match_the_single_pass_for_any_band_count() {
        // C3.134: as faixas (uma por thread) juntas escrevem exatamente o mesmo que a passada unica, inclusive recortadas
        let f = frame(50, 28, 11);
        let fmt = FbFormat { red: 0, green: 8, blue: 16, brightness: 200 };
        for rect in [(0, 0, 50, 28), (4, 3, 77, 41), (10, 20, 60, 40), (2, 1, 3, 2)] {
            let (pitch, rows) = (90, 45);
            let mut one = vec![0xDEAD_BEEFu32; pitch * rows];
            let n1 = blit_to_fb(&YuvView::i420(&f), &mut one, pitch, rect, fmt, &mut PlaneWork::default());
            for nb in [1usize, 2, 3, 4, 7, 64] {
                let mut fb = vec![0xDEAD_BEEFu32; pitch * rows];
                let mut works: Vec<PlaneWork> = (0..nb).map(|_| PlaneWork::default()).collect();
                let mut bands = Vec::new();
                let v = YuvView::i420(&f);
                let n = plan_bands(&v, &mut fb, pitch, rect, &mut works, &mut bands);
                assert_eq!(n, n1, "rect {rect:?} faixas {nb}");
                assert!(bands.len() <= nb);
                for b in bands.iter_mut().rev() { run_band(&v, b, pitch, rect, fmt); } // ordem nao importa
                drop(bands);
                assert!(fb == one, "rect {rect:?} faixas {nb}");
            }
        }
        let mut fb = vec![0u32; 10 * 10];
        let mut works = vec![PlaneWork::default()];
        let mut bands = Vec::new();
        assert_eq!(plan_bands(&YuvView::i420(&f), &mut fb, 10, (10, 0, 4, 4), &mut works, &mut bands), 0);
        assert!(bands.is_empty());
    }

    #[test]
    fn broken_frames_are_refused_instead_of_reading_out_of_bounds() {
        let mut f = frame(16, 16, 1);
        f.u.truncate(10);
        let mut fb = vec![0u32; 64 * 64];
        assert_eq!(blit_to_fb(&YuvView::i420(&f), &mut fb, 64, (0, 0, 32, 32), FbFormat::NATIVE, &mut PlaneWork::default()), 0);
        assert!(fb.iter().all(|&p| p == 0));
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use alloc::vec;
    extern crate std;

    /// `cargo test --release -p mp3core yuvplane::bench -- --ignored --nocapture`: custo de um quadro 1080p NV12 na tela
    /// cheia do Surface Go (1800x1012 dentro de 1800x1200), com e sem brilho por software.
    #[test]
    #[ignore]
    fn plane_1080p_to_surface_go() {
        let (w, h) = (1920usize, 1080usize);
        let y: std::vec::Vec<u8> = (0..w * h).map(|i| (i * 7 % 251) as u8).collect();
        let uv: std::vec::Vec<u8> = (0..w * h / 2).map(|i| (i * 13 % 241) as u8).collect();
        let v = YuvView { width: w, height: h, y: &y, y_stride: w, c_stride: w, chroma: Chroma::Nv12 { uv: &uv } };
        let mut fb = vec![0u32; 1800 * 1200];
        for (name, b) in [("brilho 100%", 256u32), ("brilho 78% (software)", 200)] {
            let fmt = FbFormat { red: 16, green: 8, blue: 0, brightness: b };
            let mut work = PlaneWork::default();
            blit_to_fb(&v, &mut fb, 1800, (0, 94, 1800, 1012), fmt, &mut work);
            let n = 30;
            let t0 = std::time::Instant::now();
            for _ in 0..n { blit_to_fb(&v, &mut fb, 1800, (0, 94, 1800, 1012), fmt, &mut work); }
            std::println!("[bench] plano 1080p -> 1800x1012, {}: {:.2} ms/quadro (uma thread, host)", name, t0.elapsed().as_secs_f64() * 1000.0 / n as f64);
        }
    }
}
