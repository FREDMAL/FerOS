//! **Video Processing Engine** do FerMedia: o que acontece entre a superfície decodificada e a de saída.
//!
//! * GPU → saída: NV12 **Tile-Y** (MFX) → NV12 **linear** já recortado ao tamanho visível (o presenter lê linhas
//!   seguidas, sem conhecer tiles).
//! * CPU → saída: I420 compacto dos decodificadores Rust → superfície I420 com passo alinhado.
//! * Escala, BT.601 e brilho continuam numa passada só, no plano do presenter (`mp3core::yuvplane`), direto no
//!   framebuffer: não há uma segunda cópia RGB.
//!
//! E a ordem: o MFX entrega imagens em ordem de **decodificação** (quadros B depois dos P de que dependem). [`Reorder`]
//! as devolve em ordem de **exibição** com uma janela pequena, como o decodificador por software já fazia.
use crate::surface::{Layout, SurfDesc};
use crate::tile;
use alloc::vec::Vec;

/// NV12 Tile-Y (`src`, geometria `sd`) → NV12 linear (`dst`, geometria `dd`), `dd.width`×`dd.height` visíveis.
///
/// C3.176: copia **um tile inteiro por vez** (4 KiB seguidos na origem: 8 colunas de 16 bytes × 32 linhas), linha a
/// linha do tile, 16 bytes por vez. A versão anterior ([`detile_nv12_rows`], a referência dos testes) andava linha a
/// linha da imagem e recalculava o endereço Tile-Y a cada 16 bytes.
pub fn detile_nv12(src: &[u8], sd: &SurfDesc, dst: &mut [u8], dd: &SurfDesc) {
    debug_assert!(sd.layout == Layout::Nv12TileY && dd.layout == Layout::Nv12Linear);
    let (w, h) = (dd.width.min(sd.width) as usize, dd.height.min(sd.height) as usize);
    let (sp, dp) = (sd.pitch as usize, dd.pitch as usize);
    let (y_src, uv_src) = src.split_at(sd.uv_off.min(src.len() as u32) as usize);
    let (y_dst, uv_dst) = dst.split_at_mut((dd.uv_off as usize).min(dst.len()));
    detile_plane(y_src, sp, y_dst, dp, w, h);
    detile_plane(uv_src, sp, uv_dst, dp, w.div_ceil(2) * 2, h.div_ceil(2));
    pad_black(dst, dd, w, h);
}

/// C27.6: P010 Tile-Y (10 bits nos bits altos de cada palavra de 16) → NV12 linear de 8 bits: fica o byte de cima, que é
/// a amostra de 10 bits sem os 2 de baixo, o mesmo corte do decodificador por software. `sd.width` conta **bytes**
/// (2 por amostra), como `gen9::hwhevc::surf_desc` a monta.
pub fn detile_p010(src: &[u8], sd: &SurfDesc, dst: &mut [u8], dd: &SurfDesc) {
    debug_assert!(sd.layout == Layout::Nv12TileY && dd.layout == Layout::Nv12Linear);
    let (w, h) = (dd.width.min(sd.width / 2) as usize, dd.height.min(sd.height) as usize);
    let (sp, dp) = (sd.pitch as usize, dd.pitch as usize);
    let (y_src, uv_src) = src.split_at(sd.uv_off.min(src.len() as u32) as usize);
    let (y_dst, uv_dst) = dst.split_at_mut((dd.uv_off as usize).min(dst.len()));
    detile_plane16(y_src, sp, y_dst, dp, w, h);
    detile_plane16(uv_src, sp, uv_dst, dp, w.div_ceil(2) * 2, h.div_ceil(2));
    pad_black(dst, dd, w, h);
}
/// Um plano Tile-Y de palavras de 16 bits → bytes altos, `w` amostras × `h` linhas (um tile tem 64 amostras × 32 linhas).
fn detile_plane16(src: &[u8], pitch: usize, dst: &mut [u8], dp: usize, w: usize, h: usize) {
    if pitch < tile::TILE_W || pitch % tile::TILE_W != 0 { return; }
    let (tiles_x, tw) = (pitch / tile::TILE_W, tile::TILE_W / 2);
    for ty in 0..h.div_ceil(tile::TILE_H) {
        let rows = (h - ty * tile::TILE_H).min(tile::TILE_H);
        for tx in 0..w.div_ceil(tw) {
            let base = (ty * tiles_x + tx) * tile::TILE_BYTES;
            let Some(t) = src.get(base..base + tile::TILE_BYTES) else { return };
            let x0 = tx * tw;
            let cols = (w - x0).min(tw);
            for r in 0..rows {
                let o = (ty * tile::TILE_H + r) * dp + x0;
                let Some(d) = dst.get_mut(o..o + cols) else { return };
                for (c, d) in d.chunks_mut(8).enumerate() {
                    let s = &t[c * 512 + r * 16..c * 512 + r * 16 + 16];
                    #[cfg(target_arch = "x86_64")]
                    if d.len() == 8 {
                        // SAFETY: SSE2 existe em todo x86-64; `s` tem 16 bytes e `d` tem 8.
                        unsafe {
                            use core::arch::x86_64::*;
                            let v = _mm_srli_epi16(_mm_loadu_si128(s.as_ptr() as *const __m128i), 8);
                            _mm_storel_epi64(d.as_mut_ptr() as *mut __m128i, _mm_packus_epi16(v, v));
                        }
                        continue;
                    }
                    for (k, p) in d.iter_mut().enumerate() { *p = s[2 * k + 1]; }
                }
            }
        }
    }
}

