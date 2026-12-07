use super::*;

fn enc_png(w: u32, h: u32, ct: png::ColorType, depth: png::BitDepth, data: &[u8], f: impl FnOnce(&mut png::Encoder<&mut Vec<u8>>)) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(ct); e.set_depth(depth);
        f(&mut e);
        e.write_header().unwrap().write_image_data(data).unwrap();
    }
    out
}
fn rgb_data(w: u32, h: u32) -> Vec<u8> { (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); [(x * 255 / w.max(1)) as u8, (y * 255 / h.max(1)) as u8, 77] }).collect() }

#[test]
fn rgb8_png_decodes_exactly_with_every_filter() {
    let (w, h) = (23, 17);
    let data = rgb_data(w, h);
    for f in [png::FilterType::NoFilter, png::FilterType::Sub, png::FilterType::Up, png::FilterType::Avg, png::FilterType::Paeth] {
        let b = enc_png(w, h, png::ColorType::Rgb, png::BitDepth::Eight, &data, |e| e.set_filter(f));
        let img = decode(&b, 1000, 1000).unwrap();
        assert_eq!((img.w, img.h), (w, h));
        for (i, p) in img.px.iter().enumerate() {
            assert_eq!(*p, 0xff00_0000 | (data[i * 3] as u32) << 16 | (data[i * 3 + 1] as u32) << 8 | data[i * 3 + 2] as u32, "{:?} px {i}", f);
        }
    }
}

#[test]
fn rgba_gray_alpha_and_16_bit_pngs_compose_over_white() {
    // RGBA: um pixel opaco vermelho, um transparente, um 50 % preto
    let b = enc_png(3, 1, png::ColorType::Rgba, png::BitDepth::Eight, &[255, 0, 0, 255, 10, 20, 30, 0, 0, 0, 0, 128], |_| {});
    let i = decode(&b, 10, 10).unwrap();
    assert_eq!(i.px[0], 0xffff0000);
    assert_eq!(i.px[1], 0xffffffff);
    let half = i.px[2] & 255;
    assert!((126..=129).contains(&half), "{half}");
    // cinza 8 e cinza+alfa
    let b = enc_png(2, 1, png::ColorType::Grayscale, png::BitDepth::Eight, &[0, 200], |_| {});
    assert_eq!(decode(&b, 9, 9).unwrap().px, [0xff000000, 0xffc8c8c8]);
    let b = enc_png(1, 1, png::ColorType::GrayscaleAlpha, png::BitDepth::Eight, &[0, 255], |_| {});
    assert_eq!(decode(&b, 9, 9).unwrap().px, [0xff000000]);
    // 16 bits por canal: usa o byte alto
    let b = enc_png(1, 1, png::ColorType::Rgb, png::BitDepth::Sixteen, &[0x12, 0x34, 0xab, 0xcd, 0xff, 0xff], |_| {});
    assert_eq!(decode(&b, 9, 9).unwrap().px, [0xff12abff]);
}

#[test]
fn low_bit_depth_gray_and_palette_pngs_with_transparency() {
    // 1 bit, 10 pixels por linha (linha termina no meio do byte), 2 linhas
    let rows = [0b1010_1010u8, 0b1000_0000, 0b0101_0101, 0b0100_0000];
    let b = enc_png(10, 2, png::ColorType::Grayscale, png::BitDepth::One, &rows, |_| {});
    let i = decode(&b, 99, 99).unwrap();
    let bit = |p: u32| p & 255;
    assert_eq!(i.px.len(), 20);
    assert_eq!([bit(i.px[0]), bit(i.px[1]), bit(i.px[8]), bit(i.px[9])], [255, 0, 255, 0]);
    assert_eq!([bit(i.px[10]), bit(i.px[11]), bit(i.px[18]), bit(i.px[19])], [0, 255, 0, 255]);
    // 4 bits (valor 15 vira 255, 8 vira 136)
    let b = enc_png(2, 1, png::ColorType::Grayscale, png::BitDepth::Four, &[0xf8], |_| {});
    assert_eq!(decode(&b, 9, 9).unwrap().px, [0xffffffff, 0xff888888]);
    // paleta de 2 cores, a segunda 0 % opaca
    let b = enc_png(2, 1, png::ColorType::Indexed, png::BitDepth::Eight, &[0, 1], |e| { e.set_palette(vec![10, 20, 30, 200, 100, 50]); e.set_trns(vec![255, 0]); });
    assert_eq!(decode(&b, 9, 9).unwrap().px, [0xff0a141e, 0xffffffff]);
}

