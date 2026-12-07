//! Ponta a ponta do app Vídeos (no host): a biblioteca recebe vídeos, as capas saem de quadros REAIS decodificados
//! pelo `mp3core` (H.264, VP9, VP8, AV1 dos vetores de teste) e a tela é desenhada. Com `FER_SNAP_DIR` grava
//! `app-videos.png`.
use mp3core::video as mv;
use mp3core::Mem;
use fer_core::icons::AppId;
use fer_core::keymap::Key;
use fer_core::shell::{Shell, VidMeta, POSTER_H, POSTER_W};

fn poster(file: &str, at: f32) -> Vec<u32> {
    let data = std::fs::read(format!("{}/../../system/runtime/media/mp3core/testdata/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (meta, mut st) = mv::open(&mut Mem(&data)).unwrap();
    st.seek(meta.secs * at);
    let (_, f) = st.next_frame(&mut Mem(&data)).unwrap();
    let k = (POSTER_W as f32 / f.width as f32).max(POSTER_H as f32 / f.height as f32);
    let (w, h) = (((f.width as f32 * k).ceil() as usize).max(POSTER_W), ((f.height as f32 * k).ceil() as usize).max(POSTER_H));
    let mut rgb = Vec::new();
    mv::to_rgb(&f, w, h, &mut rgb);
    let (ox, oy) = ((w - POSTER_W) / 2, (h - POSTER_H) / 2);
    (0..POSTER_H).flat_map(|y| rgb[(oy + y) * w + ox..(oy + y) * w + ox + POSTER_W].to_vec()).collect()
}

#[test]
fn the_videos_app_shows_a_poster_grid_with_real_frames() {
    let (w, h) = (1280usize, 800usize);
    let mut s = Shell::new(w, h);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.vids_load_cfg("fav\t/usb/PEN/Filmes/A Lenda de Orion.mp4\nfav\t/videos/As Estacoes.webm\n");
    s.open_app(AppId::Videos);
    for _ in 0..90 { s.update(1.0 / 60.0); s.render(); }
    assert!(s.vids_wants_scan());
    s.vids_scan_started();
    let list = [
        ("/usb/PEN/Filmes/Cidade de Vidro.mp4", 5520.0, 3840, 2160, "vid_main.mp4"),
        ("/usb/PEN/Filmes/A Lenda de Orion.mp4", 6310.0, 1920, 1080, "vid_vp9.webm"),
        ("/videos/Documentario do sistema.mkv", 2710.0, 1920, 1080, ""),
        ("/videos/As Estacoes.webm", 5520.0, 7680, 4320, "vid_av1.webm"),
        ("/usb/PEN/Series/O Farol.mkv", 3125.0, 1280, 720, "vid_vp8.webm"),
        ("/usb/PEN/Filmes/Cronicas do Norte.mp4", 7320.0, 3840, 2160, "vid_high.mp4"),
        ("/usb/PEN/Filmes/Martano.mp4", 5940.0, 1920, 1080, "vid_base.mp4"),
        ("/usb/PEN/Filmes/Woods.webm", 4800.0, 2560, 1440, "vid_vp9odd.webm"),
        ("/usb/PEN/Series/Harst Deteris.mkv", 2400.0, 1920, 1080, "vid_av1svt.mp4"),
        ("/videos/Viagem de Verao.mp4", 1800.0, 1280, 720, ""),
        ("/videos/Sinais Nado.mp4", 5200.0, 3840, 2160, "vid_frag.mp4"),
        ("/downloads/clipe.webm", 185.0, 1920, 1080, ""),
    ];
    for (i, (p, secs, vw, vh, src)) in list.iter().enumerate() {
        s.vids_add(VidMeta { path: (*p).into(), size: 1, secs: *secs, width: *vw, height: *vh, codec: "H.264".into() });
        let _ = i;
        let _ = src;
    }
    s.vids_scan_done();
    s.render();
    // as capas pedidas saem de quadros reais
    let mut made = 0;
    while let Some(p) = s.vids_poster_request() {
        let src = list.iter().find(|x| x.0 == p).unwrap().4;
        if src.is_empty() { s.vids_poster(&p, 0, 0, None); continue; }
        s.vids_poster(&p, POSTER_W, POSTER_H, Some(poster(src, 0.3)));
        made += 1;
    }
    assert_eq!(made, 9);
    for _ in 0..30 { s.update(1.0 / 60.0); }
    let px = s.render().px.clone();
    // fundo roxo-escuro e capas coloridas
    let colorful = px.iter().filter(|&&p| { let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255); r.max(g).max(b) - r.min(g).min(b) > 80 }).count();
    assert!(colorful > 50_000, "{colorful}");
    if let Ok(dir) = std::env::var("FER_SNAP_DIR") {
        let mut d = Vec::with_capacity(w * h * 3);
        for p in &px { d.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        let f = std::fs::File::create(std::path::Path::new(&dir).join("app-videos.png")).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&d).unwrap();
    }
}