/// C27.5: a parte da saída que a imagem (`w`×`h`) não cobre fica preta. O decodificador não a escreve: sem isto ficava o
/// que estava na memória (zeros = verde, ou um pedaço de outro quadro). Com a imagem do tamanho da saída, não faz nada.
pub fn pad_black(dst: &mut [u8], dd: &SurfDesc, w: usize, h: usize) {
    let (dw, dh) = (dd.width as usize, dd.height as usize);
    if w >= dw && h >= dh { return; }
    let planes: [(usize, usize, usize, usize, usize, usize, u8); 3] = match dd.layout {
        Layout::I420Linear => {
            let cp = dd.c_pitch() as usize;
            let c = (cp, w.div_ceil(2), h.div_ceil(2), dw.div_ceil(2), dh.div_ceil(2));
            [(0, dd.pitch as usize, w, h, dw, dh, 16), (dd.uv_off as usize, c.0, c.1, c.2, c.3, c.4, 128), (dd.v_off as usize, c.0, c.1, c.2, c.3, c.4, 128)]
        }
        _ => [(0, dd.pitch as usize, w, h, dw, dh, 16), (dd.uv_off as usize, dd.pitch as usize, w.div_ceil(2) * 2, h.div_ceil(2), dw.div_ceil(2) * 2, dh.div_ceil(2), 128), (0, 0, 0, 0, 0, 0, 0)],
    };
    for (off, pitch, w, h, dw, dh, v) in planes {
        for y in 0..dh {
            let x0 = if y < h { w } else { 0 };
            if x0 >= dw { continue; }
            if let Some(r) = dst.get_mut(off + y * pitch + x0..off + y * pitch + dw) { r.fill(v); }
        }
    }
}

/// Um plano Tile-Y (`pitch` múltiplo de 128) → linear, `w` bytes × `h` linhas.
fn detile_plane(src: &[u8], pitch: usize, dst: &mut [u8], dp: usize, w: usize, h: usize) {
    if pitch < tile::TILE_W || pitch % tile::TILE_W != 0 { return; }
    let tiles_x = pitch / tile::TILE_W;
    for ty in 0..h.div_ceil(tile::TILE_H) {
        let rows = (h - ty * tile::TILE_H).min(tile::TILE_H);
        for tx in 0..w.div_ceil(tile::TILE_W) {
            let base = (ty * tiles_x + tx) * tile::TILE_BYTES;
            let Some(t) = src.get(base..base + tile::TILE_BYTES) else { return };
            let x0 = tx * tile::TILE_W;
            let cols = (w - x0).min(tile::TILE_W);
            for r in 0..rows {
                let o = (ty * tile::TILE_H + r) * dp + x0;
                let Some(d) = dst.get_mut(o..o + cols) else { return };
                if cols == tile::TILE_W {
                    // 8 OWords da linha r: coluna c começa em c·512 + r·16 dentro do tile
                    for c in 0..8 { d[c * 16..c * 16 + 16].copy_from_slice(&t[c * 512 + r * 16..c * 512 + r * 16 + 16]); }
                } else {
                    let mut x = 0;
                    while x < cols { let n = (cols - x).min(16); let s = (x / 16) * 512 + r * 16; d[x..x + n].copy_from_slice(&t[s..s + n]); x += n; }
                }
            }
        }
    }
}

