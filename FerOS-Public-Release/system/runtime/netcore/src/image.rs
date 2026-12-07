//! Decodificadores de imagem (PNG e JPEG) para o navegador, `no_std`, testados no host.
//!
//! **PNG** (decodificador próprio + `miniz_oxide`): profundidades 1/2/4/8/16, tipos cinza, RGB, paleta (com `tRNS`),
//! cinza+alfa e RGBA; **sem entrelaçamento Adam7** (recusado) e sem verificar o CRC dos blocos (o Adler-32 do zlib é verificado).
//! **JPEG** (`zune-jpeg`): baseline e progressivo; CMYK recusado.
//! GIF, WebP, SVG, AVIF… **não** são suportados. O alfa é composto sobre branco; o resultado é reduzido (média de área) para caber
//! em `max_w`×`max_h`. Imagens acima de [`MAX_PIXELS`] são recusadas antes de decodificar (a memória do app é pequena).
use alloc::vec;
use alloc::vec::Vec;

/// Limite de pixels da imagem de ENTRADA (1 Mpx ≈ 1280×780). O heap do app é de 32 MiB e a decodificação precisa de
/// buffers temporários (PNG: ~2×4 bytes/pixel); fotos maiores NÃO são mostradas (aparece o texto alternativo).
pub const MAX_PIXELS: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImgError { Unsupported, Corrupt, TooBig }

/// Pixels 0xAARRGGBB (sempre opacos: o alfa já foi composto sobre branco).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image { pub w: u32, pub h: u32, pub px: Vec<u32> }

pub fn looks_like_image(b: &[u8]) -> bool { is_png(b) || is_jpeg(b) }
fn is_png(b: &[u8]) -> bool { b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) }
fn is_jpeg(b: &[u8]) -> bool { b.starts_with(&[0xff, 0xd8, 0xff]) }

/// Decodifica e reduz para caber em `max_w`×`max_h` (nunca amplia).
pub fn decode(bytes: &[u8], max_w: u32, max_h: u32) -> Result<Image, ImgError> {
    let img = if is_png(bytes) { png(bytes, MAX_PIXELS)? } else if is_jpeg(bytes) { jpeg(bytes)? } else { return Err(ImgError::Unsupported) };
    Ok(fit_down(img, max_w.max(1), max_h.max(1)))
}

/// Como `decode`, mas com limite de pixels próprio para PNG (o visualizador de imagens aceita mais que o navegador). JPEG segue o limite padrão.
pub fn decode_png_cap(bytes: &[u8], max_w: u32, max_h: u32, cap: u64) -> Result<Image, ImgError> {
    if !is_png(bytes) { return Err(ImgError::Unsupported); }
    Ok(fit_down(png(bytes, cap)?, max_w.max(1), max_h.max(1)))
}

/// Dimensões sem decodificar (para reservar espaço): `(largura, altura)`.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if is_png(bytes) && bytes.len() >= 24 { return Some((u32::from_be_bytes(bytes[16..20].try_into().ok()?), u32::from_be_bytes(bytes[20..24].try_into().ok()?))); }
    if is_jpeg(bytes) {
        let mut d = zune_jpeg::JpegDecoder::new(bytes);
        d.decode_headers().ok()?;
        let i = d.info()?;
        return Some((i.width as u32, i.height as u32));
    }
    None
}

fn white(r: u32, g: u32, b: u32, a: u32) -> u32 {
    let m = |c: u32| (c * a + 255 * (255 - a) + 127) / 255;
    0xff00_0000 | m(r) << 16 | m(g) << 8 | m(b)
}

