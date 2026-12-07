//! **Arquivos em processo próprio, lado da interface** (C3.185). Igual ao navegador (C3.184): a janela "Arquivos"
//! continua sendo da interface (barra, X, animações, cartões, teclado de toque) e o corpo mostra o quadro que o processo
//! `files-app.fer` desenha. O toque e as teclas vão para ele.
//!
//! O processo lê, grava, copia e apaga nas pastas do sistema sozinho e faz as miniaturas. Os pendrives são da
//! interface (o driver USB mora aqui): a GUI atende os pedidos dele pela caixa de correio (`filesproto`). Abrir um
//! arquivo pede o app certo da interface (`files_remote_open`).
use super::*;
use crate::webproto::FromApp;

impl Shell {
    // ───────────── para a GUI ─────────────
    /// O Arquivos separado está ligado (desligado = o Arquivos de dentro da interface, o de sempre).
    pub fn set_files_app_available(&mut self, on: bool) { self.files.remote.on = on; self.dirty = true; }
    pub fn files_app_on(&self) -> bool { self.files.remote.on }
    /// A GUI deve lançar o processo do Arquivos agora? (consome o pedido)
    pub fn take_files_launch(&mut self) -> bool { self.files.remote.take_launch() }
    pub fn files_app_started(&mut self, pid: u32) { let t = self.time; self.files.remote.started(pid, t); self.dirty = true; }
    /// O processo não abriu, ou morreu. A janela mostra o motivo; um toque reabre.
    pub fn files_app_failed(&mut self, why: String) { self.files.remote.failed(why); self.dirty = true; }
    pub fn files_pid(&self) -> Option<u32> { self.files.remote.pid }
    pub fn take_files_messages(&mut self) -> Vec<(u16, Vec<u8>)> { self.files.remote.take_messages() }
    pub fn take_files_kill(&mut self) -> Option<u32> { self.files.remote.take_kill() }
    /// Quadro novo do processo (linhas `y0..y1` do corpo `w`×`h`, `stride` pixels por linha na superfície).
    pub fn files_frame(&mut self, w: usize, h: usize, stride: usize, y0: usize, y1: usize, src: &[u32]) {
        let t = self.time;
        if self.files.remote.put_frame(t, w, h, stride, y0, y1, src) { self.dirty = true; }
    }
    /// Uma mensagem do processo (`Frame` e `FsCall` a GUI trata, porque precisam da superfície).
    pub fn files_event(&mut self, m: FromApp) {
        match m {
            FromApp::Pong(_) => { let t = self.time; if self.files.remote.pong(t) { self.dirty = true; } }
            FromApp::Keyboard(on) => { if on { self.osk_auto(); } else { self.osk_set(false); } self.dirty = true; }
            FromApp::CloseWindow => {
                if let Some(id) = self.win.wins.iter().find(|w| w.app == AppId::Files && !w.closing).map(|w| w.id) { self.win_close(id); }
            }
            FromApp::Frame { .. } | FromApp::FsCall(_) | FromApp::OpenMedia(_) => {}
        }
    }
    /// A resposta ao pedido `seq` está na caixa de correio: avisa o processo.
    pub fn files_fs_done(&mut self, seq: u32) { self.files.remote.push(crate::webproto::ToApp::FsDone(seq)); }
    /// Pendrives montados agora (o que a GUI passou por `set_usb_drives`).
    pub fn usb_drives(&self) -> &[String] { &self.files.usb }
    /// O Arquivos separado pediu para abrir um arquivo: abre no app da interface, como o Arquivos de dentro abriria.
    pub fn files_remote_open(&mut self, path: &str, size: u64, siblings: Vec<String>) {
        if !crate::filesproto::path_ok(path) { return; }
        self.files_open_path(path, size, siblings);
        self.dirty = true;
    }
    /// O atalho "Configurações" da barra lateral do Arquivos separado.
    pub fn files_remote_settings(&mut self) {
        let u = self.u;
        let r = win::body_rect(self.w as f32, self.h as f32, u);
        self.win_open(AppId::Settings, Rect::new(10.0 * u, r.y + r.h - 92.0 * u, 140.0 * u, 46.0 * u));
    }

