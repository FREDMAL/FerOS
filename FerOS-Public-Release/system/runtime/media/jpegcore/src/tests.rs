use super::*;
use std::{fs, string::String, vec::Vec};

fn data(name: &str) -> Vec<u8> { fs::read(std::format!("{}/tests/data/{}", env!("CARGO_MANIFEST_DIR"), name)).unwrap() }

/// (largura, altura, pixels 0xFFRRGGBB) de uma referencia do Pillow
fn reference(name: &str) -> Option<(u32, u32, Vec<u32>)> {
    let b = fs::read(std::format!("{}/tests/data/{}", env!("CARGO_MANIFEST_DIR"), name)).ok()?;
    let (w, h) = (u32::from_le_bytes(b[0..4].try_into().unwrap()), u32::from_le_bytes(b[4..8].try_into().unwrap()));
    let px = b[8..].chunks_exact(3).map(|p| 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
    Some((w, h, px))
}

/// (erro medio por canal, erro maximo)
fn diff(a: &Image, w: u32, h: u32, px: &[u32]) -> (f32, u32) {
    assert_eq!((a.w, a.h), (w, h), "dimensoes");
    let (mut sum, mut max) = (0u64, 0u32);
    for (p, q) in a.px.iter().zip(px) {
        for sh in [16, 8, 0] { let d = ((p >> sh & 255) as i32 - (q >> sh & 255) as i32).unsigned_abs(); sum += d as u64; max = max.max(d); }
    }
    (sum as f32 / (a.px.len() * 3) as f32, max)
}

fn check(name: &str, scales: &[usize], mean: f32) {
    let b = data(&std::format!("{}.jpg", name));
    for &s in scales {
        let Some((w, h, px)) = reference(&std::format!("{}.s{}.rgb", name, s)) else { continue };
        let (img, _) = decode_scaled(&b, s, 100_000_000).unwrap_or_else(|e| panic!("{name} escala {s}: {e:?}"));
        let (m, mx) = diff(&img, w, h, &px);
        std::println!("{name} 1/{s}: erro medio {m:.2}, maximo {mx}");
        assert!(m < mean, "{name} 1/{s}: erro medio {m}");
    }
}

#[test]
fn baseline_444_matches_libjpeg_closely() { check("b444", &[1], 1.0); }
#[test]
fn baseline_subsampled_and_gray_match_libjpeg() { check("b420", &[1], 1.5); check("b422", &[1], 1.5); check("gray", &[1], 1.0); check("small", &[1], 6.0); }
#[test]
fn progressive_matches_libjpeg() { check("p420", &[1], 1.5); check("p444", &[1], 1.0); check("pgray", &[1], 1.0); }
/// Referencia = a imagem inteira do libjpeg reduzida por media de area (o que a reducao na IDCT quer aproximar).
fn box_down(w: u32, h: u32, px: &[u32], s: u32) -> Image {
    let (nw, nh) = (w.div_ceil(s), h.div_ceil(s));
    let mut out = Vec::new();
    for y in 0..nh { for x in 0..nw {
        let (mut r, mut g, mut b, mut c) = (0u32, 0u32, 0u32, 0u32);
        for yy in y * s..((y + 1) * s).min(h) { for xx in x * s..((x + 1) * s).min(w) { let p = px[(yy * w + xx) as usize]; r += p >> 16 & 255; g += p >> 8 & 255; b += p & 255; c += 1; } }
        out.push(0xFF00_0000 | (r / c) << 16 | (g / c) << 8 | b / c);
    } }
    Image { w: nw, h: nh, px: out }
}
#[test]
fn reduction_inside_the_idct_matches_the_box_filtered_full_decode() {
    for name in ["big420", "bigp420"] {
        let (w, h, full) = reference("big420.s1.rgb").unwrap();
        let b = data(&std::format!("{}.jpg", name));
        for s in [2u32, 4, 8] {
            let want = box_down(w, h, &full, s);
            let (img, _) = decode_scaled(&b, s as usize, 1 << 30).unwrap();
            let (m, mx) = diff(&img, want.w, want.h, &want.px);
            std::println!("{name} 1/{s}: erro medio {m:.2}, maximo {mx}");
            assert!(m < 2.0, "{name} 1/{s}: {m}");
        }
    }
    // e a de escala 1 continua perto do libjpeg
    check("big420", &[1], 2.0);
    check("bigp420", &[1], 2.0);
}
#[test]
fn baseline_and_progressive_of_the_same_picture_agree_at_every_scale() {
    let (a, b) = (data("big420.jpg"), data("bigp420.jpg"));
    for s in [1, 2, 4, 8] {
        let (x, _) = decode_scaled(&a, s, 1 << 30).unwrap();
        let (y, _) = decode_scaled(&b, s, 1 << 30).unwrap();
        let (m, _) = diff(&x, y.w, y.h, &y.px);
        assert!(m < 2.0, "1/{s}: {m}");
    }
}

#[test]
fn exif_orientation_is_applied_like_pillow() {
    for o in 1..=8u8 {
        let b = data(&std::format!("exif{}.jpg", o));
        let inf = info(&b).unwrap();
        assert_eq!(inf.orientation, o);
        let (w, h, px) = reference(&std::format!("exif{}.oriented.rgb", o)).unwrap();
        let img = decode(&b, 10_000, 10_000, 1 << 30).unwrap();
        let (m, _) = diff(&img, w, h, &px);
        assert!(m < 1.5, "orientacao {o}: {m}");
        assert_eq!(img.w > img.h, o < 5, "orientacao {o}");
    }
}

#[test]
fn exif_thumbnail_is_found_oriented_and_fast_path_is_used() {
    let b = data("exif6.jpg");
    let inf = info(&b).unwrap();
    let (o, n) = inf.thumb.expect("miniatura EXIF");
    assert_eq!(&b[o..o + 2], &[0xFF, 0xD8]);
    let t = thumbnail(&b, 64, 1 << 30).unwrap();
    // a miniatura 160x120 foi girada pela orientacao 6: fica em pe e cabe em 64
    assert!(t.h > t.w && t.h <= 64 && t.w <= 64, "{}x{}", t.w, t.h);
    // so os primeiros bytes bastam para a miniatura (o arquivo pode ter sido lido pela metade)
    let head = &b[..o + n];
    assert!(thumbnail(head, 64, 1 << 30).is_ok());
    // sem miniatura: reduz a foto
    let t = thumbnail(&data("b420.jpg"), 64, 1 << 30).unwrap();
    assert!(t.w <= 64 && t.h <= 64 && t.w > 0);
}

#[test]
fn best_scale_never_goes_below_the_target_size() {
    assert_eq!(best_scale(4000, 3000, 96, 96), 8);
    assert_eq!(best_scale(4000, 3000, 1000, 700), 4);
    assert_eq!(best_scale(4000, 3000, 2500, 2000), 1);
    assert_eq!(best_scale(100, 100, 500, 500), 1);
    let (w, h) = (4000u32, 3000u32);
    for (mw, mh) in [(96, 96), (800, 600), (1920, 1080), (200, 3000)] {
        let s = best_scale(w, h, mw, mh) as u32;
        assert!(w.div_ceil(s) >= mw.min(w) || h.div_ceil(s) >= mh.min(h) || s == 1, "{mw}x{mh} s={s}");
    }
}

#[test]
fn garbage_truncated_and_hostile_input_never_panics() {
    assert_eq!(decode(b"nao e jpeg", 10, 10, 1 << 30).unwrap_err(), Error::NotJpeg);
    assert!(decode(&[], 10, 10, 1 << 30).is_err());
    let b = data("bigp420.jpg");
    for cut in [10usize, 100, 400, b.len() / 3, b.len() / 2, b.len() - 3] {
        let _ = decode(&b[..cut], 100, 100, 1 << 30);
    }
    // corrompe bytes em varios pontos
    let mut seed = 12345u32;
    for _ in 0..300 {
        let mut c = b.clone();
        for _ in 0..6 { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); let i = (seed >> 8) as usize % c.len(); c[i] = (seed >> 3) as u8; }
        let _ = decode(&c, 100, 100, 1 << 30);
        let _ = thumbnail(&c, 48, 1 << 30);
    }
    let b = data("b420.jpg");
    for _ in 0..300 {
        let mut c = b.clone();
        for _ in 0..6 { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); let i = (seed >> 8) as usize % c.len(); c[i] = (seed >> 3) as u8; }
        let _ = decode(&c, 100, 100, 1 << 30);
    }
    // limite de pixels
    assert_eq!(decode_scaled(&data("big420.jpg"), 1, 1000).unwrap_err(), Error::TooBig);
}

