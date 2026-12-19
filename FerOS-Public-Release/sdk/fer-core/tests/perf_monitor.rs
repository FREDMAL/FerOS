//! C22.9: o caso das fotos do Surface Go (Monitor aberto, carregando). Mede no host, em release, quantos quadros a
//! interface redesenha por segundo parada e quanto custa cada um.
//!   cargo test --release -p fer-core --test perf_monitor -- --ignored --nocapture
use fer_core::icons::AppId;
use fer_core::keymap::Key;
use fer_core::shell::{BatteryInfo, PerfData, Shell};
use std::time::Instant;

const W: usize = 1800;
const H: usize = 1200;

fn shell_with_monitor() -> Shell {
    let mut s = Shell::new(W, H);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.render();
    s.open_app(AppId::Tasks);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    assert_eq!(s.foreground(), Some(AppId::Tasks));
    s
}

fn perf(t: f32) -> PerfData {
    PerfData { loops_per_s: 30.0, fps: 20.0, cycle_ms: 33.0, cycle_max_ms: 45.0, render_ms: 20.0, present_ms: 1.5, update_ms: 20.0, sleep_ms: 5.0,
        heap_limit_kib: 32768, heap_kib: 2000, heap_peak_kib: 2500, uptime_s: t as u32, hist: (0..120).map(|i| 10.0 + (i % 7) as f32 * 5.0).collect(), ..Default::default() }
}

/// 3 s de interface parada a ~60 voltas/s: quantos quadros e quanto tempo de desenho.
fn run(s: &mut Shell, label: &str) -> (u32, f64) {
    let (mut frames, mut ms) = (0u32, 0.0f64);
    let mut next_perf = 0.0f32;
    for i in 0..180 {
        let t = i as f32 / 60.0;
        s.update(1.0 / 60.0);
        if t >= next_perf { s.set_perf(perf(t)); next_perf += 0.5; }
        if s.needs_redraw() {
            let t0 = Instant::now();
            s.render();
            ms += t0.elapsed().as_secs_f64() * 1e3;
            frames += 1;
        }
    }
    println!("{label:<52} {:>4} quadros em 3 s ({:>5.1}/s), {:>6.2} ms por quadro", frames, frames as f32 / 3.0, ms / frames.max(1) as f64);
    (frames, ms / frames.max(1) as f64)
}

#[test]
#[ignore]
fn monitor_parado() {
    let mut s = shell_with_monitor();
    run(&mut s, "Monitor aberto, sem bateria");
    s.set_battery(Some(BatteryInfo { pct: 61, charging: true }));
    run(&mut s, "Monitor aberto, carregando");
    s.set_battery(Some(BatteryInfo { pct: 61, charging: false }));
    run(&mut s, "Monitor aberto, na bateria");
    s.key(Key::Escape);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.set_battery(Some(BatteryInfo { pct: 61, charging: true }));
    run(&mut s, "inicio, carregando");
    // custo de um quadro inteiro
    let mut s = shell_with_monitor();
    let t0 = Instant::now();
    for _ in 0..20 { s.request_redraw(); s.render(); }
    println!("{:<52} {:>6.2} ms", "quadro inteiro com o Monitor", t0.elapsed().as_secs_f64() * 1e3 / 20.0);
    let mut s = Shell::new(W, H);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    let t0 = Instant::now();
    for _ in 0..20 { s.request_redraw(); s.render(); }
    println!("{:<52} {:>6.2} ms", "quadro inteiro do inicio", t0.elapsed().as_secs_f64() * 1e3 / 20.0);
}

/// Para o callgrind: só quadros inteiros do Monitor.
#[test]
#[ignore]
fn monitor_quadros_inteiros() {
    let mut s = shell_with_monitor();
    s.set_perf(perf(10.0));
    for _ in 0..30 { s.request_redraw(); s.render(); }
}

/// Para o callgrind: só quadros inteiros da tela inicial.
#[test]
#[ignore]
fn inicio_quadros_inteiros() {
    let mut s = Shell::new(W, H);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    for _ in 0..30 { s.request_redraw(); s.render(); }
}

/// C22.10: o canto da bateria em cima e uma faixa embaixo no mesmo quadro: um retângulo só (C22.9, a altura da tela
/// inteira) contra as duas passadas planejadas pelo custo.
#[test]
#[ignore]
fn c2210_dano_em_duas_passadas() {
    use fer_core::gfx::Rect;
    let mut s = shell_with_monitor();
    s.set_perf(perf(1.0));
    s.render();
    let (bat, barra) = (Rect::new(W as f32 * 0.5, 0.0, W as f32 * 0.5, 32.0), Rect::new(0.0, H as f32 - 60.0, W as f32, 40.0));
    let uniao = Rect::new(0.0, 0.0, W as f32, H as f32 - 20.0);
    let medir = |s: &mut Shell, rs: &[Rect]| -> f64 {
        let mut best = f64::MAX;
        for _ in 0..30 {
            for r in rs { s.request_redraw_rect(*r); }
            let t0 = Instant::now();
            s.render();
            best = best.min(t0.elapsed().as_secs_f64() * 1e3);
        }
        best
    };
    let a = medir(&mut s, &[uniao]);
    let b = medir(&mut s, &[bat, barra]);
    let passadas = s.last_damage_rects().len();
    let c = { s.request_redraw(); let t0 = Instant::now(); s.render(); t0.elapsed().as_secs_f64() * 1e3 };
    println!("1800x1200, Monitor aberto: quadro inteiro {c:.2} ms · um retângulo (C22.9) {a:.2} ms · {passadas} passadas (C22.10) {b:.2} ms");
}
