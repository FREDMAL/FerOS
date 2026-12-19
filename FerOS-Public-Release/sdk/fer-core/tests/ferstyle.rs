//! C32: o estilo FerStyle (escolhido em Configurações → Estilo) muda o sistema todo: paleta, fonte, cantos, ícones,
//! chaves, botões da janela. Quadros em 1024x768 (`FER_SNAP_DIR` grava os PNGs) e as garantias:
//! * escolher o estilo pelo toque na prévia troca o estilo, e o quadro fica diferente do Fer;
//! * voltar ao Fer devolve exatamente o mesmo quadro de antes (o padrão não muda);
//! * a escolha vai para as preferências (`estilo=ferstyle`).
//! (Arquivo de teste próprio: o estilo é um valor do processo, e os outros testes rodam no Fer.)
use fer_core::keymap::Key;
use fer_core::shell::{Screen, Shell};
use std::{fs, path::Path};

const NOW: u64 = 1_793_795_415;

fn save_png(dir: &Path, name: &str, px: &[u32], w: usize, h: usize) {
    fs::create_dir_all(dir).unwrap();
    let mut rgb = Vec::with_capacity(w * h * 3);
    for p in px { rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
    let f = fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
}
fn settle(s: &mut Shell) { for _ in 0..300 { s.update(1.0 / 60.0); } }
fn unlock(s: &mut Shell) {
    s.pointer_down(512.0, 700.0);
    s.pointer_move(512.0, 500.0);
    s.pointer_up(512.0, 300.0);
    settle(s);
}
/// Sai das Configurações para a tela inicial (passando pela tela de bloqueio, que também é do estilo).
fn grab_lock_and_home(s: &mut Shell, frames: &mut Vec<(String, Vec<u32>)>) {
    s.key(Key::Escape);
    s.key(Key::Escape);
    settle(s);
    s.hw_button(0);
    for _ in 0..120 { s.update(1.0 / 60.0); }
    s.hw_button(0);
    settle(s);
    frames.push(("03b_bloqueio".into(), s.render().px.clone()));
    unlock(s);
    assert_eq!(s.screen(), Screen::Home);
}
fn open_app(s: &mut Shell, q: &str) {
    if s.foreground().is_some() { s.key(Key::Escape); s.key(Key::Escape); settle(s); }
    for c in q.chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    settle(s);
}

#[test]
fn c32_ferstyle_troca_tudo() {
    let (w, h) = (1024, 768);
    let mut s = Shell::new(w, h);
    s.set_wallpaper(0);
    s.set_unix_time(NOW);
    let mut frames: Vec<(String, Vec<u32>)> = vec![];
    s.update(0.3);
    s.pointer_down(512.0, 700.0);
    s.pointer_move(512.0, 500.0);
    s.pointer_up(512.0, 300.0);
    settle(&mut s);
    assert_eq!(s.screen(), Screen::Home);
    let home_fer = s.render().px.clone();

    // Configurações → Estilo (página 4) e toque na prévia do FerStyle
    open_app(&mut s, "config");
    assert_eq!(s.foreground(), Some(fer_core::icons::AppId::Settings));
    for _ in 0..4 { s.key(Key::Down); }
    settle(&mut s);
    assert_eq!(s.settings_page(), 4);
    let fer_estilo = s.render().px.clone();
    frames.push(("00_estilo_fer".into(), fer_estilo.clone()));
    assert_eq!(s.style(), fer_core::theme::FER);
    let (x, y) = s.style_tile_center(1).expect("prévia do FerStyle");
    s.pointer_down(x, y);
    s.pointer_up(x, y);
    settle(&mut s);
    assert_eq!(s.style(), fer_core::theme::FERSTYLE, "o toque na prévia escolhe o FerStyle");
    assert_eq!(s.take_style_change(), Some(fer_core::theme::FERSTYLE), "o laço principal fica sabendo (avisa os apps)");
    assert!(fer_core::prefs::Prefs::da(&s).to_text().contains("estilo=ferstyle"), "vai para as preferências");
    let fs_estilo = s.render().px.clone();
    assert_ne!(fs_estilo, fer_estilo);
    frames.push(("01_estilo_ferstyle".into(), fs_estilo));
    let mut grab = |name: &str, s: &mut Shell| { let px = s.render().px.clone(); frames.push((name.into(), px)); };
    s.key(Key::Up);
    s.key(Key::Up);
    s.key(Key::Up);
    settle(&mut s);
    grab("02_settings_bateria", &mut s);
    for _ in 0..5 { s.key(Key::Down); }
    settle(&mut s);
    grab("03_settings_privacidade", &mut s);
    grab_lock_and_home(&mut s, &mut frames);
    let mut grab = |name: &str, s: &mut Shell| { let px = s.render().px.clone(); frames.push((name.into(), px)); };
    grab("04_home", &mut s);
    for c in "cal".chars() { s.key(Key::Char(c)); }
    s.update(0.5);
    grab("05_busca", &mut s);
    s.key(Key::Escape);
    s.key(Key::Escape);
    settle(&mut s);
    s.open_qs();
    settle(&mut s);
    grab("06_ajustes_rapidos", &mut s);
    s.power_menu_show();
    settle(&mut s);
    grab("07_menu_energia", &mut s);
    s.power_menu_hide();
    s.close_qs();
    settle(&mut s);
    open_app(&mut s, "relog");
    grab("08_relogio", &mut s);
    open_app(&mut s, "calcul");
    grab("09_calculadora", &mut s);
    open_app(&mut s, "monit");
    grab("10_monitor", &mut s);
    open_app(&mut s, "música");
    grab("11_musica", &mut s);
    s.key(Key::Escape);
    s.key(Key::Escape);
    settle(&mut s);
    let pd = |s: &mut Shell, a: f32, b: f32| {
        s.pointer_down(a, 400.0);
        for k in 1..=8 { s.pointer_move(a + (b - a) * k as f32 / 8.0, 400.0); s.update(0.016); }
        s.pointer_up(b, 400.0);
        settle(s);
    };
    pd(&mut s, 800.0, 200.0);
    grab("12_apps_abertos", &mut s);
    pd(&mut s, 200.0, 800.0);
    pd(&mut s, 200.0, 800.0);
    grab("13_hoje", &mut s);

    // de volta ao Fer: o mesmo quadro sai exatamente igual ao do Fer (nada do FerStyle fica para trás)
    s.set_style(fer_core::theme::FER);
    let fer_a = s.render().px.clone();
    s.set_style(fer_core::theme::FERSTYLE);
    let fs_b = s.render().px.clone();
    s.set_style(fer_core::theme::FER);
    let fer_c = s.render().px.clone();
    assert_ne!(fer_a, fs_b);
    assert_eq!(fer_a, fer_c, "voltar ao Fer devolve o quadro do Fer");
    let back = fer_c;
    if let Ok(d) = std::env::var("FER_SNAP_DIR") {
        for (n, px) in &frames { save_png(Path::new(&d), &format!("fs_{n}"), px, w, h); }
        save_png(Path::new(&d), "fs_99_volta_fer", &back, w, h);
        save_png(Path::new(&d), "fs_98_home_fer", &home_fer, w, h);
    }
    for (n, px) in &frames { assert!(px.iter().all(|p| p >> 24 == 0xff), "{n}: pixel não opaco"); }
}