#[test]
fn orient_and_fit_down_helpers() {
    let img = Image { w: 3, h: 2, px: (0..6).map(|i| 0xFF00_0000 | i).collect() };
    let r = orient(img.clone(), 6);
    assert_eq!((r.w, r.h), (2, 3));
    assert_eq!(r.px[0] & 255, 3, "canto de baixo-esquerda vai para cima-esquerda em 90 horario");
    assert_eq!(orient(img.clone(), 1).px, img.px);
    let big = Image { w: 100, h: 50, px: alloc::vec![0xFF10_2030; 5000] };
    let f = fit_down(big, 20, 20);
    assert_eq!((f.w, f.h), (20, 10));
    assert!(f.px.iter().all(|&p| p == 0xFF10_2030));
    let _: String = String::new();
}

#[test]
fn restart_intervals_in_baseline_progressive_and_gray() {
    check("r420", &[1], 1.5);
    check("rp420", &[1], 1.5);
    check("rgray", &[1], 1.0);
    // com restart a imagem e identica a sem restart
    let (a, _) = decode_scaled(&data("r420.jpg"), 1, 1 << 30).unwrap();
    let (b, _) = decode_scaled(&data("b420.jpg"), 1, 1 << 30).unwrap();
    assert_eq!(a.px, b.px);
}
