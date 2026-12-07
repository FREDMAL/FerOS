//! C22.4: imagem sem perdas no formato QOI ("Quite OK Image", qoiformat.org), só RGB. Guarda no disco a foto escolhida
//! como papel de parede: um arquivo de pixels crus da tela do Surface Go (1800 × 1200) teria 8,6 MB; em QOI uma foto
//! fica com 30–60 % disso e um degradê com bem menos. Codifica e decodifica em uma passada, sem tabelas grandes.
//!
//! Os pixels são `0xAARRGGBB` (o formato do `Canvas`); o alfa não é guardado (o papel de parede é opaco) e volta como 0xFF.

use alloc::vec::Vec;

const MAGIC: &[u8; 4] = b"qoif";
const END: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];
const OP_RGB: u8 = 0xFE;
const OP_RGBA: u8 = 0xFF;
const OP_INDEX: u8 = 0x00;
const OP_DIFF: u8 = 0x40;
const OP_LUMA: u8 = 0x80;
const OP_RUN: u8 = 0xC0;
const MASK2: u8 = 0xC0;
/// Teto de pixels que se aceita decodificar (8192 × 8192): um arquivo estragado não pede memória absurda.
pub const MAX_PIXELS: usize = 8192 * 8192;

#[inline]
fn hash(r: u8, g: u8, b: u8, a: u8) -> usize { (r as usize * 3 + g as usize * 5 + b as usize * 7 + a as usize * 11) % 64 }

/// Codifica `px` (`w * h` pixels `0xAARRGGBB`). `None` se as medidas não batem ou passam do teto.
pub fn encode(w: usize, h: usize, px: &[u32]) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w * h > MAX_PIXELS || px.len() != w * h { return None; }
    let mut out = Vec::with_capacity(14 + px.len() * 2 + 8);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(w as u32).to_be_bytes());
    out.extend_from_slice(&(h as u32).to_be_bytes());
    out.push(3); // canais: RGB
    out.push(0); // sRGB
    let mut index = [[0u8; 4]; 64];
    let (mut pr, mut pg, mut pb) = (0u8, 0u8, 0u8);
    let mut run = 0u8;
    for &p in px {
        let (r, g, b) = ((p >> 16) as u8, (p >> 8) as u8, p as u8);
        if (r, g, b) == (pr, pg, pb) {
            run += 1;
            if run == 62 { out.push(OP_RUN | (run - 1)); run = 0; }
            continue;
        }
        if run > 0 { out.push(OP_RUN | (run - 1)); run = 0; }
        let k = hash(r, g, b, 255);
        if index[k] == [r, g, b, 255] {
            out.push(OP_INDEX | k as u8);
        } else {
            index[k] = [r, g, b, 255];
            let dr = r.wrapping_sub(pr) as i8;
            let dg = g.wrapping_sub(pg) as i8;
            let db = b.wrapping_sub(pb) as i8;
            let (dr_dg, db_dg) = (dr.wrapping_sub(dg), db.wrapping_sub(dg));
            if (-2..=1).contains(&dr) && (-2..=1).contains(&dg) && (-2..=1).contains(&db) {
                out.push(OP_DIFF | ((dr + 2) as u8) << 4 | ((dg + 2) as u8) << 2 | (db + 2) as u8);
            } else if (-32..=31).contains(&dg) && (-8..=7).contains(&dr_dg) && (-8..=7).contains(&db_dg) {
                out.push(OP_LUMA | (dg + 32) as u8);
                out.push(((dr_dg + 8) as u8) << 4 | (db_dg + 8) as u8);
            } else {
                out.extend_from_slice(&[OP_RGB, r, g, b]);
            }
        }
        (pr, pg, pb) = (r, g, b);
    }
    if run > 0 { out.push(OP_RUN | (run - 1)); }
    out.extend_from_slice(&END);
    Some(out)
}