    /// Não há o Arquivos separado (nem módulo nem pacote): a janela aberta passa a ser o Arquivos de dentro.
    pub fn files_reopen_inside(&mut self) {
        self.files.remote.state = super::webremote::RemoteState::Off;
        if self.files_window_open() { self.files_on_open(); }
        self.dirty = true;
    }

    // ───────────── por dentro ─────────────
    /// O Arquivos separado cuida desta janela? (no próprio processo do Arquivos, nunca)
    pub(super) fn files_remote(&self) -> bool { self.files.remote.on && !self.app_mode }
    fn files_window_open(&self) -> bool { self.win.wins.iter().any(|w| w.app == AppId::Files && !w.closing) }
    /// A cada quadro: lança/encerra o processo conforme a janela, tamanho da tela, visibilidade e pulso.
    pub(super) fn files_tick(&mut self) {
        if !self.files_remote() { return; }
        let (open, fg, now) = (self.files_window_open(), self.files_active(), self.time);
        let (w, h, u) = (self.w, self.h, self.u);
        let unix = self.browser.epoch_ms / 1000;
        if self.files.remote.tick(open, fg, now, (w, h, u), unix) { self.dirty = true; }
    }
    /// O X da janela: o processo fecha (espera uma cópia em andamento terminar); parado, a interface fecha direto.
    pub(super) fn files_close_step(&mut self) {
        if self.files.remote.close_step() { if let Some(id) = self.win.fg { self.win_close(id); } }
    }
    pub(super) fn files_pointer(&mut self, x: f32, y: f32, down: bool, tap: bool) {
        if self.files.remote.pointer(x, y, down, tap) { self.say("Abrindo o Arquivos de novo…".into()); }
        self.dirty = true;
    }
    pub(super) fn files_remote_key(&mut self, k: Key) { self.files.remote.key(k); }
}

