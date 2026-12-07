//! Testes de "jeito de usar": sons nos eventos certos e animações com a mesma dinâmica do Fer original.
use super::*;

fn fresh() -> Shell {
    let mut s = Shell::new(320, 480);
    s.set_unix_time(1_793_795_415);
    s
}
fn step(s: &mut Shell, secs: f32) { for _ in 0..(secs * 60.0) as usize { s.update(1.0 / 60.0); s.render(); } }
fn home() -> Shell { let mut s = fresh(); s.key(Key::Enter); step(&mut s, 2.0); let _ = s.take_sounds(); s }
/// Arrasto com tempo: `ms` é a duração do gesto (define a velocidade na soltura).
fn timed(s: &mut Shell, a: (f32, f32), b: (f32, f32), ms: f32) {
    s.pointer_down(a.0, a.1);
    let n = 8;
    for k in 1..=n {
        let t = k as f32 / n as f32;
        s.update(ms / 1000.0 / n as f32);
        s.pointer_move(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    }
    s.pointer_up(b.0, b.1);
}

// ───────────── padrão ─────────────
#[test]
fn the_default_wallpaper_is_black() {
    let s = fresh();
    assert_eq!(s.wallpaper(), wallpaper::DEFAULT);
    assert_eq!(wallpaper::name(s.wallpaper()), "Preto");
    // o canto do papel de parede é preto puro
    assert_eq!(s.wall.px[0] & 0xFFFFFF, 0);
    assert_eq!(s.wall.px[s.wall.px.len() - 1] & 0xFFFFFF, 0);
}

// ───────────── sons ─────────────
#[test]
fn unlock_lock_and_apps_play_the_same_sounds_as_the_original() {
    let mut s = fresh();
    s.key(Key::Enter);
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Unlock]);
    step(&mut s, 2.0);
    s.win_open(AppId::Clock, Rect::new(10.0, 10.0, 50.0, 50.0));
    assert_eq!(s.take_sounds(), alloc::vec![Sound::AppOpen]);
    s.win_minimize();
    assert_eq!(s.take_sounds(), alloc::vec![Sound::AppClose]);
    step(&mut s, 1.0);
    s.win_open(AppId::Clock, Rect::new(10.0, 10.0, 50.0, 50.0));
    let id = s.win.fg.unwrap();
    let _ = s.take_sounds();
    s.win_close(id);
    assert_eq!(s.take_sounds(), alloc::vec![Sound::AppClose]);
    s.lock_now();
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Lock]);
}

#[test]
fn panel_and_power_menu_whoosh_and_volume_ticks() {
    let mut s = home();
    s.open_qs();
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Whoosh]);
    step(&mut s, 1.0);
    s.close_qs();
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Whoosh]);
    step(&mut s, 1.0);
    s.close_qs(); // já fechado: nada
    assert!(s.take_sounds().is_empty());
    s.power_menu_show();
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Whoosh]);
    s.power_menu_hide();
    step(&mut s, 1.0);
    s.hw_button(1);
    assert_eq!(s.take_sounds(), alloc::vec![Sound::VolumeTick]);
}

#[test]
fn sounds_are_bounded_when_nobody_collects_them() {
    let mut s = home();
    for _ in 0..100 { s.hw_button(1); }
    assert!(s.take_sounds().len() <= 16);
}

#[test]
fn battery_sounds_only_on_real_transitions() {
    let mut s = home();
    s.set_battery(Some(BatteryInfo { pct: 15, charging: false }));
    assert!(s.take_sounds().is_empty(), "a primeira leitura não toca (a bateria baixa já estava assim na partida)");
    s.set_battery(Some(BatteryInfo { pct: 14, charging: false }));
    assert!(s.take_sounds().is_empty(), "continua baixa: sem repetir");
    s.set_battery(Some(BatteryInfo { pct: 14, charging: true }));
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Charging], "ligou o carregador");
    s.set_battery(Some(BatteryInfo { pct: 15, charging: true }));
    assert!(s.take_sounds().is_empty());
    s.set_battery(Some(BatteryInfo { pct: 15, charging: false }));
    assert_eq!(s.take_sounds(), alloc::vec![Sound::ChargerOff, Sound::BatteryLow], "tirou da tomada com a carga baixa");
    let mut u = home();
    u.set_battery(Some(BatteryInfo { pct: 80, charging: true }));
    let _ = u.take_sounds();
    u.set_battery(Some(BatteryInfo { pct: 80, charging: false }));
    assert_eq!(u.take_sounds(), alloc::vec![Sound::ChargerOff], "tirou o carregador");
    u.device_plugged(true);
    u.device_plugged(false);
    assert_eq!(u.take_sounds(), alloc::vec![Sound::DeviceOn, Sound::DeviceOff]);
    let mut t = home();
    t.set_battery(Some(BatteryInfo { pct: 60, charging: false }));
    t.set_battery(Some(BatteryInfo { pct: 25, charging: false }));
    assert_eq!(t.take_sounds(), alloc::vec![Sound::BatteryLow], "cruzou 25 %");
}

