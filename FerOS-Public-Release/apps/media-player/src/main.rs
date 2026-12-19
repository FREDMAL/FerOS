//! **Biblioteca do app Vídeos em processo próprio** (C3.187). Varrer `/videos`, `/downloads` e os pendrives, ler de
//! cada arquivo a duração, a resolução e o codec (MP4, WebM, MKV) e fazer a capa com um quadro do próprio vídeo rodam
//! aqui, num processo isolado (sem tela, toque, PCI ou DMA). Até a C3.186 isso tudo rodava dentro da interface: um
//! arquivo estragado derrubava a interface inteira.
//!
//! O player continua na interface (o som e a tela são dela; quem decodifica para tocar é o FerMedia). Tocar um vídeo é
//! um pedido para ela (`CTL_PLAY`). Favoritos e vistos ficam em `/config/videos.cfg`, gravado por este processo.
#![no_std]
#![no_main]
extern crate alloc;

#[path = "../../shared/remote.rs"]
mod remote;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_core::filesproto::{self as fp, Op};
use fer_core::shell::{VidMeta, VidsApp};
use fer_core::webproto::{FromApp, ToApp};
use mp3core::video as mv;
use mp3core::Source;
use fer_rt::{println, sys};
use remote::*;

fer_rt::entry!(main);

const CFG: &str = fer_rt::paths::VIDEOS_LIB;
const MAX_DEPTH: u8 = 6;
const MAX_DIRS: usize = 400;
/// Depois de cada passo espera `PACE`× o tempo que ele levou (o resto do sistema respira).
const PACE: u64 = 2;
/// Blocos lidos do pendrive pela interface (cabem na caixa de correio).
const BLOCK: u64 = 512 * 1024;
const BLOCKS: usize = 8;

fn join(dir: &str, name: &str) -> String { if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") } }

/// Arquivo de pendrive aos pedaços, lidos pela interface (`ReadAt`), com um cache pequeno de blocos.
struct UsbSrc<'a> { rpc: &'a mut Rpc<()>, path: &'a str, len: u64, cache: Vec<(u64, Vec<u8>, u64)>, tick: u64 }
impl Source for UsbSrc<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let mut done = 0;
        while done < buf.len() {
            let pos = off + done as u64;
            if pos >= self.len { break; }
            let b = pos / BLOCK;
            self.tick += 1;
            let i = match self.cache.iter().position(|c| c.0 == b) {
                Some(i) => i,
                None => {
                    let start = b * BLOCK;
                    let want = BLOCK.min(self.len - start) as u32;
                    let (_, d) = self.rpc.call(Op::ReadAt { path: self.path.into(), off: start, len: want }).map_err(|_| ())?;
                    if d.is_empty() { break; }
                    if self.cache.len() >= BLOCKS { let k = (0..self.cache.len()).min_by_key(|&k| self.cache[k].2).unwrap(); self.cache.swap_remove(k); }
                    self.cache.push((b, d, self.tick));
                    self.cache.len() - 1
                }
            };
            self.cache[i].2 = self.tick;
            let c = &self.cache[i];
            let o = (pos - c.0 * BLOCK) as usize;
            if o >= c.1.len() { break; }
            let n = (c.1.len() - o).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&c.1[o..o + n]);
            done += n;
        }
        Ok(done)
    }
}

