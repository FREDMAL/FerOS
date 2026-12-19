//! Biblioteca do app **Vídeos** (lado da GUI): varre `/videos`, `/downloads` e os pendrives atrás de vídeos, lê de
//! cada um a duração, a resolução e o codec (só o cabeçalho; pendrive aos pedaços), faz as capas com um quadro do
//! próprio vídeo (perto de 10% da duração) e guarda favoritos/vistos em `/config/videos.cfg`.
//! Anda um passo por volta do laço, com folga (a tela não trava) e nunca com um vídeo tocando.
use crate::usb::{self, Usb};
use crate::video::UsbCached;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use mp3core::video as mv;
use mp3core::{Mem, Source};
use fer_core::shell::{Shell, VidMeta};
use fer_core::fmath::F32Ext;
use fer_rt::sys;

const CFG: &str = fer_rt::paths::VIDEOS_LIB;
const MAX_DEPTH: u8 = 6;
const MAX_DIRS: usize = 400;
/// Depois de cada passo espera `PACE`× o tempo que ele levou.
const PACE: u64 = 2;

pub struct VidLib { queue: Vec<(String, u8)>, files: Vec<(String, u64)>, found: Vec<String>, dirs: usize, active: bool, next_at: u64, cfg_loaded: bool }

fn join(dir: &str, name: &str) -> String { if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") } }

/// Roda `f` sobre o arquivo: pendrive e disco do sistema aos pedaços (cache de blocos).
fn with_file<T>(usb: &mut Usb, path: &str, size: u64, f: impl FnOnce(&mut dyn Source) -> T) -> Option<T> {
    if usb::is_usb_path(path) {
        let len = if size > 0 { size } else { usb.u_stat(path).ok()?.1 };
        let (mut cache, mut tick) = (Vec::new(), 0u64);
        return Some(f(&mut UsbCached { usb, path, len, cache: &mut cache, tick: &mut tick }));
    }
    let _ = size;
    if let Some(v) = crate::shared::get(path) { return Some(f(&mut Mem(&v[..]))); }
    // C22.5: só os pedaços que o cabeçalho/a capa pedem (antes: o vídeo inteiro para a RAM, duas vezes por arquivo)
    let mut k = crate::kfile::KFile::open(path)?;
    Some(f(&mut k))
}

/// Duração, tamanho e codec só pelo cabeçalho (sem montar o índice inteiro de um filme de horas).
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
    let (w, h) = (((fw * k).ceil() as usize).max(pw), ((fh * k).ceil() as usize).max(ph));
    let mut rgb = Vec::new();
    mv::to_rgb(&f, w, h, &mut rgb);
    let (ox, oy) = ((w - pw) / 2, (h - ph) / 2);
    let mut out = Vec::with_capacity(pw * ph);
    for y in 0..ph { out.extend_from_slice(&rgb[(oy + y) * w + ox..(oy + y) * w + ox + pw]); }
    Some((pw, ph, out))
}

impl VidLib {
    pub fn new() -> VidLib { VidLib { queue: Vec::new(), files: Vec::new(), found: Vec::new(), dirs: 0, active: false, next_at: 0, cfg_loaded: false } }

    /// Um passo (só chame sem tarefa de USB em andamento). `usb_ok` = driver USB fora da quarentena.
    pub fn service(&mut self, shell: &mut Shell, usb: &mut Usb, usb_ok: bool) {
        if !self.cfg_loaded {
            self.cfg_loaded = true;
            if let Some((b, _)) = crate::read_file(CFG, 256 * 1024) { shell.vids_load_cfg(&String::from_utf8_lossy(&b)); }
        }
        if let Some(t) = shell.take_vids_cfg() { crate::touch::save_text(CFG, &t); }
        if shell.vids_wants_scan() {
            self.queue.clear();
            self.files.clear();
            self.found.clear();
            self.dirs = 0;
            for d in ["/downloads", "/videos"] { self.queue.push((d.into(), 0)); }
            if usb_ok { for v in usb.volume_names() { self.queue.push((format!("/usb/{v}"), 0)); } }
            self.active = true;
            shell.vids_scan_started();
            fer_rt::println!("[fer] videos: varrendo {} pastas de início", self.queue.len());
        }
        if shell.vids_playing() { return; }
        let now = sys::time_ms();
        if now < self.next_at { return; }
        if self.active {
            if let Some((path, size)) = self.files.pop() {
                if usb::is_usb_path(&path) && !usb_ok { return; }
                if let Some(Some((secs, width, height, codec))) = with_file(usb, &path, size, |s| probe(s)) {
                    shell.vids_add(VidMeta { path: path.clone(), size, secs, width, height, codec: codec.into() });
                    self.found.push(path);
                }
            } else if let Some((dir, depth)) = self.queue.pop() {
                self.dirs += 1;
                if self.dirs > MAX_DIRS { self.queue.clear(); }
                else if let Ok(list) = crate::list_any(usb, &dir) {
                    let mut subs = Vec::new();
                    for e in list {
                        if e.dir { if depth < MAX_DEPTH && !e.name.starts_with('.') { subs.push((join(&dir, &e.name), depth + 1)); } }
                        else if fer_core::shell::is_video_name(&e.name) { self.files.push((join(&dir, &e.name), e.size)); }
                    }
                    for s in subs.into_iter().rev() { self.queue.push(s); }
                }
            } else {
                self.active = false;
                shell.vids_keep_only(&self.found);
                shell.vids_scan_done();
                fer_rt::println!("[fer] videos: {} encontrados", self.found.len());
            }
        } else if let Some(path) = shell.vids_poster_request() {
            if usb::is_usb_path(&path) && !usb_ok { shell.vids_poster(&path, 0, 0, None); return; }
            let r = with_file(usb, &path, 0, |s| poster(s)).flatten();
            match r { Some((w, h, px)) => shell.vids_poster(&path, w, h, Some(px)), None => shell.vids_poster(&path, 0, 0, None) }
        } else { return; }
        self.next_at = sys::time_ms() + PACE * sys::time_ms().saturating_sub(now);
    }
}
