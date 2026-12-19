//! C27.6: quanto custa cada quadro do que se faz com o dedo, no tamanho da tela do Surface Go (1800x1200).
//!   cargo test --release -p fer-core --test fluidez -- --ignored --nocapture
use fer_core::icons::AppId;
use fer_core::keymap::Key;
use fer_core::shell::Shell;
use std::time::Instant;

const W: usize = 1800;
const H: usize = 1200;

fn home() -> Shell {
    let mut s = Shell::new(W, H);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.render();
    s
}

/// `n` quadros de 1/60 s: média, pior quadro e área redesenhada (% da tela).
fn medir(nome: &str, s: &mut Shell, n: u32, mut passo: impl FnMut(&mut Shell, u32)) -> f64 {
    let (mut tot, mut pior, mut feitos, mut area) = (0.0f64, 0.0f64, 0u32, 0.0f64);
    for i in 0..n {
        passo(s, i);
        s.update(1.0 / 60.0);
        if !s.needs_redraw() { continue; }
        let t = Instant::now();
        s.render();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        tot += ms; pior = pior.max(ms); feitos += 1;
        let r = s.last_damage_rects();
        area += if r.is_empty() { 1.0 } else { r.iter().map(|r| ((r.2 - r.0) * (r.3 - r.1)) as f64).sum::<f64>() / (W * H) as f64 };
    }
    let k = feitos.max(1) as f64;
    println!("{nome:<44} {feitos:>3}/{n} quadros  {:>6.2} ms  pior {pior:>6.2}  area {:>4.0}%", tot / k, area / k * 100.0);
    tot / k
}

#[test]
#[ignore]
fn fluidez() {
    let mut s = home();
    s.pointer_down(1200.0, 600.0);
    medir("inicio: arrastar a pagina", &mut s, 60, |s, i| s.pointer_move(1200.0 - i as f32 * 8.0, 600.0));
    s.pointer_up(720.0, 600.0);
    medir("inicio: soltar (mola)", &mut s, 60, |_, _| {});
    s.open_app(AppId::Settings);
    medir("abrir Configuracoes (animacao)", &mut s, 40, |_, _| {});
    for _ in 0..120 { s.update(1.0 / 60.0); s.render(); }
    s.pointer_down(1200.0, 900.0);
    medir("Configuracoes: rolar", &mut s, 60, |s, i| s.pointer_move(1200.0, 900.0 - i as f32 * 6.0));
    s.pointer_up(1200.0, 540.0);
    for _ in 0..120 { s.update(1.0 / 60.0); s.render(); }
    s.key(Key::Escape);
    medir("fechar o app (animacao)", &mut s, 40, |_, _| {});
    for a in [(AppId::Tasks, "Monitor: rolar"), (AppId::Files, "Arquivos: rolar"), (AppId::Music, "Musica: rolar"), (AppId::Gallery, "Imagens: rolar"), (AppId::Videos, "Videos: rolar")] {
        let mut s = home();
        s.open_app(a.0);
        for _ in 0..240 { s.update(1.0 / 60.0); s.render(); }
        s.pointer_down(1200.0, 900.0);
        medir(a.1, &mut s, 60, |s, i| s.pointer_move(1200.0, 900.0 - i as f32 * 6.0));
    }
    let mut s = home();
    s.pointer_down(1700.0, 2.0);
    medir("puxar o painel de ajustes", &mut s, 60, |s, i| s.pointer_move(1700.0, 2.0 + i as f32 * 12.0));
    s.pointer_up(1700.0, 710.0);
    medir("painel abrindo (mola)", &mut s, 60, |_, _| {});
}

/// Para o callgrind: só o painel de ajustes abrindo.
#[test]
#[ignore]
fn painel_abrindo() {
    let mut s = home();
    for _ in 0..4 {
        s.pointer_down(1700.0, 2.0);
        medir("painel", &mut s, 30, |s, i| s.pointer_move(1700.0, 2.0 + i as f32 * 24.0));
        s.pointer_up(1700.0, 710.0);
        medir("painel (mola)", &mut s, 60, |_, _| {});
        s.key(Key::Escape);
        medir("painel fechando", &mut s, 60, |_, _| {});
    }
}

/// Para o callgrind: só a animação de abrir e fechar um app.
#[test]
#[ignore]
fn app_abrindo() {
    let mut s = home();
    for _ in 0..4 {
        s.open_app(AppId::Settings);
        medir("abrir", &mut s, 40, |_, _| {});
        s.key(Key::Escape);
        medir("fechar", &mut s, 40, |_, _| {});
    }
}
