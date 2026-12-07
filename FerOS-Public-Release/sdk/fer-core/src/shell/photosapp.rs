//! **Imagens em processo próprio, lado do app** (C3.187). O processo `photos-app.fer` cria um [`PhotosApp`]: um shell
//! sem papel de parede, sem tela de bloqueio e sem bloqueio por inatividade, com a janela do Imagens em tela cheia.
//! É o mesmo visualizador (anterior/próxima, deslizar, zoom 2× com arrasto), só que fora da interface: quem decodifica
//! o JPEG/PNG é este processo. "Papel de parede" vira pedido para a interface (`take_wallpaper`).
use super::*;
use crate::webproto::FromApp;

pub struct PhotosApp {
    pub shell: Shell,
    down: bool,
    out: Vec<FromApp>,
}

impl PhotosApp {
    pub fn new(w: usize, h: usize) -> PhotosApp {
        let mut s = Shell::for_app(w, h);
        s.screen = Screen::Home;
        s.lock.snap(1.0);
        s.enter_t = 2.0;
        let mut a = PhotosApp { shell: s, down: false, out: Vec::new() };
        a.open_window();
        a
    }
    fn open_window(&mut self) {
        let s = &mut self.shell;
        s.win_open(AppId::Gallery, Rect::new(0.0, 0.0, s.w as f32, s.h as f32));
        for w in &mut s.win.wins { if w.app == AppId::Gallery { w.t.snap(1.0); } }
        s.win.pane.snap(1.0);
        s.sfx.clear();
        s.dirty = true;
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        if (self.shell.w, self.shell.h) == (w, h) { return; }
        self.shell.set_resolution(w, h);
        self.down = false;
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Gallery && !x.closing) { self.open_window(); }
        for x in &mut self.shell.win.wins { if x.app == AppId::Gallery { x.t.snap(1.0); } }
        // a imagem foi reduzida para a tela antiga: pede de novo no tamanho novo
        let p = self.shell.photos.path.clone();
        if !p.is_empty() { self.shell.photos_load(p); }
    }
    pub fn set_time(&mut self, unix: u64) { self.shell.set_unix_time(unix); }
    /// Abre a imagem (e as irmãs da pasta, para anterior/próxima) que a interface mandou.
    pub fn open(&mut self, path: &str, siblings: Vec<String>) {
        let r = Rect::new(0.0, 0.0, self.shell.w as f32, self.shell.h as f32);
        self.shell.photos_open(path, siblings, r);
        for w in &mut self.shell.win.wins { if w.app == AppId::Gallery { w.t.snap(1.0); } }
    }
    pub fn pointer(&mut self, x: f32, y: f32, down: bool) {
        match (self.down, down) {
            (false, true) => self.shell.pointer_down(x, y),
            (true, true) => self.shell.pointer_move(x, y),
            (true, false) => self.shell.pointer_up(x, y),
            (false, false) => {}
        }
        self.down = down;
    }
    pub fn key(&mut self, k: Key) { if k != Key::Escape { self.shell.key(k); } }
    pub fn close_step(&mut self) { self.out.push(FromApp::CloseWindow); }
    pub fn update(&mut self, dt: f32) {
        self.shell.update(dt);
        self.shell.sfx.clear();
        if let Some(on) = self.shell.app_osk.take() { self.out.push(FromApp::Keyboard(on)); }
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Gallery && !x.closing) { self.open_window(); }
    }
    pub fn take_out(&mut self) -> Vec<FromApp> { core::mem::take(&mut self.out) }
    /// Papel de parede pedido pelo botão (já no tamanho da tela).
    pub fn take_wallpaper(&mut self) -> Option<Canvas> { self.shell.photos.wall_out.take() }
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
    use crate::filesproto::{self as fp, Op};
    use crate::webproto::{self as wp, ToApp};

    fn boot(s: &mut Shell) { s.set_unix_time(1_793_795_415); s.key(Key::Enter); for _ in 0..400 { s.update(1.0 / 60.0); } }
    fn ctl(host: &mut Shell, a: RemoteApp, op: Op) -> (i64, Vec<u8>) {
        // pelo caminho de verdade: escrito na caixa, copiado, conferido e atendido
        let mut mb = alloc::vec![0u8; fp::MIN];
        fp::write_request(&mut mb, 1, &op).unwrap();
        let n = fp::request_bytes(mb.len(), &mb[..fp::HDR]);
        match fp::read_request(&mb[..n], 1).unwrap() { Op::Ctl { code, a0, a1, data } => host.remote_ctl(a, code, a0, a1, &data), o => panic!("{o:?}") }
    }

    #[test]
    fn c3187_images_open_in_the_process_and_the_wallpaper_comes_back_in_pieces() {
        let mut host = Shell::new(1024, 768);
        host.remote_set_available(RemoteApp::Photos, true);
        boot(&mut host);
        // o Arquivos (da interface) abre uma imagem: a interface não decodifica nada, guarda o pedido
        let r = Rect::new(10.0, 10.0, 40.0, 40.0);
        host.photos_open("/imagens/b.png", alloc::vec!["/imagens/a.jpg".into(), "/imagens/b.png".into()], r);
        for _ in 0..30 { host.update(1.0 / 60.0); }
        assert!(host.take_photo_request().is_none(), "nada é decodificado na interface");
        assert!(host.take_remote_launch(RemoteApp::Photos));
        host.remote_started(RemoteApp::Photos, 8);
        host.update(1.0 / 60.0);
        let m: Vec<ToApp> = host.take_remote_messages(RemoteApp::Photos).into_iter().map(|(k, p)| ToApp::decode(k, &p).unwrap()).collect();
        assert!(m.iter().any(|x| matches!(x, ToApp::Config { .. })));
        // o processo pede os detalhes e abre
        let (_, d) = ctl(&mut host, RemoteApp::Photos, Op::Ctl { code: fp::CTL_PHOTO_ARGS, a0: 0, a1: 0, data: Vec::new() });
        let t = String::from_utf8(d).unwrap();
        let mut it = t.lines();
        let path = String::from(it.next().unwrap());
        let sib: Vec<String> = it.map(String::from).collect();
        let mut app = PhotosApp::new(1024, 768);
        app.open(&path, sib);
        let rq = app.shell.take_photo_request().expect("o processo decodifica");
        assert_eq!(rq.path, "/imagens/b.png");
        app.shell.set_photo(&rq.path, Ok(crate::shell::PhotoData { w: 4, h: 2, px: alloc::vec![0xFF11_2233; 8], orig_w: 4, orig_h: 2 }));
        // anterior: o processo pede a outra imagem a si mesmo
        app.key(Key::Left);
        assert_eq!(app.shell.take_photo_request().map(|r| r.path).as_deref(), Some("/imagens/a.jpg"));
        app.shell.set_photo("/imagens/a.jpg", Ok(crate::shell::PhotoData { w: 4, h: 2, px: alloc::vec![0xFF44_5566; 8], orig_w: 4, orig_h: 2 }));
        // papel de parede: o processo manda em pedaços; a interface monta e troca
        app.shell.photos_set_wallpaper();
        let wall = app.take_wallpaper().expect("pedido de papel de parede");
        assert_eq!((wall.w, wall.h), (1024, 768));
        let bytes: Vec<u8> = wall.px.iter().flat_map(|p| p.to_le_bytes()).collect();
        let mut off = 0;
        for chunk in bytes.chunks(fp::data_cap(fp::MIN) - 8) {
            assert_eq!(ctl(&mut host, RemoteApp::Photos, Op::Ctl { code: fp::CTL_WALL_CHUNK, a0: off as u64, a1: 0, data: chunk.into() }).0, 0);
            off += chunk.len();
        }
        assert_eq!(ctl(&mut host, RemoteApp::Photos, Op::Ctl { code: fp::CTL_WALL_DONE, a0: 1024, a1: 768, data: Vec::new() }).0, 0);
        assert_eq!(host.wall.px[0] & 0xFF_FFFF, 0x44_5566, "a interface trocou o papel de parede");
        // pedaço fora de ordem ou tamanho errado é recusado
        assert!(ctl(&mut host, RemoteApp::Photos, Op::Ctl { code: fp::CTL_WALL_CHUNK, a0: 99, a1: 0, data: alloc::vec![0; 8] }).0 < 0);
        assert!(ctl(&mut host, RemoteApp::Photos, Op::Ctl { code: fp::CTL_WALL_DONE, a0: 5000, a1: 5000, data: Vec::new() }).0 < 0);
        // um segundo arquivo aberto com o processo rodando: ele é avisado
        host.photos_open("/imagens/c.jpg", Vec::new(), r);
        assert!(host.take_remote_messages(RemoteApp::Photos).iter().any(|(k, p)| ToApp::decode(*k, p) == Some(ToApp::Event { code: wp::EV_OPEN_PENDING, arg: 0 })));
    }
}