#[test]
fn system_sounds_are_the_fer_originals() {
    // todo som tem arquivo; abrir/fechar app usam desbloquear/bloquear (como no original) e "tirou o carregador" usa o de dispositivo removido
    for s in Sound::ALL { assert!(!s.file().is_empty()); }
    assert_eq!(Sound::AppOpen.file(), Sound::Unlock.file());
    assert_eq!(Sound::AppClose.file(), Sound::Lock.file());
    assert_eq!(Sound::ChargerOff.file(), "device_off");
    let mut s = home();
    s.win_open(AppId::Settings, Rect::new(10.0, 10.0, 50.0, 50.0));
    step(&mut s, 1.0);
    s.settings.page = settings::SOUND_PAGE;
    s.render();
    let _ = s.take_sounds();
    // "Testar som" toca o sinal de teste
    let body = win::body_rect(s.w as f32, s.h as f32, s.u);
    let _ = body;
    s.settings_tap_test_card();
    assert_eq!(s.take_sounds(), alloc::vec![Sound::Test]);
}

// ───────────── animações ─────────────
#[test]
fn locking_slides_the_lock_screen_down_over_the_home_instead_of_snapping() {
    let mut s = home();
    s.lock_now();
    assert_eq!(s.screen(), Screen::Lock);
    assert!(s.lock_progress() > 0.95, "começa em cima (a home ainda aparece)");
    s.update(0.02); // a curva Fluent da Start é bem rápida no começo (~58% aos 20 ms de 200)
    let mid = s.lock_progress();
    assert!(mid > 0.2 && mid < 0.8, "meio da descida: {mid}");
    // enquanto desce a home aparece por baixo (o quadro não é só o bloqueio)
    let with_home = s.render().px.iter().map(|&p| p as u64).sum::<u64>();
    step(&mut s, 1.0);
    assert!(s.lock_progress() < 0.001);
    let only_lock = s.render().px.iter().map(|&p| p as u64).sum::<u64>();
    assert_ne!(with_home, only_lock);
    // a tecla de energia bloqueia e apaga sem animar
    let mut t = home();
    t.hw_button(0);
    assert!(t.screen_off());
    assert!(t.lock_progress() < 0.001, "tela apagada: já está bloqueada");
}

#[test]
fn unlock_uses_the_fluent_curve_and_finishes_in_about_333_ms() {
    let mut s = fresh();
    s.key(Key::Enter);
    s.update(0.02);
    let early = s.lock_progress();
    assert!(early > 0.3 && early < 0.55, "Fluent (.1,.9,.2,1): ~42% aos 20 ms de 333: {early}");
    for _ in 0..19 { s.update(1.0 / 60.0); } // ~0,34 s no total
    assert!(s.lock_progress() > 0.999, "terminou em ~333 ms: {}", s.lock_progress());
    step(&mut s, 0.2);
    assert_eq!(s.screen(), Screen::Home);
}

