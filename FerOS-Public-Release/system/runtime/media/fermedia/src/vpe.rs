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
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    for r in 0..h.min(dd.height as usize) {
        if let (Some(d), Some(s)) = (dst.get_mut(r * p..r * p + w), y.get(r * w..r * w + w)) { d.copy_from_slice(s); }
    }
    for (plane, off) in [(u, dd.uv_off as usize), (v, dd.v_off as usize)] {
        for r in 0..ch {
            if let (Some(d), Some(s)) = (dst.get_mut(off + r * cp..off + r * cp + cw), plane.get(r * cw..r * cw + cw)) { d.copy_from_slice(s); }
        }
    }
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
