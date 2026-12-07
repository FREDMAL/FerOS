//! **Navegador em processo próprio, lado do app** (C3.184). O processo `web-app.fer` cria um [`WebApp`]: um shell sem
//! papel de parede, sem tela de bloqueio e sem bloqueio por inatividade, com a janela do navegador aberta em tela
//! cheia. É o mesmo navegador de sempre (abas, JavaScript, imagens, formulários), só que fora da interface.
//!
//! O toque e as teclas chegam da interface já nas coordenadas do canvas dela (o canvas daqui tem o mesmo tamanho e
//! a mesma escala, então o layout é idêntico). O que o navegador precisaria da interface vira pedido para ela: o
//! teclado de toque, e vídeos e músicas (abrem nos apps Vídeos e Música da interface).
use super::*;
use crate::webproto::FromApp;

pub struct WebApp {
    pub shell: Shell,
    down: bool,
    out: Vec<FromApp>,
}

impl WebApp {
    pub fn new(w: usize, h: usize) -> WebApp {
        let mut s = Shell::for_app(w, h);
        s.screen = Screen::Home;
        s.lock.snap(1.0);
        s.enter_t = 2.0;
        let mut a = WebApp { shell: s, down: false, out: Vec::new() };
        a.open_window();
        a
    }
    fn open_window(&mut self) {
        let s = &mut self.shell;
        s.win_open(AppId::Web, Rect::new(0.0, 0.0, s.w as f32, s.h as f32));
        for w in &mut s.win.wins { if w.app == AppId::Web { w.t.snap(1.0); } }
        s.win.pane.snap(1.0);
        s.sfx.clear();
        s.dirty = true;
    }
    /// A tela da interface mudou de tamanho (rotação, resolução): o canvas daqui acompanha.
    pub fn resize(&mut self, w: usize, h: usize) {
        if (self.shell.w, self.shell.h) == (w, h) { return; }
        self.shell.set_resolution(w, h);
        self.down = false;
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Web && !x.closing) { self.open_window(); }
        for x in &mut self.shell.win.wins { if x.app == AppId::Web { x.t.snap(1.0); } }
    }
    pub fn set_time(&mut self, unix: u64) { self.shell.set_unix_time(unix); }
    /// Toque (coordenadas do canvas): encostou, arrastou ou soltou.
    pub fn pointer(&mut self, x: f32, y: f32, down: bool) {
        match (self.down, down) {
            (false, true) => self.shell.pointer_down(x, y),
            (true, true) => self.shell.pointer_move(x, y),
            (true, false) => self.shell.pointer_up(x, y),
            (false, false) => {}
        }
        self.down = down;
    }
    pub fn key(&mut self, k: Key) { self.shell.key(k); }
    /// O X da janela: fecha a aba atual; com uma aba só, pede à interface para fechar a janela.
    pub fn close_step(&mut self) {
        let b = &mut self.shell.browser;
        if b.tabs.len() > 1 { let c = b.cur; b.close_tab(c); self.shell.dirty = true; } else { self.out.push(FromApp::CloseWindow); }
    }
    /// Uma volta: relógio, scripts e pedidos para a interface.
    pub fn update(&mut self, dt: f32) {
        self.shell.update(dt);
        self.shell.sfx.clear();
        if let Some(on) = self.shell.app_osk.take() { self.out.push(FromApp::Keyboard(on)); }
        // vídeos e músicas tocam nos apps da interface (este processo não tem som nem o motor de vídeo)
        while let Some(c) = self.shell.take_video_cmd() {
            if let super::video::VideoCmd::Open(p) = c {
                self.out.push(FromApp::OpenMedia(p.clone()));
                self.shell.video_opened(&p, Err("O vídeo abriu no app Vídeos".into()));
            }
        }
        if let Some(p) = self.shell.take_music_open_request() {
            self.out.push(FromApp::OpenMedia(p));
            self.shell.music_external_end(super::music::ExternalMediaOwner::Browser);
            self.shell.music_external_end(super::music::ExternalMediaOwner::Video);
        }
    }
    pub fn take_out(&mut self) -> Vec<FromApp> { core::mem::take(&mut self.out) }
    /// Precisa de quadro novo?
    pub fn needs_redraw(&self) -> bool { self.shell.needs_redraw() }
    pub fn busy(&self) -> bool { self.shell.is_animating() || self.down }
    /// Desenha e devolve o canvas e o retângulo do corpo da janela (o que vai para a interface).
    pub fn render(&mut self) -> (&Canvas, Rect) {
        let b = win::body_rect(self.shell.w as f32, self.shell.h as f32, self.shell.u);
        (self.shell.render(), b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c3184_the_app_side_is_the_browser_alone_and_asks_the_interface_for_the_keyboard() {
        let mut a = WebApp::new(1024, 768);
        assert_eq!(a.shell.foreground(), Some(AppId::Web), "abre direto no navegador");
        assert_eq!(a.shell.screen(), Screen::Home, "sem tela de bloqueio");
        assert_eq!(a.shell.wall.px.len(), 1, "sem papel de parede (memória)");
        a.shell.net_state(2, [10, 0, 2, 15], [0; 6], false);
        for _ in 0..10 { a.update(1.0 / 60.0); }
        let first = a.shell.take_net_request().expect("a página inicial carrega por este processo");
        assert!(first.url.contains("google"), "{}", first.url);
        // toque na barra de endereço: edita e pede o teclado de toque à interface
        let (_, body) = a.render();
        let p = super::super::browser::pill_for_test(&a.shell);
        a.pointer(p.cx(), p.cy(), true);
        a.pointer(p.cx(), p.cy(), false);
        a.update(1.0 / 60.0);
        assert!(a.shell.browser.editing);
        assert!(a.take_out().contains(&FromApp::Keyboard(true)));
        assert!(!a.shell.osk_open(), "o teclado deste processo nunca aparece");
        for c in "example.com".chars() { a.key(Key::Char(c)); }
        a.key(Key::Enter);
        a.update(1.0 / 60.0);
        let r = a.shell.take_net_request().expect("navegou");
        assert_eq!(r.url, "https://example.com");
        // o quadro é o corpo da janela
        let (cv, b2) = a.render();
        assert_eq!((cv.w, cv.h), (1024, 768));
        assert_eq!(b2, body);
        // ninguém bloqueia a tela aqui, nem depois de muito tempo parado
        for _ in 0..(400 * 60) { a.update(1.0 / 60.0); }
        assert_eq!(a.shell.screen(), Screen::Home);
        // X: com uma aba só, pede para fechar a janela
        a.close_step();
        assert_eq!(a.take_out(), [FromApp::CloseWindow]);
        // a interface girou
        a.resize(768, 1024);
        assert_eq!((a.shell.w, a.shell.h, a.shell.foreground()), (768, 1024, Some(AppId::Web)));
    }
}
