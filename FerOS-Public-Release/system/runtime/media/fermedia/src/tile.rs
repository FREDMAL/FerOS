//! Endereçamento **Tile-Y** (o arranjo que o MFX do Gen9 exige para a superfície decodificada) e leitura de linhas.
//!
//! Um tile Y tem 4 KiB: 128 bytes de largura × 32 linhas, guardados em 8 colunas de 16 bytes (OWord), cada coluna com
//! as 32 linhas seguidas (512 bytes). Os tiles vêm em ordem de linha da superfície. No Gen8+ não há "swizzle" do bit 6.
//! O presenter lê a superfície por aqui (Video Processing Engine: tile → linha → escala/BT.601 na passada do plano).

pub const TILE_W: usize = 128;
pub const TILE_H: usize = 32;
pub const TILE_BYTES: usize = 4096;

/// Byte `(x, y)` de uma superfície Tile-Y com `pitch` bytes por linha (múltiplo de 128).
#[inline]
pub fn tiley_offset(pitch: usize, x: usize, y: usize) -> usize {
    let tile = (y / TILE_H) * (pitch / TILE_W) + x / TILE_W;
    let (xb, yr) = (x % TILE_W, y % TILE_H);
    tile * TILE_BYTES + (xb / 16) * (16 * TILE_H) + yr * 16 + (xb % 16)
}

/// Copia `out.len()` bytes da linha `y` (a partir da coluna 0) de um plano Tile-Y para `out`: 16 bytes por vez.
pub fn read_row(plane: &[u8], pitch: usize, y: usize, out: &mut [u8]) {
    let mut x = 0;
    while x < out.len() {
        let o = tiley_offset(pitch, x, y);
        let n = (16 - x % 16).min(out.len() - x);
        match plane.get(o..o + n) { Some(s) => out[x..x + n].copy_from_slice(s), None => out[x..x + n].fill(0) }
        x += n;
    }
}

/// Escreve uma linha num plano Tile-Y (testes e o caminho de software que preenche superfícies tiled).
pub fn write_row(plane: &mut [u8], pitch: usize, y: usize, row: &[u8]) {
    let mut x = 0;
    while x < row.len() {
        let o = tiley_offset(pitch, x, y);
        let n = (16 - x % 16).min(row.len() - x);
        if let Some(d) = plane.get_mut(o..o + n) { d.copy_from_slice(&row[x..x + n]); }
        x += n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn tile_y_layout_matches_the_gen9_definition() {
        let pitch = 256; // 2 tiles de largura
        assert_eq!(tiley_offset(pitch, 0, 0), 0);
        assert_eq!(tiley_offset(pitch, 15, 0), 15);
        assert_eq!(tiley_offset(pitch, 16, 0), 512, "2ª coluna OWord começa depois das 32 linhas da 1ª");
        assert_eq!(tiley_offset(pitch, 0, 1), 16);
        assert_eq!(tiley_offset(pitch, 0, 31), 31 * 16);
        assert_eq!(tiley_offset(pitch, 127, 31), 7 * 512 + 31 * 16 + 15);
        assert_eq!(tiley_offset(pitch, 128, 0), 4096, "tile à direita");
        assert_eq!(tiley_offset(pitch, 0, 32), 2 * 4096, "tile de baixo");
        // ida e volta: cada byte num lugar diferente
        let (w, h) = (pitch, 64);
        let mut plane = vec![0u8; w * h];
        for y in 0..h { let row: alloc::vec::Vec<u8> = (0..w).map(|x| (x * 7 + y * 13) as u8).collect(); write_row(&mut plane, pitch, y, &row); }
        let mut seen = vec![false; w * h];
        for y in 0..h { for x in 0..w { let o = tiley_offset(pitch, x, y); assert!(!seen[o]); seen[o] = true; } }
        let mut out = vec![0u8; 200];
        read_row(&plane, pitch, 37, &mut out);
        assert!(out.iter().enumerate().all(|(x, &v)| v == (x * 7 + 37 * 13) as u8));
    }
}
