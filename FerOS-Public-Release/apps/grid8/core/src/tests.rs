use crate::app::{App, Mode, SceneId};
use crate::game::St;
use crate::math::*;
use crate::physics::{self, Ball, Ev};
use crate::settings::Settings;
use crate::sound;
use std::vec::Vec;
use std::vec;
use std::format;

fn app(w: usize, h: usize) -> App { App::new(Settings::default(), w, h, 7) }

fn run(a: &mut App, secs: f32) { let n = (secs * 60.0) as usize; for _ in 0..n { a.update(1.0 / 60.0); } }

fn goto(a: &mut App, id: SceneId) { a.ctx.goto(id); run(a, 0.6); assert_eq!(a.scene(), id); }

#[test]
fn bola_para_com_atrito_e_bate_na_tabela() {
    let mut balls = vec![Ball::new(0, v2(100.0, 150.0))];
    balls[0].vel = v2(900.0, 0.0);
    let mut ev = Vec::new();
    let mut rails = 0;
    for _ in 0..60 * 20 { for _ in 0..8 { ev.clear(); physics::step(&mut balls, 1.0 / 480.0, &mut ev); rails += ev.iter().filter(|e| matches!(e, Ev::Rail { .. })).count(); } }
    assert!(!balls[0].moving(), "parou");
    assert!(rails >= 1, "bateu na tabela da direita");
    assert!(balls[0].on_table);
}

#[test]
fn colisao_transfere_velocidade_e_bola_cai_na_cacapa() {
    let mut balls = vec![Ball::new(0, v2(500.0, 30.0)), Ball::new(1, v2(560.0, 30.0))];
    balls[0].vel = v2(600.0, 0.0);
    let mut ev = Vec::new();
    let mut hit = false;
    for _ in 0..60 * 5 { for _ in 0..8 { ev.clear(); physics::step(&mut balls, 1.0 / 480.0, &mut ev); if ev.iter().any(|e| matches!(e, Ev::Ball { .. })) { hit = true; } } }
    assert!(hit);
    // bola mirada na caçapa do canto: cai
    let mut b = vec![Ball::new(3, v2(560.0, 260.0))];
    b[0].vel = v2(300.0, 300.0);
    let mut potted = false;
    for _ in 0..60 * 3 { for _ in 0..8 { ev.clear(); physics::step(&mut b, 1.0 / 480.0, &mut ev); if ev.iter().any(|e| matches!(e, Ev::Pocket { a: 3 })) { potted = true; } } }
    assert!(potted && !b[0].on_table);
}

#[test]
fn configuracao_ida_e_volta() {
    let mut s = Settings::default();
    s.table_skin = 3; s.cue_skin = 6; s.ball_skin = 7; s.sfx_volume = 0.3; s.music_on = false; s.guide_mode = 2; s.crt = true; s.fullscreen = false; s.wins = [4, 2, 9]; s.difficulty = 2;
    assert_eq!(Settings::from_text(&s.to_text()), s);
    assert_eq!(Settings::from_text("lixo\nmesa=99\nefeitos=nan"), Settings { table_skin: 7, ..Settings::default() });
}

#[test]
fn banco_de_sons_tem_os_16_wavs() {
    let b = sound::bank();
    let w = sound::parse_bank(&b).unwrap();
    assert_eq!(w.len(), sound::COUNT);
    for x in &w { assert_eq!(&x[..4], b"RIFF"); assert_eq!(&x[8..12], b"WAVE"); assert!(x.len() > 44); }
    // a música tem 19,2 s a 16 kHz
    let m = w[sound::Sfx::Music as usize];
    assert_eq!((m.len() - 44) / 2, (19.2 * 16000.0) as usize);
    assert!(b.len() < 1_200_000, "banco com {} bytes", b.len());
}

#[test]
fn ia_contra_ia_termina_a_partida() {
    // a mesma IA joga pelos dois lados (o jogador 0 também é a IA aqui): a partida chega ao fim sem travar
    let mut a = app(960, 540);
    goto(&mut a, SceneId::Play(Mode::Ai));
    let mut over = false;
    let mut shots = 0;
    for _ in 0..60 * 60 * 6 {
        a.update(1.0 / 60.0);
        let (g, ctx) = a.game_mut().unwrap();
        if g.state == St::Over { over = true; break; }
        if g.current == 0 && (g.state == St::Aim || g.state == St::Hand) {
            if g.state == St::Hand { let p = crate::ai::best_placement(&g.balls, &crate::ai::targets(&g.balls, g.groups[0], false), g.is_break, &mut ctx.rng); g.hand_pos = p; let _ = g.on_key(ctx, crate::app::Key::Enter, true); }
            if g.state == St::Aim {
                let cue = g.ball(0).pos;
                let plan = crate::ai::plan(&g.balls, cue, g.groups[0], false, 2, g.is_break, false, &mut ctx.rng);
                g.aim_dir = plan.dir;
                g.shoot(ctx, plan.dir, plan.power);
                shots += 1;
            }
        }
    }
    std::println!("partida IA x IA: {} tacadas do jogador 0, motivo: {}", shots, a.game().map(|g| g.over_reason.clone()).unwrap_or_default());
    assert!(over, "a partida terminou ({} tacadas)", shots);
    assert!(shots >= 2, "jogou de verdade");
    let g = a.game().unwrap();
    assert!(g.winner == 0 || g.winner == 1);
    assert!(!g.over_reason.is_empty());
}