/// C3.188: arquivo do sistema aos pedaços (`lseek` + `read`), com o mesmo cache de blocos: qualquer tamanho, sem passar
/// inteiro pela RAM (a C3.187 lia o arquivo todo e por isso tinha o teto de 160 MB).
struct KernelSrc<'a> { rpc: &'a mut Rpc<()>, fd: u64, len: u64, cache: Vec<(u64, Vec<u8>, u64)>, tick: u64, alive_at: u64 }
impl Source for KernelSrc<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let now = sys::time_ms();
        if now.saturating_sub(self.alive_at) >= 50 { self.alive_at = now; self.rpc.keepalive(); }
        let mut done = 0;
        while done < buf.len() {
            let pos = off + done as u64;
            if pos >= self.len { break; }
            let b = pos / BLOCK;
            self.tick += 1;
            let i = match self.cache.iter().position(|c| c.0 == b) {
                Some(i) => i,
                None => {
                    let start = b * BLOCK;
                    let want = BLOCK.min(self.len - start) as usize;
                    if sys::lseek(self.fd, start as i64, 0) < 0 { return Err(()); }
                    let mut v = if self.cache.len() >= BLOCKS { let k = (0..self.cache.len()).min_by_key(|&k| self.cache[k].2).unwrap(); let mut v = self.cache.swap_remove(k).1; v.clear(); v } else { Vec::new() };
                    v.resize(want, 0);
                    let mut got = 0;
                    while got < want { let n = sys::read(self.fd, &mut v[got..]); if n <= 0 { break; } got += n as usize; }
                    v.truncate(got);
                    if got == 0 { break; }
                    self.cache.push((b, v, self.tick));
                    self.cache.len() - 1
                }
            };
            self.cache[i].2 = self.tick;
            let c = &self.cache[i];
            let o = (pos - c.0 * BLOCK) as usize;
            if o >= c.1.len() { break; }
            let n = (c.1.len() - o).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&c.1[o..o + n]);
            done += n;
        }
        Ok(done)
    }
}

/// Roda `f` sobre o arquivo, aos pedaços: pendrive pela interface, arquivo do sistema com `lseek`.
fn with_file<T>(rpc: &mut Rpc<()>, path: &str, size: u64, f: impl FnOnce(&mut dyn Source) -> T) -> Option<T> {
    if fp::is_usb_path(path) {
        if !rpc.ok() { return None; }
        let len = if size > 0 { size } else { fp::decode_stat(&rpc.call(Op::Stat(path.into())).ok()?.1)?.1 };
        return Some(f(&mut UsbSrc { rpc, path, len, cache: Vec::new(), tick: 0 }));
    }
    let len = if size > 0 { size } else { sys::stat(path).ok()?.1 };
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let r = f(&mut KernelSrc { rpc, fd: fd as u64, len, cache: Vec::new(), tick: 0, alive_at: sys::time_ms() });
    sys::close(fd as u64);
    Some(r)
}

/// Duração, tamanho e codec só pelo cabeçalho (o mesmo que a interface fazia).
fn probe(s: &mut dyn Source) -> Option<(f32, u32, u32, &'static str)> {
    if let Some(m) = mp3core::mkv::probe(s) {
        let t = m.video()?;
        let codec = match t.codec.as_str() { "V_VP8" => "VP8", "V_VP9" => "VP9", "V_AV1" => "AV1", "V_MPEG4/ISO/AVC" => "H.264", "V_MPEGH/ISO/HEVC" => "HEVC", _ => "?" };
        // C27.6: a duração já vem em nanossegundos (multiplicar pela escala outra vez dava filmes de anos)
        let secs = (m.duration as f64 / 1e9) as f32;
        return Some((secs, t.width, t.height, codec));
    }
    let t = mp3core::mp4::open_video(s)?;
    let secs = t.duration as f32 / t.timescale.max(1) as f32;
    Some((secs, t.width, t.height, if !t.hevc.is_empty() { "HEVC" } else if t.is_av1 { "AV1" } else { "H.264" }))
}