#[test]
fn lock_release_rules_match_the_original() {
    let h = 480.0;
    // devagar e curto (20% do curso): volta
    let mut s = fresh();
    timed(&mut s, (160.0, 400.0), (160.0, 400.0 - 0.2 * 0.6 * h), 900.0);
    step(&mut s, 1.5);
    assert_eq!(s.screen(), Screen::Lock);
    assert!(s.lock_progress() < 0.01);
    // devagar passando de 30%: desbloqueia
    let mut s = fresh();
    timed(&mut s, (160.0, 400.0), (160.0, 400.0 - 0.45 * 0.6 * h), 900.0);
    step(&mut s, 1.5);
    assert_eq!(s.screen(), Screen::Home);
    // deslize curto mas rápido (> 800 u/s para cima): desbloqueia
    let mut s = fresh();
    timed(&mut s, (160.0, 400.0), (160.0, 360.0), 40.0);
    step(&mut s, 1.5);
    assert_eq!(s.screen(), Screen::Home, "um flick rápido desbloqueia");
    // um toque sem arrastar dá um empurrãozinho (a seta sugere deslizar) e volta
    let mut s = fresh();
    s.pointer_down(160.0, 300.0);
    s.update(0.02);
    s.pointer_up(160.0, 300.0);
    assert!(s.lock.v > 1.0, "toque: empurrãozinho");
    let mut peak = 0.0f32;
    for _ in 0..60 { s.update(1.0 / 60.0); peak = peak.max(s.lock_progress()); }
    assert!(peak > 0.005, "a tela sobe um pouco: {peak}");
    step(&mut s, 1.5);
    assert!(s.lock_progress() < 0.001);
    assert_eq!(s.screen(), Screen::Lock);
}

#[test]
fn grabbing_the_lock_screen_mid_animation_continues_from_there() {
    let mut s = fresh();
    s.key(Key::Enter);
    s.update(0.1);
    let before = s.lock_progress();
    assert!(before > 0.1);
    s.pointer_down(160.0, 300.0);
    s.pointer_move(160.0, 300.0);
    assert!((s.lock_progress() - before).abs() < 0.02, "não pula: {} -> {}", before, s.lock_progress());
}

#[test]
fn icons_cascade_in_while_the_lock_screen_is_still_rising() {
    let mut s = fresh();
    s.key(Key::Enter);
    for _ in 0..12 { s.update(1.0 / 60.0); }
    assert_eq!(s.screen(), Screen::Lock, "ainda subindo");
    assert!(s.enter_t > 0.0, "a cascata já começou (regra do original: > 20% de progresso)");
    // trancar de novo zera a cascata
    step(&mut s, 2.0);
    s.lock_now();
    step(&mut s, 1.0);
    assert_eq!(s.enter_t, 0.0);
}

#[test]
fn panel_follows_the_finger_and_release_uses_original_thresholds() {
    // puxar do topo: solto com 40% aberto, devagar: abre
    let mut s = home();
    let ph = s.panel_h();
    timed(&mut s, (160.0, 5.0), (160.0, 5.0 + 0.4 * ph / 1.12), 900.0);
    step(&mut s, 1.0);
    assert!(s.qs_is_open(), "passou de 30%");
    // puxar pouco (15%) e devagar: volta a fechar
    let mut s = home();
    let ph = s.panel_h();
    timed(&mut s, (160.0, 5.0), (160.0, 5.0 + 0.15 * ph / 1.12), 900.0);
    step(&mut s, 1.0);
    assert!(!s.qs_is_open());
    // puxão curto mas rápido (> 500 u/s para baixo): abre
    let mut s = home();
    timed(&mut s, (160.0, 5.0), (160.0, 45.0), 40.0);
    step(&mut s, 1.0);
    assert!(s.qs_is_open(), "flick para baixo abre");
    assert!(s.take_sounds().contains(&Sound::Whoosh));
}

#[test]
fn panel_close_after_release_takes_217ms_scaled_by_distance() {
    let mut s = home();
    s.open_qs();
    step(&mut s, 1.0);
    let pn = { s.render(); s.qs.hits.panel.unwrap() };
    let y0 = pn.y + pn.h - 6.0;
    s.pointer_down(160.0, y0);
    s.pointer_move(160.0, y0 - 250.0);
    s.pointer_up(160.0, y0 - 250.0);
    let tw = s.qs.p.tw.expect("fechando com a curva Fluent (não com mola)");
    assert!(tw.dur <= 0.2175 && tw.dur >= 0.217 * 0.45, "duração {}", tw.dur);
    assert_eq!(tw.to, 0.0);
}

