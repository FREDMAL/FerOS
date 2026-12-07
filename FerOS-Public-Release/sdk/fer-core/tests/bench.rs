//! Microbenchmarks da GUI (host, release). Rode: cargo test --release -p fer-core --test bench -- --ignored --nocapture
use fer_core::keymap::Key;
use fer_core::present::{present_ex, Fmt, Presenter};
use fer_core::shell::Shell;
use std::time::Instant;

fn time<F: FnMut()>(name: &str, n: u32, mut f: F) -> f64 {
    for _ in 0..3 { f(); }
    let t = Instant::now();
    for _ in 0..n { f(); }
    let us = t.elapsed().as_secs_f64() * 1e6 / n as f64;
    println!("{name:<44} {us:>10.1} us/quadro");
    us
}

fn home() -> Shell {
    let mut s = Shell::new(1024, 768);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.render();
    s
}

#[test]
#[ignore]
fn bench() {
    let t = Instant::now();
    let _ = Shell::new(1024, 768);
    println!("{:<44} {:>10.1} ms", "Shell::new (papel de parede, fontes)", t.elapsed().as_secs_f64() * 1e3);

    let mut l = Shell::new(1024, 768);
    l.set_unix_time(1_793_795_415);
    l.update(0.3);
    l.pointer_down(512.0, 700.0);
    let mut yy = 700.0;
    time("bloqueio arrastando (1 passo = 1 quadro)", 60, || { yy -= 3.0; l.pointer_move(512.0, yy); l.update(1.0 / 60.0); l.render(); });
    l.pointer_up(512.0, 300.0);
    for _ in 0..300 { l.update(1.0 / 60.0); }
    let mut yy = 0.0f32;
    time("home arrastando a aba (1 passo = 1 quadro)", 60, || { yy += 4.0; l.pointer_down(800.0, 400.0); l.pointer_move(800.0 - yy % 300.0, 400.0); l.update(1.0 / 60.0); l.render(); l.pointer_up(500.0, 400.0); });
    let mut s = home();
    time("home (animando: forca redesenho)", 60, || { s.update(1.0 / 60.0); s.pointer_move_rel(1.0, 0.0); s.render(); });
    let mut s = home();
    s.open_qs();
    for _ in 0..200 { s.update(1.0 / 60.0); }
    time("painel de ajustes aberto", 60, || { s.pointer_move_rel(1.0, 0.0); s.render(); });
    let mut s = home();
    for c in "relog".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    for _ in 0..4 { s.update(1.0 / 60.0); }
    time("janela abrindo (blit escalado)", 4, || { s.update(1.0 / 240.0); s.pointer_move_rel(1.0, 0.0); s.render(); });
    for _ in 0..300 { s.update(1.0 / 60.0); }
    time("janela do Relogio em tela cheia", 60, || { s.pointer_move_rel(1.0, 0.0); s.render(); });
    s.key(Key::Escape);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    for c in "config".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    time("Configuracoes", 60, || { s.pointer_move_rel(1.0, 0.0); s.render(); });
    s.key(Key::Escape);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.key(Key::Escape);
    for c in "arquiv".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    time("Arquivos", 60, || { s.pointer_move_rel(1.0, 0.0); s.render(); });

    let mut s = home();
    let cv = s.render().clone();
    let mut fb = vec![0u32; 1024 * 768];
    let nat = Fmt { red: 16, green: 8, blue: 0 };
    let bgr = Fmt { red: 0, green: 8, blue: 16 };
    time("present nativo (copia)", 200, || present_ex(&cv, &mut fb, 1024, nat, 0, 1.0));
    time("present RGB->BGR", 200, || present_ex(&cv, &mut fb, 1024, bgr, 0, 1.0));
    time("present nativo com brilho 50%", 200, || present_ex(&cv, &mut fb, 1024, nat, 0, 0.5));
    time("present rotacao 90", 100, || present_ex(&cv, &mut fb, 1024, nat, 1, 1.0));
    // incremental: mouse andando (muda ~um cursor por quadro) e quadro parado
    let mut p = Presenter::new();
    let mut cv2 = cv.clone();
    p.present(&cv2, &mut fb, 1024, nat, 0, 1.0);
    let mut k = 0usize;
    let mut written = 0usize;
    time("presenter: cursor 24x24 mexendo", 400, || {
        for y in 0..24 { for x in 0..24 { cv2.px[(100 + y) * 1024 + 100 + x + k % 500] ^= 0x00FF_FFFF; } }
        k += 7;
        written = p.present(&cv2, &mut fb, 1024, nat, 0, 1.0);
    });
    println!("   pixels escritos por quadro: {written} de {}", 1024 * 768);
    time("presenter: quadro igual ao anterior", 400, || { p.present(&cv2, &mut fb, 1024, nat, 0, 1.0); });
    let mut p = Presenter::new();
    p.present(&cv2, &mut fb, 1024, nat, 1, 1.0);
    time("presenter rot 90: cursor mexendo", 200, || {
        for y in 0..24 { for x in 0..24 { cv2.px[(100 + y) * 1024 + 100 + x + k % 500] ^= 0x00FF_FFFF; } }
        k += 7;
        p.present(&cv2, &mut fb, 1024, nat, 1, 1.0);
    });
}