fn jpeg(b: &[u8]) -> Result<Image, ImgError> {
    use zune_core::options::DecoderOptions;
    let opts = DecoderOptions::default().set_max_width(4096).set_max_height(4096);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(b, opts);
    d.decode_headers().map_err(|_| ImgError::Corrupt)?;
    let i = d.info().ok_or(ImgError::Corrupt)?;
    let (w, h) = (i.width as u32, i.height as u32);
    if w == 0 || h == 0 { return Err(ImgError::Corrupt); }
    if (w as u64) * (h as u64) > MAX_PIXELS { return Err(ImgError::TooBig); }
    let raw = d.decode().map_err(|_| ImgError::Corrupt)?;
    let n = (w * h) as usize;
    let ch = raw.len() / n;
    if (ch != 3 && ch != 1 && ch != 4) || raw.len() < n * ch { return Err(ImgError::Unsupported); }
    let px = match ch {
        3 => raw.chunks_exact(3).map(|p| 0xff00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect(),
        1 => raw.iter().map(|&g| 0xff00_0000 | (g as u32) * 0x0001_0101).collect(),
        _ => return Err(ImgError::Unsupported), // 4 canais (RGBA/CMYK): nao
    };
    Ok(Image { w, h, px })
}

fn be16(b: &[u8]) -> u32 { (b[0] as u32) << 8 | b[1] as u32 }

fn png(b: &[u8], cap: u64) -> Result<Image, ImgError> {
    let mut i = 8;
    let (mut w, mut h, mut depth, mut ctype, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut have_hdr = false;
    let mut plte: Vec<u8> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    let mut ended = false;
    while i + 8 <= b.len() {
        let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
        let ty = &b[i + 4..i + 8];
        let data_end = i + 8 + len;
        if data_end + 4 > b.len() { break; }
        let d = &b[i + 8..data_end];
        match ty {
            b"IHDR" => {
                if d.len() < 13 { return Err(ImgError::Corrupt); }
                w = u32::from_be_bytes([d[0], d[1], d[2], d[3]]); h = u32::from_be_bytes([d[4], d[5], d[6], d[7]]);
                depth = d[8]; ctype = d[9]; interlace = d[12];
                if d[10] != 0 || d[11] != 0 { return Err(ImgError::Unsupported); }
                have_hdr = true;
            }
            b"PLTE" => plte = d.to_vec(),
            b"tRNS" => trns = d.to_vec(),
            b"IDAT" => { if idat.len() + d.len() > 16 * 1024 * 1024 { return Err(ImgError::TooBig); } idat.extend_from_slice(d); }
            b"IEND" => { ended = true; break; }
            _ => {}
        }
        i = data_end + 4;
    }
    if !have_hdr || idat.is_empty() || !ended { return Err(ImgError::Corrupt); }
    if w == 0 || h == 0 { return Err(ImgError::Corrupt); }
    if (w as u64) * (h as u64) > cap { return Err(ImgError::TooBig); }
    if interlace != 0 { return Err(ImgError::Unsupported); }
    let chans = match ctype { 0 => 1, 2 => 3, 3 => 1, 4 => 2, 6 => 4, _ => return Err(ImgError::Corrupt) };
    let ok_depth = match ctype { 0 => matches!(depth, 1 | 2 | 4 | 8 | 16), 3 => matches!(depth, 1 | 2 | 4 | 8), _ => matches!(depth, 8 | 16) };
    if !ok_depth { return Err(ImgError::Corrupt); }
    if ctype == 3 && plte.is_empty() { return Err(ImgError::Corrupt); }
    let bits = chans * depth as usize;
    let stride = (w as usize * bits).div_ceil(8);
    let bpp = bits.div_ceil(8).max(1);
    let need = (stride + 1) * h as usize;
    let mut raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&idat, need + 16).map_err(|_| ImgError::Corrupt)?;
    if raw.len() < need { return Err(ImgError::Corrupt); }
    raw.truncate(need);
    // desfiltra no lugar
    let mut prev = vec![0u8; stride];
    let mut cur = vec![0u8; stride];
    let mut out: Vec<u32> = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        let line = &raw[y * (stride + 1)..(y + 1) * (stride + 1)];
        let f = line[0];
        cur.copy_from_slice(&line[1..]);
        for x in 0..stride {
            let a = if x >= bpp { cur[x - bpp] as i32 } else { 0 };
            let up = prev[x] as i32;
            let c = if x >= bpp { prev[x - bpp] as i32 } else { 0 };
            let add = match f {
                0 => 0,
                1 => a,
                2 => up,
                3 => (a + up) / 2,
                4 => { let p = a + up - c; let (pa, pb, pc) = ((p - a).abs(), (p - up).abs(), (p - c).abs()); if pa <= pb && pa <= pc { a } else if pb <= pc { up } else { c } }
                _ => return Err(ImgError::Corrupt),
            };
            cur[x] = cur[x].wrapping_add(add as u8);
        }
        // linha -> pixels
        let sample = |idx: usize| -> u32 { // idx-esima amostra da linha (profundidade `depth`), em 0..2^depth-1 (16 bits: valor cheio)
            match depth {
                8 => cur[idx] as u32,
                16 => be16(&cur[idx * 2..]),
                d => { let per = 8 / d as usize; let byte = cur[idx / per]; let shift = 8 - d as usize * (idx % per + 1); ((byte >> shift) & ((1u8 << d) - 1)) as u32 }
            }
        };
        let to8 = |v: u32| -> u32 { match depth { 16 => v >> 8, 8 => v, d => v * 255 / ((1u32 << d) - 1) } };
        for x in 0..w as usize {
            let px = match ctype {
                0 => {
                    let v = sample(x);
                    let a = if trns.len() >= 2 && be16(&trns) == v { 0 } else { 255 };
                    let g = to8(v);
                    white(g, g, g, a)
                }
                2 => {
                    let (r, g, bl) = (sample(x * 3), sample(x * 3 + 1), sample(x * 3 + 2));
                    let a = if trns.len() >= 6 && be16(&trns) == r && be16(&trns[2..]) == g && be16(&trns[4..]) == bl { 0 } else { 255 };
                    white(to8(r), to8(g), to8(bl), a)
                }
                3 => {
                    let k = sample(x) as usize;
                    if k * 3 + 2 >= plte.len() { return Err(ImgError::Corrupt); }
                    white(plte[k * 3] as u32, plte[k * 3 + 1] as u32, plte[k * 3 + 2] as u32, *trns.get(k).unwrap_or(&255) as u32)
                }
                4 => { let g = to8(sample(x * 2)); white(g, g, g, to8(sample(x * 2 + 1))) }
                _ => white(to8(sample(x * 4)), to8(sample(x * 4 + 1)), to8(sample(x * 4 + 2)), to8(sample(x * 4 + 3))),
            };
            out.push(px);
        }
        core::mem::swap(&mut prev, &mut cur);
    }
    Ok(Image { w, h, px: out })
}

