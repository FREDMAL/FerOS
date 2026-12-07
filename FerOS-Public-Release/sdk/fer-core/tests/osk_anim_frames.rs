//! Grava a animação do teclado na tela quadro a quadro (abrir e fechar), para revisar a curva:
//!   FER_SNAP_DIR=/tmp/osk cargo test -p fer-core --test osk_anim_frames -- --ignored
//! (depois, por exemplo: ffmpeg -framerate 60 -i /tmp/osk/f%03d.png teclado.gif)
use fer_core::keymap::Key;
use fer_core::shell::Shell;
use std::path::Path;

#[test]
#[ignore]
fn dump_keyboard_animation_frames() {
    let Ok(dir) = std::env::var("FER_SNAP_DIR") else { return };
    let (w, h) = (1024usize, 768usize);
    let mut s = Shell::new(w, h);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.render();
    for c in "naveg".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.pointer_move(700.0, 300.0);
    let (kx, ky) = (1024.0 - 101.0, 34.0 + 24.0);
    let mut n = 0;
    let mut save = |s: &mut Shell| {
        let px = s.render().px.clone();
        let mut data = Vec::with_capacity(w * h * 3);
        for p in px { data.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]); }
        let f = std::fs::File::create(Path::new(&dir).join(format!("f{n:03}.png"))).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&data).unwrap();
        n += 1;
    };
    for _ in 0..10 { s.update(1.0 / 60.0); save(&mut s); }
    s.pointer_down(kx, ky); s.pointer_up(kx, ky);
    for _ in 0..50 { s.update(1.0 / 60.0); save(&mut s); }
    s.pointer_down(kx, ky); s.pointer_up(kx, ky);
    for _ in 0..45 { s.update(1.0 / 60.0); save(&mut s); }
}
