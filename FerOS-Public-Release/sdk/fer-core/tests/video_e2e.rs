//! Ponta a ponta do vídeo (como a GUI faz, mas no host): o navegador abre um link `.mp4`/`.webm`, o shell pede para
//! abrir, o `mp3core` decodifica de verdade (H.264, VP8, VP9, AV1), o som do arquivo abre pelo `open_audio` (AAC, Vorbis,
//! Opus), o relógio segue o som e os quadros chegam ao player e são desenhados.
//! Com `FER_SNAP_DIR` grava a tela do player de cada formato.
use mp3core::video as mv;
use mp3core::Mem;
use netcore::proto as np;
use fer_core::keymap::Key;
use fer_core::shell::{MusicTrack, Shell, VideoCmd, VideoInfo};

fn done(id: u32, status: u16, size: u32, name: &str) -> np::Done { np::Done { id, status, error: 0, size, name: name.into() } }

#[test]
fn browser_plays_a_real_h264_mp4_in_sync_with_its_audio_clock() { play("vid_main.mp4", "H.264", "AAC", "player-video.png"); }
#[test]
fn browser_plays_webm_vp8_vp9_and_av1_with_their_sound() {
    play("vid_vp9.webm", "VP9", "Opus", "player-video-vp9.png");
    play("vid_vp8.webm", "VP8", "Vorbis", "player-video-vp8.png");
    play("vid_av1.webm", "AV1", "Opus", "player-video-av1.png");
}

fn play(file: &str, codec: &str, sound: &str, snap: &str) {
    let data = std::fs::read(format!("{}/../../system/runtime/media/mp3core/testdata/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (w, h) = (1024usize, 768usize);
    let mut s = Shell::new(w, h);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    for c in "naveg".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    for _ in 0..200 { s.update(1.0 / 60.0); s.render(); }
    s.net_state(2, [10, 0, 2, 15], [1; 6], true);
    if let Some(g) = s.take_net_request() { s.net_done(&np::Done { id: g.id, status: 0, error: np::E_TLS, size: 0, name: String::new() }, None); }
    for c in format!("http://10.0.2.2/videos/{file}").chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    let r = s.take_net_request().expect("pedido do vídeo");
    s.net_done(&done(r.id, 200, data.len() as u32, file), None);
    s.update(1.0 / 60.0);
    // a GUI recebe o pedido e abre o arquivo
    let path = match s.take_video_cmd() { Some(VideoCmd::Open(p)) => p, other => panic!("{other:?}") };
    assert_eq!(path, format!("/downloads/{file}"));
    let (meta, mut st) = mv::open(&mut Mem(&data)).expect("abre o vídeo");
    assert_eq!(meta.codec, codec);
    let (_, audio) = mp3core::open_audio(&mut Mem(&data)).expect("som do mesmo arquivo");
    assert_eq!(audio.format(), sound);
    s.video_opened(&path, Ok(VideoInfo { width: meta.width, height: meta.height, secs: meta.secs, has_audio: meta.has_audio, codec: meta.codec }));
    // o som (AAC do mesmo MP4) vai pelo player de música
    assert_eq!(s.take_music_open_request().as_deref(), Some(path.as_str()));
    s.music_opened(&path, Ok(MusicTrack { artist: String::new(), album: "downloads".into(), title: file.into(), secs: meta.secs, peaks: Vec::new(), path: path.clone() }));
    // laço da GUI por 1,2 s
    let mut next = None;
    let mut rgb = Vec::new();
    let mut shown = 0usize;
    for _ in 0..72 {
        s.update(1.0 / 60.0);
        let Some(t) = s.video_clock() else { continue };
        let (vp, vw, vh) = s.video_view().unwrap();
        assert_eq!(vp, path);
        let mut show = None;
        loop {
            if next.is_none() { next = st.next_frame(&mut Mem(&data)); }
            match &next { Some((pts, _)) if *pts <= t as f64 + 1e-3 => { show = next.take(); } _ => break }
        }
        if let Some((pts, f)) = show { mv::to_rgb(&f, vw, vh, &mut rgb); s.video_frame(&path, pts as f32, vw, vh, rgb.clone()); shown += 1; }
        s.render();
    }
    let clock = s.video_clock().unwrap();
    assert!((clock - s.music_pos()).abs() < 1e-6, "relógio do vídeo = relógio do som");
    assert!(clock > 1.1 && shown >= 25, "{file}: clock {clock}, {shown} quadros mostrados");
    assert_eq!(st.errors, 0, "{file}");
    // o quadro desenhado fica no meio da página: amostra pixels coloridos (o testsrc2 tem cores fortes)
    let px = s.render().px.clone();
    let colorful = px.iter().filter(|&&p| { let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255); r.max(g).max(b) - r.min(g).min(b) > 80 }).count();
    assert!(colorful > 20_000, "{file}: o vídeo aparece na tela ({colorful} pixels coloridos)");
    if let Ok(dir) = std::env::var("FER_SNAP_DIR") {
        let mut d = Vec::with_capacity(w * h * 3);
        for p in &px { d.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        let f = std::fs::File::create(std::path::Path::new(&dir).join(snap)).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&d).unwrap();
    }
}