#[test]
fn tacada_pelo_arrasto_e_pela_alavanca() {
    let mut a = app(1280, 800);
    goto(&mut a, SceneId::Play(Mode::Practice));
    let lay = a.ctx.lay;
    let phys = |p: V2| v2(lay.ox + p.x * lay.s, lay.oy + p.y * lay.s);
    // bola na mão: toca na cozinha para posicionar
    let hp = phys(crate::game::F + v2(100.0, 150.0));
    a.pointer(hp.x, hp.y, true); a.pointer(hp.x, hp.y, false);
    assert_eq!(a.game().unwrap().state, St::Aim);
    // arrasta para trás e solta: tacada
    let cue = crate::game::F + a.game().unwrap().ball(0).pos;
    let s = phys(cue + v2(60.0, 0.0));
    a.pointer(s.x, s.y, false);
    a.pointer(s.x, s.y, true);
    let e = phys(cue + v2(60.0 - 120.0, 0.0));
    a.pointer(e.x, e.y, true);
    assert!(a.game().unwrap().power > 0.5);
    a.pointer(e.x, e.y, false);
    assert_eq!(a.game().unwrap().state, St::Moving);
    let snd = a.take_sounds();
    assert!(snd.iter().any(|c| matches!(c, crate::SoundCmd::Play(crate::Sfx::Cue, _))));
    run(&mut a, 12.0);
    assert_eq!(a.game().unwrap().state, St::Aim, "as bolas pararam e é a vez de novo (treino)");
    // alavanca de FORÇA: puxa para baixo e solta
    let top = phys(v2(104.0, 170.0));
    let bot = phys(v2(104.0, 400.0));
    a.pointer(top.x, top.y, false); a.pointer(top.x, top.y, true); a.pointer(bot.x, bot.y, true);
    assert!(a.game().unwrap().power > 0.6);
    a.pointer(bot.x, bot.y, false);
    assert_eq!(a.game().unwrap().state, St::Moving);
}

#[test]
fn roda_girar_e_desfazer() {
    let mut a = app(960, 540);
    goto(&mut a, SceneId::Play(Mode::Pvp));
    a.key(0x1C, true); a.key(0x1C, false); // Enter: posiciona a branca
    let g = a.game().unwrap();
    assert_eq!(g.state, St::Aim);
    let before = g.aim_dir;
    let p = v2(858.0, 300.0);
    a.pointer(p.x, p.y, false); a.pointer(p.x, p.y, true);
    for i in 1..20 { a.pointer(p.x, p.y + i as f32 * 2.0, true); }
    a.pointer(p.x, p.y + 40.0, false);
    let ang = (a.game().unwrap().aim_dir.angle() - before.angle()).abs();
    assert!(ang > 0.005 && ang < 0.2, "giro fino de {} rad", ang);
    // espaço: carrega e solta
    a.key(0x39, true); run(&mut a, 0.5); a.key(0x39, false);
    assert_eq!(a.game().unwrap().state, St::Moving);
    run(&mut a, 15.0);
    a.key(0x16, true); a.key(0x16, false); // U
    let g = a.game().unwrap();
    assert!(g.msg.contains("DESFEITA"), "{}", g.msg);
    assert!(g.balls.iter().all(|b| b.num == 0 || b.on_table), "a mesa voltou");
}

#[test]
fn menus_e_skins_salvam() {
    let mut a = app(1800, 1200);
    run(&mut a, 0.2);
    a.key(0x39, true); a.key(0x39, false); // pula a abertura
    a.key(0x39, true); a.key(0x39, false); // vai ao menu
    run(&mut a, 0.6);
    assert_eq!(a.scene(), SceneId::Menu);
    for _ in 0..4 { a.key(0x150, true); a.key(0x150, false); }
    a.key(0x1C, true); run(&mut a, 0.6);
    assert_eq!(a.scene(), SceneId::Skins);
    a.key(0x150, true); a.key(0x150, false);
    assert_eq!(a.settings().table_skin, 1);
    let reqs = a.take_requests();
    assert!(reqs.contains(&crate::Request::Save));
    a.key(0x01, true); run(&mut a, 0.6);
    assert_eq!(a.scene(), SceneId::Menu);
    // SAIR
    a.key(0x148, true); // de JOGAR VS IA para SAIR (o menu novo começa no primeiro item)
    a.key(0x1C, true);
    assert!(a.take_requests().contains(&crate::Request::Quit));
}

