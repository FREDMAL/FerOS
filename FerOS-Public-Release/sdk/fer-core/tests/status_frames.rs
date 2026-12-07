//! Grava a barra de status (bateria + Wi-Fi) em alguns estados, para revisão visual:
//!   FER_SNAP_DIR=/tmp/st cargo test -p fer-core --test status_frames -- --ignored
use fer_core::keymap::Key;
use fer_core::shell::{BatteryInfo, Shell};
use netcore::proto::wifi as pw;
use std::path::Path;

#[test]
#[ignore]
fn dump_status_bar() {
    let Ok(dir) = std::env::var("FER_SNAP_DIR") else { return };
    let (w, h) = (1024usize, 768usize);
    let mut s = Shell::new(w, h);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    s.set_battery(Some(BatteryInfo { pct: 76, charging: false }));
    let states = [
        ("desligado", pw::State { state: pw::S_OFF, ..Default::default() }),
        ("procurando", pw::State { state: pw::S_SCANNING, ..Default::default() }),
        ("fraco", pw::State { state: pw::S_ONLINE, rssi: -80, channel: 6, ip: [10, 0, 0, 2], ssid: "Casa".into() }),
        ("forte", pw::State { state: pw::S_ONLINE, rssi: -45, channel: 6, ip: [10, 0, 0, 2], ssid: "Casa".into() }),
    ];
    for (name, st) in states {
        s.wifi_state(st);
        for _ in 0..5 { s.update(1.0 / 60.0); }
        let px = s.render().px.clone();
        let mut data = Vec::with_capacity(w * 34 * 3);
        for p in &px[..w * 34] { data.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        let f = std::fs::File::create(Path::new(&dir).join(format!("status-{name}.png"))).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, 34);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&data).unwrap();
    }
}