/// Capa: um quadro perto de 10% do vídeo, preenchendo `POSTER_W`×`POSTER_H` (corta as sobras do meio para fora).
fn poster(s: &mut dyn Source) -> Option<(usize, usize, Vec<u32>)> {
    let (meta, mut st) = mv::open(s)?;
    let (_, live) = fer_rt::rt::heap_stats();
    let free = (fer_rt::rt::heap_size() as u64).saturating_sub(live as u64);
    if mv::mem_estimate(&meta) + (64 << 20) > free { return None; }
    st.set_fast(true);
    // C27.6: o quadro-chave antes do ponto, não o quadro exato: num filme eram até 250 quadros decodificados (dezenas de
    // segundos de processador cheio por capa, a tela dividindo o núcleo com isso)
    if meta.secs > 4.0 { st.seek_key(meta.secs * 0.1); }
    let (_, f) = st.next_frame(s)?;
    let (pw, ph) = (fer_core::shell::POSTER_W, fer_core::shell::POSTER_H);
    let (fw, fh) = (f.width.max(1) as f32, f.height.max(1) as f32);
    let k = (pw as f32 / fw).max(ph as f32 / fh);
    let (w, h) = ((libm_ceil(fw * k) as usize).max(pw), (libm_ceil(fh * k) as usize).max(ph));
    let mut rgb = Vec::new();
    mv::to_rgb(&f, w, h, &mut rgb);
    let (ox, oy) = ((w - pw) / 2, (h - ph) / 2);
    let mut out = Vec::with_capacity(pw * ph);
    for y in 0..ph { out.extend_from_slice(&rgb[(oy + y) * w + ox..(oy + y) * w + ox + pw]); }
    Some((pw, ph, out))
}
fn libm_ceil(x: f32) -> f32 { let t = x as i64 as f32; if t < x { t + 1.0 } else { t } }

/// A varredura: um passo por volta, com folga, só com a biblioteca à vista.
struct Lib { queue: Vec<(String, u8)>, files: Vec<(String, u64)>, found: Vec<String>, dirs: usize, active: bool, next_at: u64 }
impl Lib {
    fn service(&mut self, app: &mut VidsApp, rpc: &mut Rpc<()>, drives: &[String]) {
        let s = &mut app.shell;
        if s.vids_wants_scan() {
            self.queue.clear();
            self.files.clear();
            self.found.clear();
            self.dirs = 0;
            for d in ["/downloads", "/videos"] { self.queue.push((d.into(), 0)); }
            if rpc.ok() { for v in drives { self.queue.push((format!("/usb/{v}"), 0)); } }
            self.active = true;
            s.vids_scan_started();
            println!("[videos] varrendo {} pastas de inicio", self.queue.len());
        }
        let now = sys::time_ms();
        if now < self.next_at { return; }
        if self.active {
            if let Some((path, size)) = self.files.pop() {
                if let Some(Some((secs, width, height, codec))) = with_file(rpc, &path, size, |src| probe(src)) {
                    app.shell.vids_add(VidMeta { path: path.clone(), size, secs, width, height, codec: codec.into() });
                    self.found.push(path);
                }
            } else if let Some((dir, depth)) = self.queue.pop() {
                self.dirs += 1;
                if self.dirs > MAX_DIRS { self.queue.clear(); }
                else if let Ok(list) = list_any(rpc, &dir) {
                    let mut subs = Vec::new();
                    for e in list {
                        if e.dir { if depth < MAX_DEPTH && !e.name.starts_with('.') { subs.push((join(&dir, &e.name), depth + 1)); } }
                        else if fer_core::shell::is_video_name(&e.name) { self.files.push((join(&dir, &e.name), e.size)); }
                    }
                    for x in subs.into_iter().rev() { self.queue.push(x); }
                }
            } else {
                self.active = false;
                app.shell.vids_keep_only(&self.found);
                app.shell.vids_scan_done();
                println!("[videos] {} encontrados", self.found.len());
            }
        } else if let Some(path) = app.shell.vids_poster_request() {
            let r = with_file(rpc, &path, 0, |src| poster(src)).flatten();
            match r { Some((w, h, px)) => app.shell.vids_poster(&path, w, h, Some(px)), None => app.shell.vids_poster(&path, 0, 0, None) }
        } else { return; }
        self.next_at = sys::time_ms() + PACE * sys::time_ms().saturating_sub(now);
    }
}

fn drives(rpc: &mut Rpc<()>) -> Vec<String> {
    match rpc.call(Op::Drives) { Ok((_, d)) => String::from_utf8_lossy(&d).lines().filter(|l| !l.is_empty()).map(String::from).collect(), Err(_) => Vec::new() }
}