/// A versão linha a linha (referência dos testes e da comparação de desempenho).
pub fn detile_nv12_rows(src: &[u8], sd: &SurfDesc, dst: &mut [u8], dd: &SurfDesc) {
    debug_assert!(sd.layout == Layout::Nv12TileY && dd.layout == Layout::Nv12Linear);
    let (w, h) = (dd.width.min(sd.width) as usize, dd.height.min(sd.height) as usize);
    let (sp, dp) = (sd.pitch as usize, dd.pitch as usize);
    let (y_src, uv_src) = src.split_at(sd.uv_off as usize);
    for y in 0..h {
        let o = y * dp;
        if let Some(row) = dst.get_mut(o..o + w) { tile::read_row(y_src, sp, y, row); }
    }
    let cw = w.div_ceil(2) * 2;
    for y in 0..h.div_ceil(2) {
        let o = dd.uv_off as usize + y * dp;
        if let Some(row) = dst.get_mut(o..o + cw) { tile::read_row(uv_src, sp, y, row); }
    }
}

/// I420 compacto (`w`×`h`, planos Y, U, V) → superfície I420 `dd` (passo alinhado).
pub fn pack_i420(y: &[u8], u: &[u8], v: &[u8], w: usize, h: usize, dst: &mut [u8], dd: &SurfDesc) {
    debug_assert!(dd.layout == Layout::I420Linear);
    let (p, cp) = (dd.pitch as usize, dd.c_pitch() as usize);
    let cw = w.div_ceil(2);
    // C27.5: um quadro maior que a saída (o vídeo mudou de tamanho no meio) é recortado; antes a linha invadia a seguinte
    let (vw, vh) = (w.min(dd.width as usize), h.min(dd.height as usize));
    let (vcw, vch) = (vw.div_ceil(2), vh.div_ceil(2));
    for r in 0..vh {
        if let (Some(d), Some(s)) = (dst.get_mut(r * p..r * p + vw), y.get(r * w..r * w + vw)) { d.copy_from_slice(s); }
    }

    for (plane, off) in [(u, dd.uv_off as usize), (v, dd.v_off as usize)] {
        for r in 0..vch {
            if let (Some(d), Some(s)) = (dst.get_mut(off + r * cp..off + r * cp + vcw), plane.get(r * cw..r * cw + vcw)) { d.copy_from_slice(s); }
        }
    }
    pad_black(dst, dd, vw, vh);
}

/// Ordem de exibição: guarda até `depth` imagens e solta a de menor tempo quando passa disso (ou no fim).
pub struct Reorder<T> { q: Vec<(i64, T)>, pub depth: usize }

