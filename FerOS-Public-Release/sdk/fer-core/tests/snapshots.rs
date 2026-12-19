//! Quadros reais do shell em 1024x768: grava PNGs (para olhar) e compara um hash com o
//! "dourado" em `tests/golden.txt`, para pegar regressoes visuais.
//!   FER_SNAP_DIR=/tmp/snaps cargo test -p fer-core --release --test snapshots
//!   FER_BLESS=1 ...   (regrava o dourado depois de uma mudanca visual intencional)
use fer_core::bootanim::BootAnim;
use fer_core::gfx::Canvas;
use fer_core::keymap::Key;
use fer_core::shell::{Screen, Shell};
use std::{collections::BTreeMap, fs, path::Path};

const NOW: u64 = 1_793_795_415; // 2026-11-04 12:30:15 UTC

fn fnv(px: &[u32]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in px { for b in p.to_le_bytes() { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); } }
    h
}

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

const PRAIA: (f32, f32) = (765.0, 262.0);
fn settle(s: &mut Shell) { for _ in 0..300 { s.update(1.0 / 60.0); } }

#[test]
fn golden_frames() {
    let (w, h) = (1024, 768);
    let mut s = Shell::new(w, h);
    // o padrão do sistema é o fundo preto; os quadros de referência usam o papel de parede colorido para pegar regressões de desenho
    s.set_wallpaper(0);
    s.set_unix_time(NOW);
    let mut frames: Vec<(&str, Vec<u32>)> = vec![];
    // animacao de boot (C3.192: aos 3,3 s, os cometas mergulhando para o choque; barra e "NN%")
    let mut boot = BootAnim::new(w, h);
    for _ in 0..200 { boot.update(1.0 / 60.0); }
    let mut bcv = Canvas::new(w, h);
    boot.render(&mut bcv);
    frames.push(("00_boot", bcv.px.clone()));
    let mut grab = |name, s: &mut Shell| frames.push((name, s.render().px.clone()));

    s.update(0.3);
    grab("01_lock", &mut s);
    s.pointer_down(512.0, 700.0);
    s.pointer_move(512.0, 500.0);
    grab("02_lock_dragging", &mut s);
    s.pointer_up(512.0, 300.0);
    settle(&mut s);
    assert_eq!(s.screen(), Screen::Home);
    grab("03_home", &mut s);
    for c in "cal".chars() { s.key(Key::Char(c)); }
    s.update(0.5);
    grab("04_search", &mut s);
    s.key(Key::Escape);
    s.pointer_move_rel(-40.0, -40.0);
    s.pointer_move_rel(300.0, 200.0);
    let (x, y) = s.pointer();
    s.pointer_down(x, y);
    s.pointer_up(x, y);
    s.update(0.2);
    grab("05_home_cursor", &mut s);

    // painel de ajustes rapidos e menu de energia
    s.open_qs();
    settle(&mut s);
    grab("06_quick_settings", &mut s);
    s.power_menu_show();
    settle(&mut s);
    grab("07_power_menu", &mut s);

    // janelas: abrir o Relogio pela busca (meio da animacao e tela cheia), minimizar, e as abas laterais
    s.close_qs();
    s.power_menu_hide();
    settle(&mut s);
    for c in "relog".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    s.update(0.12);
    grab("08_window_opening", &mut s);
    settle(&mut s);
    grab("09_window_clock", &mut s);
    s.key(Key::Escape); // minimiza
    settle(&mut s);
    let swipe = |s: &mut Shell, a: f32, b: f32| {
        s.pointer_down(a, 400.0);
        for k in 1..=8 { s.pointer_move(a + (b - a) * k as f32 / 8.0, 400.0); s.update(0.016); }
        s.pointer_up(b, 400.0);
        settle(s);
    };
    swipe(&mut s, 800.0, 200.0);
    grab("10_open_apps", &mut s);
    swipe(&mut s, 200.0, 800.0);
    swipe(&mut s, 200.0, 800.0);
    grab("11_today", &mut s);

    // Configuracoes: abre pela busca; paginas Rede e Tela (brilho e rotacao reais)
    s.key(Key::Escape); // volta para a aba de apps
    s.key(Key::Escape); // limpa a busca
    settle(&mut s);
    for c in "config".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    settle(&mut s);
    grab("12_settings_rede", &mut s);
    // Wi-Fi ligado com redes da varredura (o que o net-svc mandaria) e a janela de senha com o teclado na tela
    {
        use netcore::proto::wifi as pw;
        let (px, py) = s.pointer();
        s.wifi_state(pw::State { state: pw::S_READY, ..Default::default() });
        for (i, (n, sec, rssi, ch)) in [("Casa da Maria", pw::SEC_WPA2, -48i8, 6u8), ("Cafe Centro", pw::SEC_OPEN, -67, 11), ("Escritorio 5G", pw::SEC_WPA2, -74, 149), ("Rede Antiga", pw::SEC_UNSUPPORTED, -88, 1)].iter().enumerate() {
            s.wifi_net(pw::Net { index: i as u8, total: 4, rssi: *rssi, sec: *sec, channel: *ch, ssid: (*n).into() });
        }
        settle(&mut s);
        grab("12b_settings_wifi_redes", &mut s);
        s.pointer_down(660.0, 323.0);
        s.pointer_up(660.0, 323.0);
        for c in "minha-senha".chars() { s.key(Key::Char(c)); }
        settle(&mut s);
        grab("12c_settings_wifi_senha", &mut s);
        s.key(Key::Escape);
        s.wifi_state(pw::State { state: pw::S_ONLINE, rssi: -48, channel: 6, ip: [192, 168, 0, 23], ssid: "Casa da Maria".into() });
        settle(&mut s);
        grab("12d_settings_wifi_conectado", &mut s);
        s.wifi_state(pw::State { state: pw::S_OFF, ..Default::default() });
        s.pointer_move(px, py);
        settle(&mut s);
    }
    // C16: menu reorganizado — Rede (0), Tela (1), Bateria (2, C25), Papel de parede (3), Som, Notificações, Privacidade (6), ...
    s.key(Key::Down);
    settle(&mut s);
    grab("13_settings_tela", &mut s);
    // C25: Bateria (2), com uma leitura como a do Surface Go
    s.set_battery_detail(Some(fer_core::shell::BatteryDetail { pct: 64, state: 0, ac: Some(false), critical: false, count: 1, minutes: Some(185), volt_mv: 7_912,
        power_mw: Some(5_240), remaining_mwh: 16_200, full_mwh: 25_300, design_mwh: 27_500, design_mv: 7_660, cycles: Some(142) }));
    s.set_battery_names("DYNH01\tSurface\tLION");
    s.key(Key::Down);
    settle(&mut s);
    grab("13b_settings_bateria", &mut s);
    // C32: "Estilo" (4) entrou depois de "Papel de parede": Privacidade é a 7
    for _ in 0..5 { s.key(Key::Down); }
    settle(&mut s);
    grab("14_settings_privacidade", &mut s);
    // Privacidade e segurança → Tela de bloqueio, com o menu do atraso para apagar a tela aberto
    s.pointer_down(900.0, 275.0);
    s.pointer_up(900.0, 275.0);
    settle(&mut s);
    grab("14a_settings_tela_bloqueio_menu", &mut s);
    s.pointer_down(400.0, 740.0);
    s.pointer_up(400.0, 740.0);
    settle(&mut s);
    for _ in 0..4 { s.key(Key::Up); }
    settle(&mut s);
    s.set_wallpaper(3);
    settle(&mut s);
    grab("14b_settings_papel_de_parede", &mut s);
    // C32: a página Estilo com as duas prévias (o Fer em uso)
    s.key(Key::Down);
    settle(&mut s);
    grab("14e_settings_estilo", &mut s);
    // C16: as duas páginas novas do menu reorganizado
    for _ in 0..4 { s.key(Key::Down); }
    settle(&mut s);
    grab("14c_settings_dispositivos", &mut s);
    s.key(Key::Down);
    settle(&mut s);
    grab("14d_settings_sobre", &mut s);

    // C25: Monitor com o testador da bateria medindo há 3 min (energia do processador e acordadas como o kernel daria)
    s.key(Key::Escape);
    s.key(Key::Escape);
    settle(&mut s);
    for c in "monit".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    settle(&mut s);
    s.set_perf(fer_core::shell::PerfData { uptime_s: 1834, loops_per_s: 31.0, fps: 4.0, cycle_ms: 2.1, cycle_max_ms: 9.0, render_ms: 6.5, present_ms: 2.2, sleep_ms: 30.0,
        heap_kib: 41_000, heap_peak_kib: 52_000, heap_limit_kib: 98_304, cpu_mhz: 800, cpu_base_mhz: 1600, cpu_busy_pct: 6.0, cpu_cores: vec![8.0, 4.0, 7.0, 5.0], cpu_mode: "HWP".into(),
        pkg_mw: 1_840, cores_mw: 620, gfx_mw: 310, wakes_per_s: 132.0, epp: 0x80, hist: (0..120).map(|i| 2.0 + (i % 7) as f32).collect(), ..Default::default() });
    s.set_energy(fer_core::shell::EnergySample { rapl: true, pkg_mw: 1_840, cores_mw: 620, gfx_mw: 310, wakes_per_s: 132.0, epp: 0x80 });
    s.battery_test_toggle();
    for _ in 0..1800 { s.update(0.1); }
    settle(&mut s);
    grab("29_monitor_testador_bateria", &mut s);
    s.battery_test_toggle();
    // Arquivos: listagem falsa entregue como o laco principal faria
    s.key(Key::Escape);
    s.key(Key::Escape);
    settle(&mut s);
    for c in "arquiv".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    settle(&mut s);
    let ent = |n: &str, d: bool, sz: u64| fer_core::shell::FsEntry { name: n.into(), dir: d, size: sz };
    let (id, p) = s.take_fs_request().expect("pedido de listagem");
    s.fs_listing(id, &p, Ok(vec![ent("system", true, 0), ent("public", true, 0), ent("apps", true, 0), ent("boot.log", false, 2048), ent("LEIAME.txt", false, 812), ent("dados.bin", false, 3 << 20)]));
    settle(&mut s);
    grab("15_files_raiz", &mut s);
    s.key(Key::Right);
    s.key(Key::Enter);
    let (id, p) = s.take_fs_request().expect("pedido");
    s.fs_listing(id, &p, Err(-13));
    settle(&mut s);
    grab("16_files_erro", &mut s);

    // Navegador: pagina inicial e pagina de erro honesta (sem rede)
    s.key(Key::Escape);
    s.key(Key::Escape);
    settle(&mut s);
    for c in "naveg".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    settle(&mut s);
    s.net_state(2, [10, 0, 2, 15], [0x52, 0x54, 0x00, 0x12, 0x34, 0x56], false); // rede pronta, mas sem RDRAND (qemu64): a pagina inicial (https) explica por que nao abre
    let g = s.take_net_request().expect("pedido https");
    s.net_done(&netcore::proto::Done { id: g.id, status: 0, error: netcore::proto::E_TLS_UNAVAILABLE, size: 0, name: String::new() }, None);
    settle(&mut s);
    grab("17_navegador_google", &mut s);
    // endereco vazio + Enter = pagina de nova aba (campo de pesquisa e atalhos)
    s.key(Key::Char('x'));
    s.key(Key::Backspace);
    s.key(Key::Enter);
    settle(&mut s);
    grab("18_navegador_nova_aba", &mut s);
    // teclado na tela: ícone ao lado do X (cabeçalho em y 34..82 u, ícone em x = w - 132..70 u)
    {
        let (px, py) = s.pointer();
        let (kx, ky) = (1024.0 - 101.0, 34.0 + 24.0);
        s.pointer_down(kx, ky);
        s.pointer_up(kx, ky);
        // no meio da animação: o teclado sai da barra de baixo, ainda menor e transparente
        for _ in 0..5 { s.update(1.0 / 60.0); }
        grab("18a_navegador_teclado_surgindo", &mut s);
        settle(&mut s);
        grab("18b_navegador_teclado", &mut s);
        s.pointer_down(kx, ky);
        s.pointer_up(kx, ky);
        s.pointer_move(px, py);
        settle(&mut s);
    }
    for c in "example.com".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    settle(&mut s);
    grab("19_navegador_sem_rede", &mut s);
    // o pedido de example.com ainda esta na fila do net-svc: responde (DNS falhou) para liberar a fila
    let pend = s.take_net_request().expect("pedido pendente de example.com");
    s.net_done(&netcore::proto::Done { id: pend.id, status: 0, error: netcore::proto::E_DNS, size: 0, name: String::new() }, None);
    // uma pagina http:// de verdade (resposta simulada do net-svc): HTML com CSS basico e links
    for c in "http://10.0.2.2/a.html".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    let req = s.take_net_request().expect("pedido de rede");
    let html = b"<html><head><title>Pagina de teste</title><style>body{background:#fafafa} h1{color:#1a73e8} .aviso{background:#fff3cd;color:#664d03} .c{text-align:center;color:#5f6368;font-size:13px} a{color:#0b57d0}</style></head><body><h1>Ola do servidor</h1><p>Esta pagina veio por <b>HTTP</b> e e desenhada com <i>CSS basico</i>: cores, fundos e <a href=\"/proxima.html\">links clicaveis</a>. Sem JavaScript.</p><p class=aviso>Aviso com fundo e cor vindos da folha de estilo.</p><h2>Lista</h2><ol><li>primeiro item</li><li>segundo item com um texto um pouco mais longo para mostrar a quebra de linha dentro de uma lista numerada</li></ol><form action=/busca><input name=q size=28 placeholder='Pesquisar nesta pagina'> <input type=submit value=Buscar></form><blockquote>Uma citacao recuada.</blockquote><hr><p class=c>rodape centralizado [imagem nao carregada]</p></body></html>";
    s.net_done(&netcore::proto::Done { id: req.id, status: 200, error: 0, size: html.len() as u32, name: String::new() }, Some(html));
    settle(&mut s);
    grab("20_navegador_pagina_http", &mut s);

    // pagina com imagens PNG de verdade (resposta simulada: pagina, depois cada imagem)
    let gradient = |w: u32, h: u32, alpha: bool| -> Vec<u8> {
        let mut data = Vec::new();
        for y in 0..h { for x in 0..w {
            let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
            let inside = (dx * dx + dy * dy).sqrt() < h as f32 * 0.45;
            data.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 200]);
            if alpha { data.push(if inside { 255 } else { 0 }); }
        } }
        let mut out = Vec::new();
        { let mut e = png::Encoder::new(&mut out, w, h); e.set_color(if alpha { png::ColorType::Rgba } else { png::ColorType::Rgb }); e.set_depth(png::BitDepth::Eight); e.write_header().unwrap().write_image_data(&data).unwrap(); }
        out
    };
    for c in "http://10.0.2.2/fotos.html".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    let req = s.take_net_request().expect("pedido da pagina de imagens");
    let page = b"<html><head><title>Fotos</title></head><body><h1>Imagens na pagina</h1><p>Um PNG opaco e um PNG com transparencia (composto sobre branco), reduzidos para caber:</p><p><img src=a.png width=300 alt=gradiente> <img src=b.png width=160 alt=circulo> <img src=c.png width=120 height=80 alt=quebrada></p><p>Imagens que falham mostram o texto alternativo.</p></body></html>";
    s.net_done(&netcore::proto::Done { id: req.id, status: 200, error: 0, size: page.len() as u32, name: String::new() }, Some(page));
    for (i, png) in [gradient(600, 300, false), gradient(200, 200, true)].into_iter().enumerate() {
        let r = s.take_net_request().unwrap_or_else(|| panic!("pedido da imagem {i}"));
        assert_eq!(r.mode, netcore::proto::MODE_IMAGE);
        s.net_done(&netcore::proto::Done { id: r.id, status: 200, error: 0, size: png.len() as u32, name: String::new() }, Some(&png));
    }
    let r = s.take_net_request().expect("terceira imagem");
    s.net_done(&netcore::proto::Done { id: r.id, status: 404, error: 0, size: 0, name: String::new() }, None);
    settle(&mut s);
    grab("21_navegador_imagens", &mut s);
    // link de um .ogg: o arquivo vai para /downloads e a aba vira um player que já toca (forma de onda real)
    for c in "http://10.0.2.2/musica/faixa.ogg".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    let r = s.take_net_request().expect("pedido do .ogg");
    s.net_done(&netcore::proto::Done { id: r.id, status: 200, error: 0, size: 56_012, name: "faixa.ogg".into() }, None);
    let p = s.take_music_open_request().expect("o navegador pede para tocar");
    s.music_opened(&p, Ok(fer_core::shell::MusicTrack { artist: "Fer".into(), album: "downloads".into(), title: "Faixa Vorbis".into(), secs: 183.0,
        peaks: (0..fer_core::shell::MUSIC_PEAKS).map(|i| (60 + ((i * 53) % 170) as i32 - ((i % 9) as i32 * 7)).clamp(20, 250) as u8).collect(), path: p.clone() }));
    for _ in 0..(4 * 60) { s.update(1.0 / 60.0); }
    s.render();
    grab("21b_navegador_player_audio", &mut s);
    s.music_stop();

    // Musica (biblioteca simulada), Texto (conteudo simulado) e Relogio analogico
    let tr = |al: &str, ti: &str, secs: f32| fer_core::shell::MusicTrack { artist: "Floresta Viva".into(), album: al.into(), title: ti.into(), secs, peaks: (0..160).map(|i| (40 + (i * 37 % 150)) as u8).collect(), path: String::new() };
    s.set_music_library(vec![tr("Manha na Mata", "Passaros ao amanhecer", 195.0), tr("Manha na Mata", "Vento nas arvores", 210.0), tr("Manha na Mata", "Rio corrente", 188.0), tr("Mar e Vento", "Ondas na praia", 240.0)]);
    for (name, app, keys) in [("22_musica", "musica", true), ("23_texto", "texto", false), ("24_relogio", "reloj", false)] {
        s.key(Key::Escape);
        s.key(Key::Escape);
        settle(&mut s);
        let q = if name == "24_relogio" { "relogio" } else { app };
        for c in q.chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        settle(&mut s);
        if keys {
            // toca a 2a faixa (toque na linha 2 da lista) e avanca o relogio
            s.pointer_down(700.0, 215.0);
            s.pointer_up(700.0, 215.0);
            for _ in 0..90 { s.update(1.0 / 60.0); }
        }
        if name == "23_texto" {
            s.set_text("", Ok((b"Diagnostico do video\nlinha longa ".iter().chain(b"abcdefghij ".iter().cycle().take(180)).copied().chain(b"\n\nSegundo paragrafo.\nTerceira linha.\n".iter().copied()).collect(), false)));
        }
        grab(name, &mut s);
        if name == "22_musica" { s.music_set_mini(true); settle(&mut s); grab("27_musica_mini", &mut s); s.music_set_mini(false); settle(&mut s); }
    }

    // Arquivos com miniaturas e o app Imagens
    {
        let mut s = Shell::new(w, h);
        s.set_wallpaper(0);
        s.set_unix_time(NOW);
        s.update(0.3);
        s.pointer_down(512.0, 700.0);
        s.pointer_move(512.0, 500.0);
        s.pointer_up(512.0, 300.0);
        settle(&mut s);
        for c in "arquiv".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        settle(&mut s);
        let ent = |n: &str, d: bool, sz: u64| fer_core::shell::FsEntry { name: n.into(), dir: d, size: sz };
        let (id, p) = s.take_fs_request().expect("pedido");
        s.fs_listing(id, &p, Ok(vec![ent("ferias", true, 0), ent("praia.jpg", false, 2 << 20), ent("montanha.jpg", false, 3 << 20), ent("logo.png", false, 40_000), ent("quebrada.jpg", false, 9), ent("nota.txt", false, 120)]));
        settle(&mut s);
        let grad = |w: u32, h: u32, f: &dyn Fn(f32, f32) -> (u8, u8, u8)| -> (u32, u32, Vec<u32>) {
            (w, h, (0..w * h).map(|i| { let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32); let (r, g, b) = f(x, y); 0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32 }).collect())
        };
        while let Some((p, sz)) = s.take_thumb_request() {
            let img = match p.as_str() {
                "/praia.jpg" => Some(grad(160, 120, &|x, y| if y < 0.55 { (40 + (y * 200.0) as u8, 120 + (y * 100.0) as u8, 230) } else { (230, 200 - (x * 40.0) as u8, 120) })),
                "/montanha.jpg" => Some(grad(120, 160, &|x, y| ((60.0 + 80.0 * y) as u8, (90.0 + 60.0 * x) as u8, (140.0 + 90.0 * (1.0 - y)) as u8))),
                "/logo.png" => Some(grad(64, 64, &|x, y| if (x - 0.5).powi(2) + (y - 0.5).powi(2) < 0.16 { (240, 80, 90) } else { (30, 30, 40) })),
                _ => None,
            };
            s.set_thumb(&p, sz, img);
        }
        settle(&mut s);
        grab("25_arquivos_miniaturas", &mut s);
        // abre a praia no app Imagens (toque duplo no item) e entrega pixels
        let pic = grad(640, 480, &|x, y| if y < 0.55 { (40 + (y * 200.0) as u8, 120 + (y * 100.0) as u8, 230) } else { (230, 200 - (x * 40.0) as u8, 120) });
        for (x, y) in [(PRAIA.0, PRAIA.1), (PRAIA.0, PRAIA.1)] { s.pointer_down(x, y); s.pointer_up(x, y); s.update(0.05); }
        settle(&mut s);
        let rq = s.take_photo_request();
        if let Some(rq) = rq { s.set_photo(&rq.path, Ok(fer_core::shell::PhotoData { w: pic.0, h: pic.1, px: pic.2, orig_w: 4032, orig_h: 3024 })); } else { println!("SEM PEDIDO"); }
        settle(&mut s);
        grab("26_imagens", &mut s);
    }
    // tela de bloqueio com notificações (Wi-Fi conectado/desconectado dos quadros 12d; download do quadro 21b)
    s.hw_button(0);
    for _ in 0..120 { s.update(1.0 / 60.0); }
    s.hw_button(0);
    settle(&mut s);
    grab("28_bloqueio_notificacoes", &mut s);

    if let Ok(d) = std::env::var("FER_SNAP_DIR") {
        for (name, px) in &frames { save_png(Path::new(&d), name, px, w, h); }
    }

    // invariantes basicas: todo quadro e opaco e nao e uniforme
    for (name, px) in &frames {
        assert_eq!(px.len(), w * h, "{name}");
        assert!(px.iter().all(|p| p >> 24 == 0xFF), "{name}: pixel nao opaco");
        let distinct = px.iter().step_by(97).collect::<std::collections::BTreeSet<_>>().len();
        assert!(distinct > 50, "{name}: quadro quase uniforme ({distinct} cores)");
    }
    // os quadros devem diferir entre si (a interface reage a entrada)
    let hashes: Vec<u64> = frames.iter().map(|(_, p)| fnv(p)).collect();
    for i in 0..hashes.len() { for j in i + 1..hashes.len() { assert_ne!(hashes[i], hashes[j], "{} == {}", frames[i].0, frames[j].0); } }

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden.txt");
    let current: BTreeMap<&str, u64> = frames.iter().map(|(n, p)| (*n, fnv(p))).collect();
    if std::env::var("FER_BLESS").is_ok() {
        let text: String = current.iter().map(|(n, h)| format!("{n} {h:016x}\n")).collect();
        fs::write(&golden_path, text).unwrap();
        return;
    }
    let want = fs::read_to_string(&golden_path).expect("tests/golden.txt ausente: rode com FER_BLESS=1");
    let want: BTreeMap<&str, u64> = want.lines().filter_map(|l| { let (n, h) = l.split_once(' ')?; Some((n, u64::from_str_radix(h, 16).ok()?)) }).collect();
    for (n, h) in &current {
        assert_eq!(want.get(n), Some(h), "regressao visual em {n} (se intencional: FER_BLESS=1)");
    }
}