fn main() -> u8 {
    let (w, h, unix, mut surf, mut rpc) = match boot::<()>("videos", "Vídeos") { Ok(b) => b, Err(c) => return c };
    let mut app = VidsApp::new(w, h);
    let (mut unix0, mut mono0) = (unix, sys::time_ms());
    app.set_time(unix0);
    if let Some(b) = read_file(CFG, 256 * 1024) { app.shell.vids_load_cfg(&String::from_utf8_lossy(&b)); }
    let mut drv = if rpc.ok() { drives(&mut rpc) } else { Vec::new() };
    let mut lib = Lib { queue: Vec::new(), files: Vec::new(), found: Vec::new(), dirs: 0, active: false, next_at: 0 };
    let (mut visible, mut force, mut last) = (true, true, sys::time_ms());
    let mut last_frame = 0u64;
    prio(true);
    let mut buf = [0u8; 72];
    loop {
        let mut got = 0;
        let mut inbox = core::mem::take(&mut rpc.stash);
        while got < 64 && sys::recv_nowait(&mut buf) >= 0 { got += 1; inbox.push(buf); }
        for m in inbox {
            let (from, k, p) = parts(&m);
            if from != parent() { continue; }
            match ToApp::decode(k, p) {
                Some(ToApp::Config { w, h, unix, .. }) => {
                    app.resize((w as usize).min(surf.side), (h as usize).min(surf.side));
                    unix0 = unix; mono0 = sys::time_ms();
                    force = true;
                }
                Some(ToApp::Pointer { x, y, down }) => app.pointer(x as f32, y as f32, down),
                Some(ToApp::Key(key)) => app.key(key),
                Some(ToApp::CloseStep) => app.close_step(),
                Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                Some(ToApp::Visible(v)) => { visible = v; if v { force = true; } prio(v); }
                Some(ToApp::FsDone(s)) => rpc.on_done(s),
                Some(ToApp::DrivesChanged) => { if rpc.ok() { drv = drives(&mut rpc); } }
                Some(ToApp::Event { code: fer_core::webproto::EV_STYLE, arg }) => { app.shell.set_style(arg as u8); force = true; println!("[videos] estilo: {}", fer_core::theme::key(arg as u8)); } // C32
                Some(ToApp::Event { code, arg }) => {
                    // o que aconteceu no player da interface, com o vídeo que ela está tocando
                    let cur = rpc.call(Op::Ctl { code: fp::CTL_VIDS_CURRENT, a0: 0, a1: 0, data: Vec::new() }).ok()
                        .map(|(_, d)| String::from_utf8_lossy(&d).into_owned()).filter(|p| fp::path_ok(p));
                    app.event(code, arg, cur);
                }
                None => {}
            }
        }
        let now = sys::time_ms();
        let dt = now.saturating_sub(last) as f32 / 1000.0;
        last = now;
        app.set_time(unix0 + now.saturating_sub(mono0) / 1000);
        app.update(dt.min(0.1));
        for op in app.take_ctl() { rpc.submit(op, ()); }
        if let Some(t) = app.shell.take_vids_cfg() { write_file(CFG, t.as_bytes()); }
        // com o player da interface à vista, nada de varrer nem fazer capas (o vídeo precisa do processador)
        if visible && !rpc.busy() { lib.service(&mut app, &mut rpc, &drv); }
        rpc.pump(sys::time_ms());
        rpc.done.clear();
        for m in app.take_out() { to_parent(&m); }
        if visible && (force || (app.needs_redraw() && sys::time_ms().saturating_sub(last_frame) >= FRAME_MS)) {
            last_frame = sys::time_ms();
            let (cv, b) = app.render();
            surf.present(cv, b, force);
            force = false;
        }
        // C3.190: escondido e sem trabalho = PAUSADO: fica parado no kernel esperando a proxima mensagem (zero processador,
        // sem acordar a cada 50 ms). `Visible(true)` da interface acorda na hora; um pedido respondido tambem.
        if !visible && !rpc.busy() && rpc.stash.is_empty() {
            let mut m = [0u8; 72];
            if sys::recv(&mut m) >= 0 { rpc.stash.push(m); }
            continue;
        }
        sys::sleep_ms(if app.busy() || rpc.busy() { 1 } else if got > 0 { 2 } else if lib.active { 4 } else { 8 });
    }
}