// ───────────── quadros para olhar (PPM em /tmp/grid8_*.ppm) ─────────────
fn save_ppm(name: &str, px: &[u32], w: usize, h: usize) {
    let mut out = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for p in &px[..w * h] { out.push((p >> 16) as u8); out.push((p >> 8) as u8); out.push(*p as u8); }
    std::fs::write(format!("/tmp/grid8_{}.ppm", name), out).unwrap();
}

#[test]
#[ignore]
fn quadros() {
    let (w, h) = (1800, 1200);
    let mut px = vec![0u32; w * h];
    let mut a = app(w, h);
    run(&mut a, 0.9); a.render(&mut px); save_ppm("intro_rola", &px, w, h);
    run(&mut a, 1.0); a.render(&mut px); save_ppm("intro_blocos", &px, w, h);
    run(&mut a, 2.2); a.render(&mut px); save_ppm("intro_logo", &px, w, h);
    goto(&mut a, SceneId::Menu); run(&mut a, 1.0); a.render(&mut px); save_ppm("menu", &px, w, h);
    goto(&mut a, SceneId::Skins); run(&mut a, 0.5); a.render(&mut px); save_ppm("skins_mesa", &px, w, h);
    a.key(0x12, true); run(&mut a, 0.5); a.render(&mut px); save_ppm("skins_taco", &px, w, h);
    a.key(0x12, true); run(&mut a, 0.5); a.render(&mut px); save_ppm("skins_bolas", &px, w, h);
    goto(&mut a, SceneId::Options); a.render(&mut px); save_ppm("opcoes", &px, w, h);
    goto(&mut a, SceneId::Play(Mode::Ai)); run(&mut a, 0.2);
    a.key(0x1C, true); a.key(0x1C, false); run(&mut a, 0.3);
    a.render(&mut px); save_ppm("partida_mira", &px, w, h);
    a.key(0x39, true); run(&mut a, 0.55); a.key(0x39, false); run(&mut a, 0.25);
    a.render(&mut px); save_ppm("partida_quebra", &px, w, h);
    run(&mut a, 10.0); a.render(&mut px); save_ppm("partida_depois", &px, w, h);
    for (i, sk) in [3usize, 4, 5].iter().enumerate() {
        a.ctx.set.table_skin = *sk; a.ctx.set.ball_skin = *sk; a.ctx.set.cue_skin = *sk;
        a.render(&mut px); save_ppm(&format!("skin_{}", i), &px, w, h);
    }
    let (w2, h2) = (1280, 800);
    let mut px2 = vec![0u32; w2 * h2];
    a.resize(w2, h2);
    a.render(&mut px2); save_ppm("partida_qemu", &px2, w2, h2);
}

#[test]
#[ignore]
fn tempo_de_quadro() {
    let (w, h) = (1800, 1200);
    let mut px = vec![0u32; w * h];
    let mut a = app(w, h);
    goto(&mut a, SceneId::Play(Mode::Practice));
    a.key(0x1C, true); a.key(0x1C, false);
    a.render(&mut px);
    let t0 = std::time::Instant::now();
    for _ in 0..60 { a.update(1.0 / 60.0); a.render(&mut px); }
    let ms = t0.elapsed().as_secs_f64() * 1000.0 / 60.0;
    std::println!("quadro da partida 1800x1200: {:.2} ms", ms);
    let t1 = std::time::Instant::now();
    a.ctx.set.table_skin = 4;
    a.render(&mut px);
    std::println!("mesa nova (pré-desenho): {:.1} ms", t1.elapsed().as_secs_f64() * 1000.0);
}

/// C30: a janela muda de tamanho no meio do menu (Super tira da tela cheia): o quadro novo cabe inteiro.
#[test]
#[ignore]
fn redimensiona_no_menu() {
    let (w, h) = (1024usize, 768usize);
    let mut a = app(w, h);
    let mut px = std::vec![0u32; w * h];
    goto(&mut a, SceneId::Menu); run(&mut a, 0.5);
    a.key(0x1C, true); a.key(0x1C, false); run(&mut a, 0.8); a.render(&mut px); save_ppm("rs_antes", &px, w, h);
    let (w2, h2) = (762usize, 474usize);
    a.resize(w2, h2);
    let mut px2 = std::vec![0u32; w2 * h2];
    a.render(&mut px2); save_ppm("rs_logo_depois", &px2, w2, h2);
    run(&mut a, 1.0); a.render(&mut px2); save_ppm("rs_depois", &px2, w2, h2);
}
