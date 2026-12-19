//! C22.9: o redesenho parcial (só o canto da bateria carregando) tem que dar exatamente os mesmos pixels que o quadro
//! inteiro, em todas as telas onde ele acontece; e o app em tela cheia não desenha mais a home por baixo.
use fer_core::icons::AppId;
use fer_core::keymap::Key;
use fer_core::shell::{BatteryInfo, Shell};

fn home(w: usize, h: usize) -> Shell {
    let mut s = Shell::new(w, h);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.render();
    s
}

/// Anda até o próximo passo da animação de carga, desenha (deve ser parcial) e compara com o quadro inteiro.
fn check(s: &mut Shell, what: &str) {
    s.set_battery(Some(BatteryInfo { pct: 61, charging: true }));
    for _ in 0..30 { s.update(1.0 / 60.0); if s.needs_redraw() { s.render(); } }
    let mut partial = 0;
    for step in 0..12 {
        let before = s.frames_partial;
        s.update(0.1);
        assert!(s.needs_redraw(), "{what}: a animação de carga pediu quadro");
        let a = s.render().px.clone();
        if s.frames_partial > before {
            partial += 1;
            let (x0, y0, x1, y1) = s.last_damage().expect("parcial tem área");
            assert!(y1 - y0 < s.canvas().h as i32 / 10 && x1 > x0, "{what}: área pequena ({x0},{y0})-({x1},{y1})");
        }
        s.request_redraw();
        let b = s.render().px.clone();
        let diff = a.iter().zip(&b).filter(|(p, q)| p != q).count();
        assert_eq!(diff, 0, "{what}, passo {step}: o quadro parcial difere do inteiro em {diff} pixels");
    }
    assert!(partial >= 8, "{what}: só {partial} de 12 quadros foram parciais");
}

#[test]
fn bateria_carregando_redesenha_so_o_canto_e_igual_ao_quadro_inteiro() {
    let mut s = home(1024, 768);
    check(&mut s, "inicio");
    s.open_app(AppId::Tasks);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    check(&mut s, "Monitor");
    s.key(Key::Escape);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.open_app(AppId::Settings);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    check(&mut s, "Configuracoes");
    s.key(Key::Escape);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.open_qs();
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    check(&mut s, "painel de ajustes");
    let mut s = home(1800, 1200);
    s.open_app(AppId::Clock);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    check(&mut s, "Relogio 1800x1200");
}

#[test]
fn app_em_tela_cheia_nao_desenha_a_home_por_baixo_e_o_quadro_fica_igual() {
    // o quadro do app aberto com a otimizacao tem que ser identico ao de antes (app pinta a tela toda)
    let mut s = home(1024, 768);
    s.open_app(AppId::Tasks);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.request_redraw();
    let a = s.render().px.clone();
    // abrir/fechar animando (a home aparece) continua desenhando a home
    s.key(Key::Escape);
    s.update(1.0 / 60.0);
    s.render();
    s.open_app(AppId::Tasks);
    for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
    s.request_redraw();
    let b = s.render().px.clone();
    assert_eq!(a, b);
}

/// C22.10: dois pedidos longe um do outro (o canto da bateria em cima e uma faixa embaixo) viram duas passadas pequenas,
/// e o quadro continua pixel a pixel igual ao inteiro. Antes viravam um retângulo só, da altura da tela.
#[test]
fn c2210_duas_areas_longe_viram_duas_passadas_e_o_quadro_fica_igual() {
    use fer_core::gfx::Rect;
    for (w, h) in [(1024usize, 768usize), (1800, 1200)] {
        let mut s = home(w, h);
        s.set_battery(Some(BatteryInfo { pct: 61, charging: true }));
        for _ in 0..30 { s.update(1.0 / 60.0); if s.needs_redraw() { s.render(); } }
        let mut duas = 0;
        for step in 0..10 {
            s.update(0.1); // o passo da carga pede o canto da bateria
            s.request_redraw_rect(Rect::new(0.0, h as f32 - 60.0, w as f32, 40.0));
            let (mpx, passes) = s.pending_work();
            let a = s.render().px.clone();
            let rects = s.last_damage_rects().to_vec();
            if rects.len() == 2 {
                duas += 1;
                assert_eq!(passes, 2);
                let soma: i32 = rects.iter().map(|r| (r.2 - r.0) * (r.3 - r.1)).sum();
                assert!(((soma as f32 / 1e6) - mpx).abs() < 1e-3, "a previsão do trabalho bate com as passadas");
                assert!(soma < (w * h / 8) as i32, "{w}x{h}: as passadas cobrem só {soma} px");
            }
            s.request_redraw();
            let b = s.render().px.clone();
            let diff = a.iter().zip(&b).filter(|(p, q)| p != q).count();
            assert_eq!(diff, 0, "{w}x{h} passo {step}: {diff} pixels diferentes");
        }
        assert!(duas >= 8, "{w}x{h}: só {duas} de 10 quadros em duas passadas");
    }
}