#[test]
fn grid_scroll_flings_and_rubber_bands_like_the_original() {
    let mut s = home();
    // tela pequena: a grade rola
    assert!(s.max_scroll > 50.0, "a grade tem o que rolar: {}", s.max_scroll);
    // arrasto rápido para cima e soltar em movimento: continua andando sozinho (arremesso) e para
    timed(&mut s, (160.0, 400.0), (160.0, 300.0), 60.0);
    let at_release = s.scroll.x;
    s.update(0.2);
    assert!(s.scroll.x > at_release + 1.0, "continua rolando depois de soltar: {} -> {}", at_release, s.scroll.x);
    step(&mut s, 8.0);
    assert!(s.scroll_v == 0.0 && s.scroll.x <= s.max_scroll + 0.01 && s.scroll.x >= 0.0);
    // dedo parado antes de soltar: sem arremesso
    let mut s = home();
    s.pointer_down(160.0, 400.0);
    s.update(0.02); s.pointer_move(160.0, 360.0);
    s.update(0.02); s.pointer_move(160.0, 320.0);
    s.update(0.3);
    let held = s.scroll.x;
    s.pointer_up(160.0, 320.0);
    s.update(0.1);
    assert!((s.scroll.x - held).abs() < 1.0, "parou antes de soltar: sem tranco");
    // elástico: puxar para baixo no topo passa de 0 (resistindo) e volta
    let mut s = home();
    s.pointer_down(160.0, 200.0);
    s.update(0.02);
    s.pointer_move(160.0, 420.0);
    assert!(s.scroll.x < -10.0, "passou da borda: {}", s.scroll.x);
    assert!(s.scroll.x > -(s.h as f32) * 0.35, "mas com resistência (limite {})", s.h as f32 * 0.35);
    s.update(0.3);
    s.pointer_up(160.0, 420.0);
    step(&mut s, 3.0);
    assert!(s.scroll.x.abs() < 0.5, "voltou ao topo: {}", s.scroll.x);
}

#[test]
fn keyboard_scroll_nudges_with_inertia_and_stays_in_bounds() {
    let mut s = home();
    s.key(Key::Down);
    step(&mut s, 3.0);
    assert!(s.scroll.x > 60.0 * s.u && s.scroll.x < 130.0 * s.u, "~90 u: {}", s.scroll.x);
    for _ in 0..40 { s.key(Key::Down); step(&mut s, 0.2); }
    step(&mut s, 3.0);
    assert!(s.scroll.x <= s.max_scroll + 0.5);
    for _ in 0..40 { s.key(Key::Up); step(&mut s, 0.2); }
    step(&mut s, 3.0);
    assert!(s.scroll.x >= -0.5);
}

#[test]
fn pane_swipe_release_uses_original_rules_and_inherits_velocity() {
    let mut s = home();
    let w = s.w as f32;
    // curto e devagar: não troca
    timed(&mut s, (w * 0.5, 240.0), (w * 0.5 - w * 0.08, 240.0), 900.0);
    step(&mut s, 1.0);
    assert_eq!(s.pane(), 1);
    // passou de ~12%: troca
    timed(&mut s, (w * 0.5, 240.0), (w * 0.5 - w * 0.2, 240.0), 900.0);
    assert_eq!(s.pane(), 2);
    assert!(s.win.pane.v.abs() <= 8.0);
    assert!(s.win.pane.tw.is_none(), "a troca de aba é mola (230/26), como no original");
    step(&mut s, 1.5);
    assert!((s.win.pane.x - 2.0).abs() < 0.01);
}

#[test]
fn springs_have_the_original_constants() {
    let s = fresh();
    assert_eq!((s.lock.k, s.lock.d), (150.0, 22.0));
    assert_eq!((s.win.pane.k, s.win.pane.d), (230.0, 26.0));
    assert_eq!((s.qs.p.k, s.qs.p.d), (260.0, 27.0));
    assert_eq!((s.qs.power_p.k, s.qs.power_p.d), (230.0, 24.0));
    assert_eq!((s.vol_hud.k, s.vol_hud.d), (230.0, 24.0));
}

#[test]
fn app_edge_swipe_minimizes_below_80_percent_or_on_a_fast_flick() {
    let mut s = home();
    s.win_open(AppId::Clock, Rect::new(10.0, 10.0, 50.0, 50.0));
    step(&mut s, 1.0);
    let (w, h) = (s.w as f32, s.h as f32);
    // deslize curto e lento da borda de baixo: a janela volta
    timed(&mut s, (w * 0.5, h - 10.0), (w * 0.5, h - 10.0 - 0.1 * 0.6 * h), 900.0);
    step(&mut s, 1.0);
    assert_eq!(s.foreground(), Some(AppId::Clock), "10% do curso: volta");
    // passou de 20%: minimiza
    timed(&mut s, (w * 0.5, h - 10.0), (w * 0.5, h - 10.0 - 0.3 * h), 900.0);
    step(&mut s, 1.0);
    assert_eq!(s.foreground(), None);
}

