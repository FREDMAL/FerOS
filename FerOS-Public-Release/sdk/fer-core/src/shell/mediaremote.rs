//! **Imagens e Vídeos em processo próprio, lado da interface** (C3.187). Como o navegador (C3.184) e o Arquivos
//! (C3.185): a janela continua sendo da interface e o corpo mostra o quadro do processo.
//!
//! * **Imagens** (`photos-app.fer`): o processo lê e decodifica o JPEG/PNG (as pastas do sistema sozinho, os pendrives
//!   pela caixa de correio). Abrir uma imagem guarda o caminho e as irmãs aqui; o processo pede (`CTL_PHOTO_ARGS`).
//!   "Papel de parede" chega em pedaços (`CTL_WALL_CHUNK`/`CTL_WALL_DONE`) já no tamanho da tela.
//! * **Vídeos** (`vids-app.fer`): a biblioteca inteira (varrer pastas e pendrives, ler duração e resolução, fazer as
//!   capas com um quadro do vídeo, favoritos e vistos) roda no processo. **O player continua na interface**: o som e a
//!   tela são dela e quem decodifica já é o FerMedia. Tocar um vídeo é `CTL_PLAY`; anterior/próximo e a estrela do player
//!   viram `EV_VIDS_STEP`/`EV_VIDS_FAV` para o processo, que decide.
use super::*;
use super::webremote::{draw_app, AppRemote};
use crate::filesproto as fp;
use crate::webproto::{self as wp, FromApp, ToApp};

/// Os apps de mídia que podem rodar num processo próprio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteApp { Photos, Videos }

/// Teto do papel de parede em pedaços (bytes): 8192×8192 pixels.
const WALL_MAX: usize = 8192 * 8192 * 4;

impl Shell {
    fn remote_mut(&mut self, a: RemoteApp) -> &mut AppRemote { match a { RemoteApp::Photos => &mut self.photos.remote, RemoteApp::Videos => &mut self.vids.remote } }
    fn remote_ref(&self, a: RemoteApp) -> &AppRemote { match a { RemoteApp::Photos => &self.photos.remote, RemoteApp::Videos => &self.vids.remote } }
    fn remote_window(a: RemoteApp) -> AppId { match a { RemoteApp::Photos => AppId::Gallery, RemoteApp::Videos => AppId::Videos } }

    // ───────────── para a GUI ─────────────
    /// O app separado está ligado (desligado = o de dentro da interface, o de sempre).
    pub fn remote_set_available(&mut self, a: RemoteApp, on: bool) { self.remote_mut(a).on = on; self.dirty = true; }
    pub fn remote_on(&self, a: RemoteApp) -> bool { self.remote_ref(a).on }
    pub fn take_remote_launch(&mut self, a: RemoteApp) -> bool { self.remote_mut(a).take_launch() }
    pub fn remote_started(&mut self, a: RemoteApp, pid: u32) { let t = self.time; self.remote_mut(a).started(pid, t); self.dirty = true; }
    pub fn remote_failed(&mut self, a: RemoteApp, why: String) { self.remote_mut(a).failed(why); self.dirty = true; }
    pub fn remote_pid(&self, a: RemoteApp) -> Option<u32> { self.remote_ref(a).pid }
    pub fn take_remote_messages(&mut self, a: RemoteApp) -> Vec<(u16, Vec<u8>)> { self.remote_mut(a).take_messages() }
    pub fn take_remote_kill(&mut self, a: RemoteApp) -> Option<u32> { self.remote_mut(a).take_kill() }
    pub fn remote_frame(&mut self, a: RemoteApp, w: usize, h: usize, stride: usize, y0: usize, y1: usize, src: &[u32]) {
        let t = self.time;
        if self.remote_mut(a).put_frame(t, w, h, stride, y0, y1, src) { self.dirty = true; }
    }
    pub fn remote_event(&mut self, a: RemoteApp, m: FromApp) {
        match m {
            FromApp::Pong(_) => { let t = self.time; if self.remote_mut(a).pong(t) { self.dirty = true; } }
            FromApp::Keyboard(on) => { if on { self.osk_auto(); } else { self.osk_set(false); } self.dirty = true; }
            FromApp::CloseWindow => {
                let app = Self::remote_window(a);
                if let Some(id) = self.win.wins.iter().find(|w| w.app == app && !w.closing).map(|w| w.id) { self.win_close(id); }
            }
            FromApp::Frame { .. } | FromApp::FsCall(_) | FromApp::OpenMedia(_) => {}
        }
    }
    pub fn remote_fs_done(&mut self, a: RemoteApp, seq: u32) { self.remote_mut(a).push(ToApp::FsDone(seq)); }
    /// Sem o módulo nem o pacote: a janela aberta passa a ser o app de dentro da interface.
    pub fn remote_reopen_inside(&mut self, a: RemoteApp) {
        self.remote_mut(a).state = super::webremote::RemoteState::Off;
        if a == RemoteApp::Photos {
            // (chamado depois de desligar o app separado: `photos_open` volta a decodificar aqui)
            if let Some((p, sib)) = self.photos.pending.take() { let r = Rect::new(0.0, 0.0, 10.0, 10.0); self.photos_open(&p, sib, r); }
        }
        if a == RemoteApp::Videos { self.vids.scanned_once = false; }
        self.dirty = true;
    }
    /// Pedido de controle do app separado (`filesproto::CTL_*`). Devolve o resultado e os dados da resposta.
    pub fn remote_ctl(&mut self, a: RemoteApp, code: u32, a0: u64, a1: u64, data: &[u8]) -> (i64, Vec<u8>) {
        let text = || core::str::from_utf8(data).ok().map(String::from);
        match (a, code) {
            (RemoteApp::Photos, fp::CTL_PHOTO_ARGS) => match self.photos.pending.take() {
                Some((p, sib)) => { let mut t = p; for s in sib { t.push('\n'); t.push_str(&s); } (0, t.into_bytes()) }
                None => (0, Vec::new()),
            },
            (RemoteApp::Photos, fp::CTL_WALL_CHUNK) => {
                let b = &mut self.photos.wall_buf;
                if a0 as usize != b.len() || b.len() + data.len() > WALL_MAX { b.clear(); return (-fp::EINVAL, Vec::new()); }
                b.extend_from_slice(data);
                (0, Vec::new())
            }
            (RemoteApp::Photos, fp::CTL_WALL_DONE) => {
                let b = core::mem::take(&mut self.photos.wall_buf);
                let (w, h) = (a0 as usize, a1 as usize);
                if w == 0 || h == 0 || w > 8192 || h > 8192 || b.len() != w * h * 4 { return (-fp::EINVAL, Vec::new()); }
                let mut c = Canvas::new(w, h);
                for (p, q) in c.px.iter_mut().zip(b.chunks_exact(4)) { *p = 0xFF00_0000 | u32::from_le_bytes([q[0], q[1], q[2], q[3]]); }
                self.set_wallpaper_image(c);
                self.say("Papel de parede trocado".into());
                (0, Vec::new())
            }
            (RemoteApp::Videos, fp::CTL_PLAY) => {
                let Some(p) = text().filter(|p| fp::path_ok(p)) else { return (-fp::EINVAL, Vec::new()) };
                self.vids_play_ex(&p, a0 != 0);
                (0, Vec::new())
            }
            (RemoteApp::Videos, fp::CTL_VIDS_CURRENT) => (0, self.vids.cur.clone().unwrap_or_default().into_bytes()),
            (RemoteApp::Videos, fp::CTL_VIDS_FAVS) => {
                // espelho dos favoritos (a estrela do player mostra o certo); quem grava o videos.cfg é o processo
                let Some(t) = text() else { return (-fp::EINVAL, Vec::new()) };
                self.vids.favs = t.lines().filter(|l| fp::path_ok(l)).take(4096).map(String::from).collect();
                self.dirty = true;
                (0, Vec::new())
            }
            (RemoteApp::Videos, fp::CTL_CLIP) => {
                let Some(t) = text() else { return (-fp::EINVAL, Vec::new()) };
                self.files_clip_from_app(t.lines().map(String::from).collect());
                (0, Vec::new())
            }
            (RemoteApp::Videos, fp::CTL_VIDS_DELETE) => {
                let Some(t) = text() else { return (-fp::EINVAL, Vec::new()) };
                (if self.files_delete_paths(t.lines().map(String::from).collect()) { 0 } else { -fp::EBUSY }, Vec::new())
            }
            (RemoteApp::Videos, fp::CTL_MUTE) => { self.vids_mute_toggle(); (0, Vec::new()) }
            _ => (-fp::EINVAL, Vec::new()),
        }
    }