/// Decodifica um arquivo QOI (3 ou 4 canais): `(largura, altura, pixels 0xFFRRGGBB)`. `None` se estiver estragado.
pub fn decode(data: &[u8]) -> Option<(usize, usize, Vec<u32>)> {
    if data.len() < 14 + END.len() || &data[0..4] != MAGIC { return None; }
    let w = u32::from_be_bytes(data[4..8].try_into().ok()?) as usize;
    let h = u32::from_be_bytes(data[8..12].try_into().ok()?) as usize;
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX_PIXELS || !(3..=4).contains(&data[12]) { return None; }
    let n = w * h;
    let mut px = Vec::new();
    px.try_reserve_exact(n).ok()?;
    let mut index = [[0u8; 4]; 64];
    let (mut r, mut g, mut b, mut a) = (0u8, 0u8, 0u8, 255u8);
    let body = &data[14..data.len() - END.len()];
    let mut i = 0;
    while px.len() < n {
        let op = *body.get(i)?;
        i += 1;
        if op == OP_RGB {
            let s = body.get(i..i + 3)?; (r, g, b) = (s[0], s[1], s[2]); i += 3;
        } else if op == OP_RGBA {
            let s = body.get(i..i + 4)?; (r, g, b, a) = (s[0], s[1], s[2], s[3]); i += 4;
        } else {
            match op & MASK2 {
                OP_INDEX => { [r, g, b, a] = index[op as usize]; }
                OP_DIFF => {
                    r = r.wrapping_add((op >> 4 & 3).wrapping_sub(2));
                    g = g.wrapping_add((op >> 2 & 3).wrapping_sub(2));
                    b = b.wrapping_add((op & 3).wrapping_sub(2));
                }
                OP_LUMA => {
                    let s = *body.get(i)?; i += 1;
                    let dg = (op & 0x3F).wrapping_sub(32);
                    r = r.wrapping_add(dg.wrapping_sub(8).wrapping_add(s >> 4));
                    g = g.wrapping_add(dg);
                    b = b.wrapping_add(dg.wrapping_sub(8).wrapping_add(s & 0x0F));
                }
                _ => {
                    // OP_RUN: repete o pixel anterior (1 a 62 vezes)
                    let k = ((op & 0x3F) as usize + 1).min(n - px.len());
                    let p = 0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
                    px.extend(core::iter::repeat_n(p, k));
                    continue;
                }
            }
        }
        index[hash(r, g, b, a)] = [r, g, b, a];
        px.push(0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32);
    }
    Some((w, h, px))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn roundtrip(w: usize, h: usize, px: &[u32]) -> usize {
        let e = encode(w, h, px).expect("codifica");
        let (dw, dh, d) = decode(&e).expect("decodifica");
        assert_eq!((dw, dh), (w, h));
        for (k, (a, b)) in px.iter().zip(d.iter()).enumerate() { assert_eq!(a | 0xFF00_0000, *b, "pixel {k}"); }
        e.len()
    }

    #[test]
    fn c224_qoi_ida_e_volta_sem_perdas() {
        // degradê, ruído, preto puro, repetições longas e cores que voltam (índice)
        let (w, h) = (97, 61);
        let mut px = vec![0u32; w * h];
        let mut s = 0x1234_5678u32;
        for y in 0..h {
            for x in 0..w {
                s ^= s << 13; s ^= s >> 17; s ^= s << 5;
                px[y * w + x] = match (y / 10) % 4 {
                    0 => 0xFF00_0000 | ((x * 255 / w) as u32) << 16 | ((y * 4) as u32) << 8 | 0x40,
                    1 => s | 0xFF00_0000,
                    2 => 0xFF00_0000,
                    _ => [0xFFFF0000, 0xFF00FF00, 0xFF0000FF][x % 3],
                };
            }
        }
        roundtrip(w, h, &px);
        roundtrip(1, 1, &[0xFF000000]);
        roundtrip(1, 1, &[0xFFABCDEF]);
        roundtrip(300, 1, &vec![0xFF102030; 300]);
    }

    #[test]
    fn c224_qoi_degrade_fica_pequeno() {
        let (w, h) = (1800, 1200);
        let px: Vec<u32> = (0..w * h).map(|i| { let (x, y) = (i % w, i / w); 0xFF00_0000 | ((x * 255 / w) as u32) << 16 | ((y * 255 / h) as u32) << 8 | 0x80 }).collect();
        let n = roundtrip(w, h, &px);
        assert!(n < w * h, "degradê de 1800x1200 em {n} bytes (cru seriam {})", w * h * 4);
    }

    #[test]
    fn c224_qoi_recusa_arquivo_estragado() {
        assert!(decode(b"").is_none());
        assert!(decode(b"qoif\0\0\0\x01\0\0\0\x01\x03\0").is_none(), "sem corpo nem fim");
        let mut e = encode(4, 4, &[0xFF123456; 16]).unwrap();
        e[4..8].copy_from_slice(&100_000u32.to_be_bytes()); // 100000 x 4 pixels: o corpo acaba antes
        assert!(decode(&e).is_none());
        let mut big = encode(1, 1, &[0]).unwrap();
        big[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
        big[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode(&big).is_none(), "medidas absurdas");
        assert!(encode(2, 2, &[0; 3]).is_none());
    }
}
