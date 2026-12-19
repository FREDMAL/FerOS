//! **Vídeos em processo próprio, lado do app** (C3.187). O processo `vids-app.fer` cria um [`VidsApp`]: um shell sem
//! papel de parede, sem tela de bloqueio e sem bloqueio por inatividade, com a janela do Vídeos (a biblioteca) em tela
//! cheia. Ele varre as pastas e os pendrives, lê duração/resolução de cada arquivo, faz as capas com um quadro do vídeo
//! e guarda favoritos e vistos (`/config/videos.cfg`).
//!
//! O player é da interface: tocar vira pedido (`take_ctl`, `CTL_PLAY`), e o que acontece no player dela (anterior,
//! próximo, estrela, um vídeo aberto pelo Arquivos) chega como acontecimento (`event`) com o vídeo atual.
use super::*;
use crate::webproto::{self as wp, FromApp};

pub struct VidsApp {
    pub shell: Shell,
    down: bool,
    out: Vec<FromApp>,
}

impl VidsApp {
    pub fn new(w: usize, h: usize) -> VidsApp {
        let mut s = Shell::for_app(w, h);
        s.screen = Screen::Home;
        s.lock.snap(1.0);
        s.enter_t = 2.0;
        let mut a = VidsApp { shell: s, down: false, out: Vec::new() };
        a.open_window();
        a
    }
    fn open_window(&mut self) {
        let s = &mut self.shell;
        s.win_open(AppId::Videos, Rect::new(0.0, 0.0, s.w as f32, s.h as f32));
        for w in &mut s.win.wins { if w.app == AppId::Videos { w.t.snap(1.0); } }
        s.win.pane.snap(1.0);
        s.sfx.clear();
        s.dirty = true;
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        if (self.shell.w, self.shell.h) == (w, h) { return; }
        self.shell.set_resolution(w, h);
        self.down = false;
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Videos && !x.closing) { self.open_window(); }
        for x in &mut self.shell.win.wins { if x.app == AppId::Videos { x.t.snap(1.0); } }
    }
    pub fn set_time(&mut self, unix: u64) { self.shell.set_unix_time(unix); }
    pub fn pointer(&mut self, x: f32, y: f32, down: bool) {
        match (self.down, down) {
            (false, true) => self.shell.pointer_down(x, y),
            (true, true) => self.shell.pointer_move(x, y),
            (true, false) => self.shell.pointer_up(x, y),
            (false, false) => {}
        }
        self.down = down;
    }
    pub fn key(&mut self, k: Key) { if k != Key::Escape || self.shell.vids.pick.multi { self.shell.key(k); } }
    pub fn close_step(&mut self) { self.out.push(FromApp::CloseWindow); }
    /// Um acontecimento do player da interface (`EV_*`) e o vídeo que ela está tocando.
    pub fn event(&mut self, code: u8, arg: i8, current: Option<String>) {
        let s = &mut self.shell;
        match code {
            wp::EV_VIDS_STEP => { if current.is_some() { s.vids.cur = current; } s.vids_step(arg.signum() as i32); }
            wp::EV_VIDS_FAV => { if let Some(p) = current { s.vids_toggle_fav(&p); } }
            wp::EV_VIDS_RESCAN => s.vids.scan_req = true, // C27.5
            wp::EV_VIDS_PLAYED => { if let Some(p) = current { s.vids_note_played(&p); } }
            _ => {}
        }
        s.dirty = true;
    }
    pub fn update(&mut self, dt: f32) {
        self.shell.update(dt);
        self.shell.sfx.clear();
        if let Some(on) = self.shell.app_osk.take() { self.out.push(FromApp::Keyboard(on)); }
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Videos && !x.closing) { self.open_window(); }
    }
    pub fn take_out(&mut self) -> Vec<FromApp> { core::mem::take(&mut self.out) }
    /// Pedidos para a interface: tocar, mudo e a lista de favoritos.
    pub fn take_ctl(&mut self) -> Vec<crate::filesproto::Op> { core::mem::take(&mut self.shell.vids.out) }
    pub fn needs_redraw(&self) -> bool { self.shell.needs_redraw() }
    pub fn busy(&self) -> bool { self.shell.is_animating() || self.down }
    pub fn render(&mut self) -> (&Canvas, Rect) {
        let b = win::body_rect(self.shell.w as f32, self.shell.h as f32, self.shell.u);
        (self.shell.render(), b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::mediaremote::RemoteApp;
    use super::super::vids::VHit;
    use crate::filesproto::{self as fp, Op};
    use crate::webproto::ToApp;

    fn meta(p: &str) -> VidMeta { VidMeta { path: p.into(), size: 1, secs: 90.0, width: 1920, height: 1080, codec: "H.264".into() } }
    fn ctl(host: &mut Shell, op: Op) -> (i64, Vec<u8>) {
        let mut mb = alloc::vec![0u8; fp::MIN];
        fp::write_request(&mut mb, 1, &op).unwrap();
        let n = fp::request_bytes(mb.len(), &mb[..fp::HDR]);
        match fp::read_request(&mb[..n], 1).unwrap() { Op::Ctl { code, a0, a1, data } => host.remote_ctl(RemoteApp::Videos, code, a0, a1, &data), o => panic!("{o:?}") }
    }
    fn events(host: &mut Shell) -> Vec<(u8, i8)> {
        host.take_remote_messages(RemoteApp::Videos).into_iter().filter_map(|(k, p)| match ToApp::decode(k, &p) { Some(ToApp::Event { code, arg }) => Some((code, arg)), _ => None }).collect()
    }

    #[test]
    fn c3187_the_library_runs_in_the_process_and_the_player_stays_in_the_interface() {
        let mut host = Shell::new(1280, 800);
        host.remote_set_available(RemoteApp::Videos, true);
        host.set_unix_time(1_793_795_415);
        host.key(Key::Enter);
        for _ in 0..400 { host.update(1.0 / 60.0); }
        host.win_open(AppId::Videos, Rect::new(0.0, 0.0, 10.0, 10.0));
        for _ in 0..60 { host.update(1.0 / 60.0); }
        assert!(!host.vids_wants_scan(), "a interface não varre: o processo varre");
        assert!(host.take_remote_launch(RemoteApp::Videos));
        host.remote_started(RemoteApp::Videos, 12);
        // o processo: varre, acha dois vídeos, faz as capas
        let mut app = VidsApp::new(1280, 800);
        for _ in 0..5 { app.update(1.0 / 60.0); }
        assert!(app.shell.vids_wants_scan(), "o processo varre ao abrir");
        app.shell.vids_scan_started();
        app.shell.vids_add(meta("/videos/a.mp4"));
        app.shell.vids_add(meta("/videos/b.mp4"));
        app.shell.vids_scan_done();
        app.update(1.0 / 60.0);
        app.render();
        assert_eq!(app.shell.vids_poster_request().as_deref(), Some("/videos/a.mp4"), "as capas são feitas no processo");
        // tocar no cartão: vira pedido para a interface (o processo não toca nada)
        let c = app.shell.vids_hit_rect(VHit::Card(0)).expect("cartão");
        app.pointer(c.cx(), c.cy(), true); app.pointer(c.cx(), c.cy(), false);
        app.update(1.0 / 60.0);
        assert!(app.take_ctl().is_empty(), "C27.5: um toque só seleciona");
        app.pointer(c.cx(), c.cy(), true); app.pointer(c.cx(), c.cy(), false);
        app.update(1.0 / 60.0);
        let ops = app.take_ctl();
        assert!(matches!(&ops[..], [Op::Ctl { code: fp::CTL_PLAY, .. }]), "{ops:?}");
        assert!(app.shell.take_video_cmd().is_none() && !app.shell.vids.player, "o processo não abre o player");
        for op in ops { assert_eq!(ctl(&mut host, op).0, 0); }
        assert!(host.vids.player, "o player da interface abriu");
        assert!(matches!(host.take_video_cmd(), Some(crate::shell::VideoCmd::Open(p)) if p == "/videos/a.mp4"), "a interface toca (FerMedia)");
        assert!(events(&mut host).contains(&(wp::EV_VIDS_PLAYED, 0)));
        // próximo no player da interface: o processo decide e manda tocar o seguinte
        let (_, cur) = ctl(&mut host, Op::Ctl { code: fp::CTL_VIDS_CURRENT, a0: 0, a1: 0, data: Vec::new() });
        app.event(wp::EV_VIDS_STEP, 1, Some(String::from_utf8(cur).unwrap()));
        let ops = app.take_ctl();
        assert!(matches!(&ops[..], [Op::Ctl { code: fp::CTL_PLAY, data, .. }] if data == b"/videos/b.mp4"), "{ops:?}");
        for op in ops { ctl(&mut host, op); }
        assert_eq!(host.vids.cur.as_deref(), Some("/videos/b.mp4"));
        // estrela no processo: a lista volta para o espelho da interface
        app.event(wp::EV_VIDS_FAV, 0, Some("/videos/b.mp4".into()));
        for op in app.take_ctl() { ctl(&mut host, op); }
        assert_eq!(host.vids.favs, ["/videos/b.mp4"]);
        assert!(app.shell.take_vids_cfg().is_some_and(|t| t.contains("fav\t/videos/b.mp4")), "o processo grava o videos.cfg");
        assert!(host.take_vids_cfg().is_none(), "a interface não grava o videos.cfg");
        // a biblioteca fica escondida enquanto o player da interface está à vista
        host.update(1.0 / 60.0);
        assert!(host.take_remote_messages(RemoteApp::Videos).iter().any(|(k, p)| ToApp::decode(*k, p) == Some(ToApp::Visible(false))));
        // caminho estranho para tocar é recusado
        assert!(ctl(&mut host, Op::Ctl { code: fp::CTL_PLAY, a0: 0, a1: 0, data: b"../x.mp4".to_vec() }).0 < 0);
    }
    /// C27.5: segurar no Vídeos separado, copiar (chega ao Arquivos separado) e excluir (a interface apaga e ele varre).
    #[test]
    fn c275_copiar_e_excluir_do_processo_chegam_ao_arquivos_e_a_interface() {
        let mut host = Shell::new(1280, 800);
        host.remote_set_available(RemoteApp::Videos, true);
        host.set_files_app_available(true);
        let mut app = VidsApp::new(1280, 800);
        for p in ["/videos/a.mp4", "/usb/PEN/b.mp4"] { app.shell.vids_add(meta(p)); }
        app.shell.vids_scan_done();
        app.update(1.0 / 60.0);
        app.render();
        let c = app.shell.vids_hit_rect(VHit::Card(0)).expect("cartão");
        app.pointer(c.cx(), c.cy(), true);
        for _ in 0..40 { app.update(1.0 / 60.0); }
        app.pointer(c.cx(), c.cy(), false);
        app.render();
        app.key(Key::Escape); // fecha o menu; a seleção continua
        assert!(app.shell.vids.pick.multi);
        let body = win::body_rect(1280.0, 800.0, app.shell.u);
        let bar = super::super::vids::sel::sel_bar(&super::super::vids::lay(body, app.shell.u), app.shell.u);
        for r in [bar[1].0, bar[2].0] { app.pointer(r.cx(), r.cy(), true); app.pointer(r.cx(), r.cy(), false); app.render(); } // tudo, copiar
        let ops = app.take_ctl();
        assert!(matches!(&ops[..], [Op::Ctl { code: fp::CTL_CLIP, .. }]), "{ops:?}");
        for op in ops { assert_eq!(ctl(&mut host, op).0, 0); }
        let text = host.files_take_clip();
        assert_eq!(text, "/videos/a.mp4\n/usb/PEN/b.mp4");
        assert!(host.files_take_clip().is_empty(), "uma vez só");
        let mut files = super::super::filesapp::FilesApp::new(1280, 800);
        files.clip_in(&text);
        assert_eq!(files.shell.files_clip_names().unwrap(), (alloc::vec!["/videos/a.mp4".into(), "/usb/PEN/b.mp4".into()], false));
        // excluir: caminhos estranhos não passam
        assert!(ctl(&mut host, Op::Ctl { code: fp::CTL_VIDS_DELETE, a0: 0, a1: 0, data: b"../x".to_vec() }).0 < 0 && !host.fs_busy());
        assert_eq!(ctl(&mut host, Op::Ctl { code: fp::CTL_VIDS_DELETE, a0: 0, a1: 0, data: b"/videos/a.mp4".to_vec() }).0, 0);
        assert!(host.fs_busy());
        assert!(ctl(&mut host, Op::Ctl { code: fp::CTL_VIDS_DELETE, a0: 0, a1: 0, data: b"/videos/a.mp4".to_vec() }).0 < 0, "uma de cada vez");
        app.shell.vids.scan_req = false;
        app.event(wp::EV_VIDS_RESCAN, 0, None);
        assert!(app.shell.vids_wants_scan());
    }
}