    // ───────────── por dentro ─────────────
    pub(super) fn photos_remote(&self) -> bool { self.photos.remote.on && !self.app_mode }
    pub(super) fn vids_remote(&self) -> bool { self.vids.remote.on && !self.app_mode }
    /// A biblioteca do Vídeos é do processo (o player não: ele é sempre da interface).
    pub(super) fn vids_lib_remote(&self) -> bool { self.vids_remote() && !self.vids.player }
    /// A cada quadro: lança/encerra os processos de Imagens e Vídeos conforme as janelas, tamanho, visibilidade e pulso.
    pub(super) fn media_remote_tick(&mut self) {
        let (w, h, u, now) = (self.w, self.h, self.u, self.time);
        let unix = self.browser.epoch_ms / 1000;
        if self.photos_remote() {
            let open = self.win.wins.iter().any(|x| x.app == AppId::Gallery && !x.closing);
            let fg = self.photos_active();
            if self.photos.remote.tick(open, fg, now, (w, h, u), unix) { self.dirty = true; }
        }
        if self.vids_remote() {
            let open = self.win.wins.iter().any(|x| x.app == AppId::Videos && !x.closing);
            // tocando, o quadro da biblioteca não aparece: o processo descansa
            let fg = self.vids_active() && !self.vids.player;
            if self.vids.remote.tick(open, fg, now, (w, h, u), unix) { self.dirty = true; }
        }
    }
    pub(super) fn remote_pointer(&mut self, a: RemoteApp, x: f32, y: f32, down: bool, tap: bool) {
        if self.remote_mut(a).pointer(x, y, down, tap) {
            self.say(match a { RemoteApp::Photos => "Abrindo o Imagens de novo…", RemoteApp::Videos => "Abrindo o Vídeos de novo…" }.into());
        }
        self.dirty = true;
    }
    pub(super) fn remote_key(&mut self, a: RemoteApp, k: Key) { self.remote_mut(a).key(k); }
    /// O app Imagens separado tem uma imagem nova para abrir.
    pub(super) fn photos_open_remote(&mut self, path: &str, siblings: Vec<String>, from: Rect) {
        self.photos.pending = Some((path.into(), siblings));
        self.photos.path = path.into();
        self.win_open(AppId::Gallery, from);
        self.photos.remote.push(ToApp::Event { code: wp::EV_OPEN_PENDING, arg: 0 });
        self.dirty = true;
    }
}

pub(super) fn draw_photos(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, r: &AppRemote) { draw_app(cv, fonts, u, body, r, "o app Imagens", "uma imagem"); }
pub(super) fn draw_vids(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, r: &AppRemote) { draw_app(cv, fonts, u, body, r, "o app Vídeos", "um arquivo"); }