/// O corpo da janela com o Arquivos separado: o quadro do processo, ou o estado dele.
pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, r: &super::webremote::AppRemote) {
    super::webremote::draw_app(cv, fonts, u, body, r, "o app Arquivos", "uma pasta");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filesproto::{self as fp, Op};
    use crate::webproto::{self as wp, ToApp};
    use super::super::webremote::RemoteState;

    fn boot(s: &mut Shell) {
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
    }
    fn open_files(s: &mut Shell) {
        s.win_open(AppId::Files, Rect::new(10.0, 10.0, 40.0, 40.0));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        s.render();
    }
    fn msgs(s: &mut Shell) -> Vec<ToApp> { s.take_files_messages().into_iter().map(|(k, p)| ToApp::decode(k, &p).unwrap()).collect() }

    #[test]
    fn c3185_the_files_window_runs_a_separate_process_and_the_interface_reads_nothing() {
        let mut s = Shell::new(1024, 768);
        s.set_files_app_available(true);
        boot(&mut s);
        open_files(&mut s);
        assert!(s.take_files_launch(), "abrir a janela pede o processo");
        assert!(s.take_fs_request().is_none(), "a interface não lê pasta nenhuma: o processo lê");
        s.files_app_started(41);
        s.update(1.0 / 60.0);
        let m = msgs(&mut s);
        assert!(matches!(m.first(), Some(ToApp::Config { w: 1024, h: 768, .. })), "{m:?}");
        // um pendrive entrou: o processo é avisado para perguntar de novo
        s.set_usb_drives(alloc::vec!["PEN".into()]);
        assert!(msgs(&mut s).contains(&ToApp::DrivesChanged));
        assert_eq!(s.usb_drives(), ["PEN"]);
        // toque e teclas vão para o processo
        let b = win::body_rect(s.w as f32, s.h as f32, s.u);
        let fw = b.w as usize; let fh = b.h as usize;
        s.files_frame(fw, fh, 1024, 0, fh, &alloc::vec![0xFF00_FF00; 1024 * fh]);
        assert_eq!(s.files.remote.state, RemoteState::Running);
        s.render();
        assert_eq!(s.canvas().px[(b.y as usize + 30) * 1024 + 200] & 0xFF_FFFF, 0x00_FF00, "o corpo é o quadro do processo");
        s.pointer_down(b.cx(), b.cy()); s.pointer_up(b.cx(), b.cy());
        s.key(Key::Down);
        let m = msgs(&mut s);
        assert_eq!(m, [ToApp::Pointer { x: b.cx() as u16, y: b.cy() as u16, down: true }, ToApp::Pointer { x: b.cx() as u16, y: b.cy() as u16, down: false }, ToApp::Key(Key::Down)]);
        // pedido de abrir um arquivo de texto: abre o Texto da interface
        s.files_remote_open("/documentos/nota.txt", 10, Vec::new());
        assert!(s.take_text_request().is_some_and(|p| p == "/documentos/nota.txt"), "o Texto da interface lê o arquivo");
        s.files_remote_open("relativo.txt", 1, Vec::new());
        assert!(s.take_text_request().is_none(), "caminho estranho é ignorado");
        // X com o processo rodando: o processo decide (pode esperar uma cópia); depois pede para fechar
        for _ in 0..60 { s.update(1.0 / 60.0); }
        s.win_open(AppId::Files, Rect::new(10.0, 10.0, 40.0, 40.0));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        let _ = msgs(&mut s);
        s.files_close_step();
        assert_eq!(msgs(&mut s), [ToApp::CloseStep]);
        s.files_event(wp::FromApp::CloseWindow);
        for _ in 0..60 { s.update(1.0 / 60.0); }
        assert_eq!(s.take_files_kill(), None, "C3.188: janela fechada, o processo fica estacionado");
        for _ in 0..((super::super::webremote::PARK_MAX * 10.0) as usize + 20) { s.update(0.1); }
        assert_eq!(s.take_files_kill(), Some(41), "estacionado por 10 min: encerrado");
    }


    /// Uma volta da "GUI" e do "processo", ligados só pelo protocolo, pela superfície e pela caixa de correio (como no
    /// aparelho). A "GUI" atende os pedidos de pendrive com um pendrive de mentira.
    struct Pen { files: Vec<(String, Vec<u8>)> }
    fn serve(host: &mut Shell, pen: &mut Pen, op: Op) -> (i64, Vec<u8>) {
        match op {
            Op::Drives => (0, host.usb_drives().join("\n").into_bytes()),
            Op::List(p) if p == "/usb/PEN" => (0, fp::encode_list(&pen.files.iter().map(|(n, b)| FsEntry { name: n.clone(), dir: false, size: b.len() as u64 }).collect::<Vec<_>>(), 1 << 16)),
            Op::Open { path, size, siblings } => { host.files_remote_open(&path, size, siblings); (0, Vec::new()) }
            Op::OpenSettings => { host.files_remote_settings(); (0, Vec::new()) }
            _ => (-fp::EIO, Vec::new()),
        }
    }
    fn pump(host: &mut Shell, app: &mut FilesApp, pen: &mut Pen, mb: &mut [u8], seq: &mut u32) {
        for (k, p) in host.take_files_messages() {
            match ToApp::decode(k, &p).expect("mensagem válida") {
                ToApp::Config { w, h, unix, .. } => { app.resize(w as usize, h as usize); app.set_time(unix); }
                ToApp::Pointer { x, y, down } => app.pointer(x as f32, y as f32, down),
                ToApp::Key(k) => app.key(k),
                ToApp::CloseStep => app.close_step(),
                ToApp::Ping(n) => host.files_event(wp::FromApp::Pong(n)),
                ToApp::DrivesChanged => { let _ = app_call(host, pen, mb, seq, Op::Drives).map(|d| app.shell.set_usb_drives(String::from_utf8(d).unwrap().lines().map(String::from).collect())); }
                _ => {}
            }
        }
        app.update(1.0 / 60.0);
        // o que o processo faria: pastas do sistema ele mesmo; as de pendrive, pela caixa
        while let Some((tab, path)) = app.shell.take_fs_request() {
            let r = if fp::is_usb_path(&path) { app_call(host, pen, mb, seq, Op::List(path.clone())).and_then(|d| fp::decode_list(&d).ok_or(5)) } else { Ok(alloc::vec![FsEntry { name: "documentos".into(), dir: true, size: 0 }]) };
            app.shell.fs_listing(tab, &path, r);
        }
        for op in app.take_open() { let _ = app_call(host, pen, mb, seq, op); }
        for m in app.take_out() { host.files_event(m); }
        host.update(1.0 / 60.0);
    }
    /// Pedido pela caixa: o app escreve, a "GUI" copia, confere, atende e responde.
    fn app_call(host: &mut Shell, pen: &mut Pen, mb: &mut [u8], seq: &mut u32, op: Op) -> Result<Vec<u8>, i64> {
        *seq += 1;
        fp::write_request(mb, *seq, &op).map_err(|_| 22)?;
        let n = fp::request_bytes(mb.len(), &mb[..fp::HDR]);
        let copy = mb[..n].to_vec();
        let (r, d) = match fp::read_request(&copy, *seq) { Ok(op) => serve(host, pen, op), Err(e) => (-e, Vec::new()) };
        fp::write_reply(mb, *seq, r, &d);
        let (r, d) = fp::read_reply(mb, *seq).unwrap();
        if r < 0 { Err(-r) } else { Ok(d) }
    }

    #[test]
    fn c3185_end_to_end_a_pendrive_is_listed_through_the_mailbox_and_files_open_in_the_interface() {
        let mut host = Shell::new(1024, 768);
        host.set_files_app_available(true);
        boot(&mut host);
        host.set_usb_drives(alloc::vec!["PEN".into()]);
        open_files(&mut host);
        assert!(host.take_files_launch());
        host.files_app_started(3);
        let mut app = FilesApp::new(1024, 768);
        let mut pen = Pen { files: alloc::vec![("foto.png".into(), alloc::vec![0; 300]), ("leia.txt".into(), b"oi".to_vec())] };
        let (mut mb, mut seq) = (alloc::vec![0u8; fp::MIN], 0u32);
        for _ in 0..3 { pump(&mut host, &mut app, &mut pen, &mut mb, &mut seq); }
        // o processo pergunta os pendrives quando é avisado
        host.set_usb_drives(alloc::vec!["PEN".into()]);
        pump(&mut host, &mut app, &mut pen, &mut mb, &mut seq);
        assert_eq!(app.shell.files.usb, ["PEN"], "a lista de pendrives chegou pela caixa");
        // abre o pendrive: a listagem vem da "GUI"
        app.shell.files.go("/usb/PEN");
        pump(&mut host, &mut app, &mut pen, &mut mb, &mut seq);
        let names: Vec<String> = app.shell.files.tab().entries.as_ref().unwrap().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["foto.png", "leia.txt"]);
        // dois toques no texto: abre no Texto da interface (o processo não tem o Texto)
        let i = 1;
        app.shell.files.tabs[0].sel = Some(i);
        app.key(Key::Enter);
        pump(&mut host, &mut app, &mut pen, &mut mb, &mut seq);
        assert_eq!(host.take_text_request().as_deref(), Some("/usb/PEN/leia.txt"));
        assert!(app.shell.take_text_request().is_none(), "nada abriu dentro do processo");
        // a imagem abre no Imagens da interface, com as irmãs
        app.shell.files.tabs[0].sel = Some(0);
        app.key(Key::Enter);
        pump(&mut host, &mut app, &mut pen, &mut mb, &mut seq);
        assert!(host.take_photo_request().is_some_and(|r| r.path == "/usb/PEN/foto.png"));
    }
}
