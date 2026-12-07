//! Folha de ícones (PNG para olhar) e SVGs de `assets/icons/files/`.
//!   FER_ICON_DIR=/tmp/icones  -> grava a folha PNG
//!   FER_BLESS=1               -> regrava os SVGs em assets/icons/files/
use fer_core::fileicons::{self, Icon, ALL};
use fer_core::gfx::{rgb, Canvas};
use std::{fs, path::Path};

#[test]
fn svgs_in_the_repo_match_the_code_and_the_sheet_renders() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/files");
    let bless = std::env::var("FER_BLESS").is_ok();
    if bless { fs::create_dir_all(&dir).unwrap(); }
    for i in ALL {
        let want = fileicons::svg(i, 1.6);
        let f = dir.join(format!("{}.svg", i.name()));
        if bless { fs::write(&f, &want).unwrap(); continue; }
        let have = fs::read_to_string(&f).unwrap_or_else(|_| panic!("{} ausente: rode com FER_BLESS=1", f.display()));
        assert_eq!(have, want, "{} difere do codigo (FER_BLESS=1 regrava)", i.name());
    }
    if let Ok(out) = std::env::var("FER_ICON_DIR") {
        let (w, h) = (16 * 96 / 2 + 24, 96 * 2 + 40 + 60);
        let mut cv = Canvas::new(w, h);
        cv.fill(rgb(0x1c, 0x1c, 0x1e));
        for (n, i) in ALL.iter().enumerate() {
            let (cx, cy) = (60.0 + (n % 8) as f32 * 96.0, 60.0 + (n / 8) as f32 * 110.0);
            fileicons::draw(&mut cv, *i, cx, cy, 64.0, 1.4, i.color());
        }
        // tamanhos pequenos (barra lateral/abas)
        for (n, i) in ALL.iter().enumerate() { fileicons::draw(&mut cv, *i, 40.0 + n as f32 * 44.0, 270.0, 22.0, 1.6, if matches!(i, Icon::Folder | Icon::File | Icon::Text | Icon::Image | Icon::Audio | Icon::Video | Icon::Archive | Icon::Code) { i.color() } else { 0xc4c4ce }); }
        fs::create_dir_all(&out).unwrap();
        let mut rgbv = Vec::new();
        for p in &cv.px { rgbv.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        let f = fs::File::create(Path::new(&out).join("folha.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb); enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgbv).unwrap();
    }
}