#[test]
fn bad_pngs_are_refused_without_panicking() {
    let good = enc_png(8, 8, png::ColorType::Rgb, png::BitDepth::Eight, &rgb_data(8, 8), |_| {});
    assert!(decode(&good, 99, 99).is_ok());
    for cut in [0, 7, 20, 33, good.len() / 2, good.len() - 5] { assert!(decode(&good[..cut], 99, 99).is_err(), "cortado em {cut}"); }
    // entrelacado: recusado
    let mut il = good.clone(); il[28] = 1;
    assert_eq!(decode(&il, 99, 99), Err(ImgError::Unsupported));
    // dimensoes absurdas: recusa antes de alocar
    let mut big = good.clone(); big[16..20].copy_from_slice(&60000u32.to_be_bytes()); big[20..24].copy_from_slice(&60000u32.to_be_bytes());
    assert_eq!(decode(&big, 99, 99), Err(ImgError::TooBig));
    // zlib corrompido
    let mut bad = good.clone();
    let pos = bad.windows(4).position(|w| w == b"IDAT").unwrap() + 6;
    for b in &mut bad[pos..pos + 6] { *b ^= 0x5a; }
    assert!(decode(&bad, 99, 99).is_err());
    assert_eq!(decode(b"GIF89a....", 9, 9), Err(ImgError::Unsupported));
    assert_eq!(decode(b"", 9, 9), Err(ImgError::Unsupported));
    // lixo aleatorio apos a assinatura nao derruba
    let mut junk = good[..8].to_vec(); junk.extend((0..400u32).map(|i| (i * 31 + 7) as u8));
    assert!(decode(&junk, 9, 9).is_err());
}

fn enc_jpeg(w: u16, h: u16, ct: jpeg_encoder::ColorType, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 95).encode(data, w, h, ct).unwrap();
    out
}

#[test]
fn jpeg_color_and_gray_decode_close_to_the_source() {
    let (w, h) = (40u16, 30u16);
    let data = rgb_data(w as u32, h as u32);
    let b = enc_jpeg(w, h, jpeg_encoder::ColorType::Rgb, &data);
    assert!(looks_like_image(&b));
    assert_eq!(dimensions(&b), Some((40, 30)));
    let img = decode(&b, 1000, 1000).unwrap();
    assert_eq!((img.w, img.h), (40, 30));
    let mut worst = 0i32;
    for (i, p) in img.px.iter().enumerate() {
        for c in 0..3 { worst = worst.max((((p >> (16 - 8 * c)) & 255) as i32 - data[i * 3 + c] as i32).abs()); }
    }
    assert!(worst < 24, "erro maximo {worst}");
    let g: Vec<u8> = (0..16 * 16).map(|i| (i % 16 * 16) as u8).collect();
    let b = enc_jpeg(16, 16, jpeg_encoder::ColorType::Luma, &g);
    let img = decode(&b, 99, 99).unwrap();
    assert_eq!(img.px.len(), 256);
    assert!(img.px.iter().all(|p| (p >> 16 & 255) == (p & 255)), "cinza fica cinza");
    assert!(((img.px[15] & 255) as i32 - 240).abs() < 20);
}

#[test]
fn bad_jpegs_are_refused_without_panicking() {
    let b = enc_jpeg(32, 32, jpeg_encoder::ColorType::Rgb, &rgb_data(32, 32));
    for cut in [3, 10, 100, b.len() / 2] { assert!(decode(&b[..cut], 99, 99).is_err(), "cortado em {cut}"); }
    let mut junk = vec![0xff, 0xd8, 0xff];
    junk.extend((0..500u32).map(|i| (i * 13 + 5) as u8));
    assert!(decode(&junk, 99, 99).is_err());
    let big = enc_jpeg(2000, 1500, jpeg_encoder::ColorType::Luma, &vec![128u8; 2000 * 1500]);
    assert_eq!(decode(&big, 99, 99), Err(ImgError::TooBig));
}

#[test]
fn downscaling_keeps_aspect_never_enlarges_and_averages() {
    let img = Image { w: 4, h: 2, px: vec![0xff000000, 0xffffffff, 0xff000000, 0xffffffff, 0xff000000, 0xffffffff, 0xff000000, 0xffffffff] };
    assert_eq!(fit_down(img.clone(), 100, 100), img, "cabe: igual");
    let s = fit_down(img.clone(), 2, 100);
    assert_eq!((s.w, s.h), (2, 1));
    assert_eq!(s.px[0] & 255, 127, "preto e branco -> cinza medio");
    let s = fit_down(img, 1, 1);
    assert_eq!((s.w, s.h), (1, 1));
    let tall = Image { w: 10, h: 1000, px: vec![0xff123456; 10_000] };
    let s = fit_down(tall, 500, 100);
    assert_eq!((s.w, s.h), (1, 100));
    assert!(s.px.iter().all(|&p| p == 0xff123456));
}