/// PNG **em fluxo, já reduzido**: descomprime linha a linha (miniz_oxide em fluxo), desfiltra e vai somando os pixels em caixas de média de
/// área, então a memória gasta é só o arquivo + a imagem final (um PNG 4K RGBA precisaria de ~70 MB pelo caminho comum).
/// Devolve a imagem reduzida (nunca amplia) e as dimensões originais. `cap` limita largura×altura da imagem de entrada.
pub fn decode_png_fit(b: &[u8], max_w: u32, max_h: u32, cap: u64) -> Result<(Image, (u32, u32)), ImgError> {
    use miniz_oxide::inflate::stream::{inflate, InflateState};
    use miniz_oxide::{DataFormat, MZFlush, MZStatus};
    if !is_png(b) { return Err(ImgError::Unsupported); }
    let mut i = 8;
    let (mut w, mut h, mut depth, mut ctype, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut have_hdr = false;
    let (mut plte, mut trns): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    let mut idat: Vec<&[u8]> = Vec::new();
    while i + 8 <= b.len() {
        let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
        let ty = &b[i + 4..i + 8];
        let data_end = i + 8 + len;
        if data_end + 4 > b.len() { break; }
        let d = &b[i + 8..data_end];
        match ty {
            b"IHDR" => {
                if d.len() < 13 { return Err(ImgError::Corrupt); }
                w = u32::from_be_bytes([d[0], d[1], d[2], d[3]]); h = u32::from_be_bytes([d[4], d[5], d[6], d[7]]);
                depth = d[8]; ctype = d[9]; interlace = d[12];
                if d[10] != 0 || d[11] != 0 { return Err(ImgError::Unsupported); }
                have_hdr = true;
            }
            b"PLTE" => plte = d.to_vec(),
            b"tRNS" => trns = d.to_vec(),
            b"IDAT" => idat.push(d),
            b"IEND" => break,
            _ => {}
        }
        i = data_end + 4;
    }
    if !have_hdr || idat.is_empty() || w == 0 || h == 0 { return Err(ImgError::Corrupt); }
    if (w as u64) * (h as u64) > cap { return Err(ImgError::TooBig); }
    if interlace != 0 { return Err(ImgError::Unsupported); }
    let chans = match ctype { 0 => 1, 2 => 3, 3 => 1, 4 => 2, 6 => 4, _ => return Err(ImgError::Corrupt) };
    let ok_depth = match ctype { 0 => matches!(depth, 1 | 2 | 4 | 8 | 16), 3 => matches!(depth, 1 | 2 | 4 | 8), _ => matches!(depth, 8 | 16) };
    if !ok_depth || (ctype == 3 && plte.is_empty()) { return Err(ImgError::Corrupt); }
    let bits = chans * depth as usize;
    let stride = (w as usize * bits).div_ceil(8);
    let bpp = bits.div_ceil(8).max(1);
    // tamanho final
    let sc = (max_w.max(1) as f32 / w as f32).min(max_h.max(1) as f32 / h as f32).min(1.0);
    let (nw, nh) = (((w as f32 * sc) as u32).clamp(1, w), ((h as f32 * sc) as u32).clamp(1, h));
    let colcnt: Vec<u32> = { let mut c = vec![0u32; nw as usize]; for x in 0..w as u64 { c[(x * nw as u64 / w as u64) as usize] += 1; } c };
    let mut acc = vec![0u32; nw as usize * 3];
    let mut out: Vec<u32> = Vec::with_capacity((nw * nh) as usize);
    let (mut band, mut band_rows) = (0u32, 0u32);
    let mut prev = vec![0u8; stride];
    let mut cur = vec![0u8; stride];
    let mut line = vec![0u8; stride + 1];
    let mut fill = 0usize;
    let mut y = 0u32;
    let mut state = InflateState::new_boxed(DataFormat::Zlib);
    let mut obuf = vec![0u8; 64 * 1024];

    let flush_band = |acc: &mut Vec<u32>, out: &mut Vec<u32>, rows: u32| {
        for ox in 0..nw as usize {
            let n = (colcnt[ox] * rows).max(1);
            out.push(0xff00_0000 | (acc[ox * 3] / n) << 16 | (acc[ox * 3 + 1] / n) << 8 | acc[ox * 3 + 2] / n);
        }
        for a in acc.iter_mut() { *a = 0; }
    };
    // uma linha completa (`line`): desfiltra, converte e soma na caixa
    let row = |line: &[u8], prev: &mut Vec<u8>, cur: &mut Vec<u8>, y: u32, acc: &mut Vec<u32>, out: &mut Vec<u32>, band: &mut u32, band_rows: &mut u32| -> Result<(), ImgError> {
        let f = line[0];
        cur.copy_from_slice(&line[1..]);
        for x in 0..stride {
            let a = if x >= bpp { cur[x - bpp] as i32 } else { 0 };
            let up = prev[x] as i32;
            let c = if x >= bpp { prev[x - bpp] as i32 } else { 0 };
            let add = match f {
                0 => 0, 1 => a, 2 => up, 3 => (a + up) / 2,
                4 => { let p = a + up - c; let (pa, pb, pc) = ((p - a).abs(), (p - up).abs(), (p - c).abs()); if pa <= pb && pa <= pc { a } else if pb <= pc { up } else { c } }
                _ => return Err(ImgError::Corrupt),
            };
            cur[x] = cur[x].wrapping_add(add as u8);
        }
        let oy = (y as u64 * nh as u64 / h as u64) as u32;
        if oy != *band { flush_band(acc, out, *band_rows); *band = oy; *band_rows = 0; }
        *band_rows += 1;
        let sample = |idx: usize| -> u32 {
            match depth {
                8 => cur[idx] as u32,
                16 => be16(&cur[idx * 2..]),
                d => { let per = 8 / d as usize; let byte = cur[idx / per]; let shift = 8 - d as usize * (idx % per + 1); ((byte >> shift) & ((1u8 << d) - 1)) as u32 }
            }
        };
        let to8 = |v: u32| -> u32 { match depth { 16 => v >> 8, 8 => v, d => v * 255 / ((1u32 << d) - 1) } };
        for x in 0..w as usize {
            let px = match ctype {
                0 => { let v = sample(x); let a = if trns.len() >= 2 && be16(&trns) == v { 0 } else { 255 }; let g = to8(v); white(g, g, g, a) }
                2 => {
                    let (r, g, bl) = (sample(x * 3), sample(x * 3 + 1), sample(x * 3 + 2));
                    let a = if trns.len() >= 6 && be16(&trns) == r && be16(&trns[2..]) == g && be16(&trns[4..]) == bl { 0 } else { 255 };
                    white(to8(r), to8(g), to8(bl), a)
                }
                3 => {
                    let k = sample(x) as usize;
                    if k * 3 + 2 >= plte.len() { return Err(ImgError::Corrupt); }
                    white(plte[k * 3] as u32, plte[k * 3 + 1] as u32, plte[k * 3 + 2] as u32, *trns.get(k).unwrap_or(&255) as u32)
                }
                4 => { let g = to8(sample(x * 2)); white(g, g, g, to8(sample(x * 2 + 1))) }
                _ => white(to8(sample(x * 4)), to8(sample(x * 4 + 1)), to8(sample(x * 4 + 2)), to8(sample(x * 4 + 3))),
            };
            let ox = (x as u64 * nw as u64 / w as u64) as usize;
            acc[ox * 3] += (px >> 16) & 255; acc[ox * 3 + 1] += (px >> 8) & 255; acc[ox * 3 + 2] += px & 255;
        }
        core::mem::swap(prev, cur);
        Ok(())
    };

    'chunks: for (ci, chunk) in idat.iter().enumerate() {
        let mut input: &[u8] = chunk;
        let last = ci + 1 == idat.len();
        loop {
            let r = inflate(&mut state, input, &mut obuf, if last { MZFlush::Finish } else { MZFlush::None });
            input = &input[r.bytes_consumed..];
            let mut o = &obuf[..r.bytes_written];
            while !o.is_empty() {
                let take = (stride + 1 - fill).min(o.len());
                line[fill..fill + take].copy_from_slice(&o[..take]);
                fill += take;
                o = &o[take..];
                if fill == stride + 1 {
                    if y >= h { break 'chunks; }
                    row(&line, &mut prev, &mut cur, y, &mut acc, &mut out, &mut band, &mut band_rows)?;
                    y += 1;
                    fill = 0;
                }
            }
            match r.status {
                Ok(MZStatus::StreamEnd) => break 'chunks,
                Ok(_) => { if r.bytes_consumed == 0 && r.bytes_written == 0 { break; } }
                Err(miniz_oxide::MZError::Buf) => { if r.bytes_consumed == 0 && r.bytes_written == 0 { break; } }
                Err(_) => return Err(ImgError::Corrupt),
            }
        }
    }
    if y < h { return Err(ImgError::Corrupt); }
    flush_band(&mut acc, &mut out, band_rows);
    if out.len() != (nw * nh) as usize { return Err(ImgError::Corrupt); }
    Ok((Image { w: nw, h: nh, px: out }, (w, h)))
}

/// Reduz por média de área para caber na caixa, mantendo a proporção. Nunca amplia.
pub fn fit_down(img: Image, max_w: u32, max_h: u32) -> Image {
    if img.w <= max_w && img.h <= max_h { return img; }
    let s = (max_w as f32 / img.w as f32).min(max_h as f32 / img.h as f32);
    let (nw, nh) = (((img.w as f32 * s) as u32).max(1), ((img.h as f32 * s) as u32).max(1));
    let mut out = Vec::with_capacity((nw * nh) as usize);
    for y in 0..nh {
        let (y0, y1) = ((y as u64 * img.h as u64 / nh as u64) as u32, (((y + 1) as u64 * img.h as u64 / nh as u64) as u32).max((y as u64 * img.h as u64 / nh as u64) as u32 + 1).min(img.h));
        for x in 0..nw {
            let (x0, x1) = ((x as u64 * img.w as u64 / nw as u64) as u32, (((x + 1) as u64 * img.w as u64 / nw as u64) as u32).max((x as u64 * img.w as u64 / nw as u64) as u32 + 1).min(img.w));
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for yy in y0..y1 { for xx in x0..x1 {
                let p = img.px[(yy * img.w + xx) as usize];
                r += (p >> 16) & 255; g += (p >> 8) & 255; b += p & 255; n += 1;
            } }
            let n = n.max(1);
            out.push(0xff00_0000 | (r / n) << 16 | (g / n) << 8 | b / n);
        }
    }
    Image { w: nw, h: nh, px: out }
}

#[cfg(test)]
mod tests;