impl<T> Reorder<T> {
    pub fn new(depth: usize) -> Self { Reorder { q: Vec::new(), depth } }
    pub fn push(&mut self, pts: i64, t: T) { self.q.push((pts, t)); }
    fn take_min(&mut self) -> Option<(i64, T)> {
        let i = self.q.iter().enumerate().min_by_key(|(_, x)| x.0).map(|(i, _)| i)?;
        Some(self.q.swap_remove(i))
    }
    /// A próxima a mostrar, se a janela encheu.
    pub fn pop(&mut self) -> Option<(i64, T)> { if self.q.len() > self.depth { self.take_min() } else { None } }
    /// Fim do vídeo: solta tudo, em ordem.
    pub fn drain(&mut self) -> Option<(i64, T)> { self.take_min() }
    pub fn len(&self) -> usize { self.q.len() }
    pub fn is_empty(&self) -> bool { self.q.is_empty() }
    /// Pulo: devolve tudo (para o chamador soltar as superfícies).
    pub fn clear(&mut self) -> Vec<T> { self.q.drain(..).map(|x| x.1).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn c276_p010_em_tiles_vira_nv12_de_8_bits() {
        for (vw, vh) in [(200u32, 70u32), (61, 33), (64, 32), (190, 66)] {
            let sd = crate::gen9::hwhevc::surf_desc(vw, vh, true);
            let dd = SurfDesc::nv12_scanout(vw, vh);
            assert_eq!((sd.width, sd.height), (vw.div_ceil(64) * 128, vh.div_ceil(64) * 64));
            let mut src = vec![0u8; sd.size as usize];
            let y10 = |x: usize, y: usize| ((x * 7 + y * 13) % 1024) as u16;
            let c10 = |x: usize, y: usize| ((x * 5 + y * 3 + 99) % 1024) as u16;
            let (ys, uvs) = src.split_at_mut(sd.uv_off as usize);
            let linha = |y: usize, f: &dyn Fn(usize, usize) -> u16| -> Vec<u8> { (0..sd.pitch as usize / 2).flat_map(|x| (f(x, y) << 6).to_le_bytes()).collect() };
            for y in 0..sd.height as usize { tile::write_row(ys, sd.pitch as usize, y, &linha(y, &y10)); }
            for y in 0..sd.height as usize / 2 { tile::write_row(uvs, sd.pitch as usize, y, &linha(y, &c10)); }
            let mut dst = vec![0xEEu8; dd.size as usize];
            detile_p010(&src, &sd, &mut dst, &dd);
            for y in 0..vh as usize { for x in 0..vw as usize { assert_eq!(dst[y * dd.pitch as usize + x], (y10(x, y) >> 2) as u8, "Y {x},{y}"); } }
            for y in 0..vh.div_ceil(2) as usize { for x in 0..vw.div_ceil(2) as usize * 2 { assert_eq!(dst[dd.uv_off as usize + y * dd.pitch as usize + x], (c10(x, y) >> 2) as u8, "UV {x},{y}"); } }
        }
    }

    #[test]
    fn tiled_nv12_becomes_cropped_linear_nv12_pixel_for_pixel() {
        let (cw, ch, vw, vh) = (64u32, 48u32, 60u32, 46u32); // codificado 64×48, visível 60×46
        let sd = SurfDesc::nv12_tiley(cw, ch);
        let dd = SurfDesc::nv12_linear(vw, vh);
        let mut src = vec![0u8; sd.size as usize];
        let (ys, uvs) = src.split_at_mut(sd.uv_off as usize);
        for y in 0..ch as usize { let row: Vec<u8> = (0..sd.pitch as usize).map(|x| (x + 3 * y) as u8).collect(); tile::write_row(ys, sd.pitch as usize, y, &row); }
        for y in 0..(ch / 2) as usize { let row: Vec<u8> = (0..sd.pitch as usize).map(|x| (200 + x + y) as u8).collect(); tile::write_row(uvs, sd.pitch as usize, y, &row); }
        let mut dst = vec![0u8; dd.size as usize];
        detile_nv12(&src, &sd, &mut dst, &dd);
        let mut reference = vec![0u8; dd.size as usize];
        detile_nv12_rows(&src, &sd, &mut reference, &dd);
        assert!(dst == reference, "por tile = linha a linha");
        // tamanhos que nao fecham tiles (largura e altura quebradas)
        for (w, h) in [(1920u32, 1080u32), (130, 33), (17, 5)] {
            let sd2 = SurfDesc::nv12_tiley(w.div_ceil(16) * 16, h.div_ceil(16) * 16);
            let dd2 = SurfDesc::nv12_linear(w, h);
            let s2: Vec<u8> = (0..sd2.size as usize).map(|i| (i * 31 % 253) as u8).collect();
            let (mut a, mut b) = (vec![1u8; dd2.size as usize], vec![1u8; dd2.size as usize]);
            detile_nv12(&s2, &sd2, &mut a, &dd2);
            detile_nv12_rows(&s2, &sd2, &mut b, &dd2);
            assert!(a == b, "{w}x{h}");
        }
        for y in 0..vh as usize { for x in 0..vw as usize { assert_eq!(dst[y * dd.pitch as usize + x], (x + 3 * y) as u8); } }
        for y in 0..(vh / 2) as usize { for x in 0..vw as usize { assert_eq!(dst[dd.uv_off as usize + y * dd.pitch as usize + x], (200 + x + y) as u8); } }
    }

    #[test]
    fn i420_frames_are_packed_with_aligned_pitch() {
        let (w, h) = (10usize, 6usize);
        let y: Vec<u8> = (0..w * h).map(|i| i as u8).collect();
        let u = vec![1u8; 15];
        let v = vec![2u8; 15];
        let dd = SurfDesc::i420(w as u32, h as u32);
        let mut dst = vec![0u8; dd.size as usize];
        pack_i420(&y, &u, &v, w, h, &mut dst, &dd);
        assert_eq!(&dst[64..74], &y[10..20], "linha 1 no passo de 64");
        assert_eq!(dst[dd.uv_off as usize + 32], 1);
        assert_eq!(dst[dd.v_off as usize + 2 * 32 + 4], 2);
    }

    /// C27.5: imagem menor que a saída (etiqueta do MP4 maior que o vídeo): a sobra é preta, nunca zero (verde).
    #[test]
    fn c275_a_sobra_da_saida_fica_preta_e_um_quadro_maior_e_recortado() {
        let sd = SurfDesc::nv12_tiley(64, 48);
        let src = vec![77u8; sd.size as usize];
        for dd in [SurfDesc::nv12_scanout(100, 70), SurfDesc::nv12_linear(64, 70), SurfDesc::nv12_linear(100, 48)] {
            let mut dst = vec![0u8; dd.size as usize];
            detile_nv12(&src, &sd, &mut dst, &dd);
            for y in 0..dd.height as usize { for x in 0..dd.width as usize {
                let v = dst[y * dd.pitch as usize + x];
                assert_eq!(v, if x < 64 && y < 48 { 77 } else { 16 }, "Y {x},{y}");
                let c = dst[dd.uv_off as usize + y / 2 * dd.pitch as usize + x / 2 * 2];
                assert_eq!(c, if x < 64 && y < 48 { 77 } else { 128 }, "UV {x},{y}");
            } }
        }
        // software: quadro 10x6 numa saída 16x10, e 20x12 numa de 16x10
        let dd = SurfDesc::i420(16, 10);
        for (w, h) in [(10usize, 6usize), (20, 12), (16, 10)] {
            let mut dst = vec![0u8; dd.size as usize];
            pack_i420(&vec![90; w * h], &vec![91; w.div_ceil(2) * h.div_ceil(2)], &vec![92; w.div_ceil(2) * h.div_ceil(2)], w, h, &mut dst, &dd);
            for y in 0..10 { for x in 0..16 {
                let dentro = x < w && y < h;
                assert_eq!(dst[y * dd.pitch as usize + x], if dentro { 90 } else { 16 }, "{w}x{h} {x},{y}");
                assert_eq!(dst[dd.uv_off as usize + y / 2 * dd.c_pitch() as usize + x / 2], if dentro { 91 } else { 128 });
                assert_eq!(dst[dd.v_off as usize + y / 2 * dd.c_pitch() as usize + x / 2], if dentro { 92 } else { 128 });
            } }
        }
        let mut b = vec![0u8; dd.size as usize];
        dd.fill_black(&mut b);
        assert!(b[..dd.uv_off as usize].iter().all(|&v| v == 16) && b[dd.uv_off as usize..].iter().all(|&v| v == 128));
    }

    #[test]
    fn decode_order_becomes_display_order() {
        // I0 P3 B1 B2 P6 B4 B5 (tempos em ordem de decodificação)
        let mut r = Reorder::new(2);
        let mut out = Vec::new();
        for (k, pts) in [0i64, 3, 1, 2, 6, 4, 5].into_iter().enumerate() {
            r.push(pts, k);
            while let Some((p, _)) = r.pop() { out.push(p); }
        }
        while let Some((p, _)) = r.drain() { out.push(p); }
        assert_eq!(out, vec![0, 1, 2, 3, 4, 5, 6]);
        r.push(9, 0);
        assert_eq!(r.clear(), vec![0]);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    extern crate std;

    /// `cargo test --release -p fermedia vpe::bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn detile_1080p() {
        let sd = SurfDesc::nv12_tiley(1920, 1088);
        let dd = SurfDesc::nv12_linear(1920, 1080);
        let src: std::vec::Vec<u8> = (0..sd.size as usize).map(|i| (i * 31 % 253) as u8).collect();
        let mut dst = std::vec![0u8; dd.size as usize];
        let n = 30;
        for (name, f) in [("linha a linha (C3.175)", detile_nv12_rows as fn(&[u8], &SurfDesc, &mut [u8], &SurfDesc)), ("por tile (C3.176)", detile_nv12)] {
            f(&src, &sd, &mut dst, &dd);
            let t0 = std::time::Instant::now();
            for _ in 0..n { f(&src, &sd, &mut dst, &dd); }
            std::println!("[bench] detile NV12 1920x1080 {}: {:.2} ms/quadro (host)", name, t0.elapsed().as_secs_f64() * 1000.0 / n as f64);
        }
    }
}
