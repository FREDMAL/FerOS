//! **Arquivos em processo próprio, lado do app** (C3.185). O processo `files-app.fer` cria um [`FilesApp`]: um shell
//! sem papel de parede, sem tela de bloqueio e sem bloqueio por inatividade, com a janela do Arquivos aberta em tela
//! cheia. É o mesmo Arquivos de sempre (abas, barra lateral, miniaturas, segurar, copiar, colar, excluir, arrastar),
//! só que fora da interface.
//!
//! O que ele não tem aqui vira pedido para a interface: o teclado de toque (`Keyboard`), abrir um arquivo no Texto,
//! Imagens, Música ou Vídeos e o atalho das Configurações (`take_open`, que o processo manda pela caixa de correio).
use super::*;
use crate::webproto::FromApp;

pub struct FilesApp {
    pub shell: Shell,
    down: bool,
    out: Vec<FromApp>,
    /// O X chegou durante uma cópia: fecha quando ela terminar.
    closing: bool,
}

impl FilesApp {
    pub fn new(w: usize, h: usize) -> FilesApp {
        let mut s = Shell::for_app(w, h);
        s.screen = Screen::Home;
        s.lock.snap(1.0);
        s.enter_t = 2.0;
        let mut a = FilesApp { shell: s, down: false, out: Vec::new(), closing: false };
        a.open_window();
        a
    }
    fn open_window(&mut self) {
        let s = &mut self.shell;
        s.win_open(AppId::Files, Rect::new(0.0, 0.0, s.w as f32, s.h as f32));
        for w in &mut s.win.wins { if w.app == AppId::Files { w.t.snap(1.0); } }
        s.win.pane.snap(1.0);
        s.sfx.clear();
        s.dirty = true;
    }
    /// A tela da interface mudou de tamanho (rotação, resolução): o canvas daqui acompanha.
    pub fn resize(&mut self, w: usize, h: usize) {
        if (self.shell.w, self.shell.h) == (w, h) { return; }
        self.shell.set_resolution(w, h);
        self.down = false;
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Files && !x.closing) { self.open_window(); }
        for x in &mut self.shell.win.wins { if x.app == AppId::Files { x.t.snap(1.0); } }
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
    /// C27.5: o que outro app copiou (`CTL_CLIP_TAKE`: um caminho por linha).
    pub fn clip_in(&mut self, text: &str) { if !text.is_empty() { self.shell.files_clip_paths(text.lines().map(String::from).collect()); } }
    pub fn key(&mut self, k: Key) {
        // Esc sem nada para cancelar minimizaria a janela daqui (que é a única): ignora
        if k == Key::Escape && self.shell.files.ui_idle() { return; }
        self.shell.key(k);
    }
    /// O X da janela: fecha; com uma cópia, um recorte ou uma exclusão em andamento, espera ela terminar.
    pub fn close_step(&mut self) {
        if self.shell.fs_busy() {
            if !self.closing { self.shell.say("Fecho o Arquivos assim que a operação terminar".into()); }
            self.closing = true;
        } else {
            self.out.push(FromApp::CloseWindow);
        }
    }
    /// Uma volta: relógio, animações e pedidos para a interface.
    pub fn update(&mut self, dt: f32) {
        self.shell.update(dt);
        self.shell.sfx.clear();
        if let Some(on) = self.shell.app_osk.take() { self.out.push(FromApp::Keyboard(on)); }
        if self.closing && !self.shell.fs_busy() { self.closing = false; self.out.push(FromApp::CloseWindow); }
        // a janela daqui nunca some (minimizar ou fechar é com a interface)
        if !self.shell.win.wins.iter().any(|x| x.app == AppId::Files && !x.closing) { self.open_window(); }
    }
    pub fn take_out(&mut self) -> Vec<FromApp> { core::mem::take(&mut self.out) }
    /// Arquivos a abrir nos apps da interface e o atalho das Configurações (pedidos `Open`/`OpenSettings`).
    pub fn take_open(&mut self) -> Vec<crate::filesproto::Op> { core::mem::take(&mut self.shell.files.open_out) }
    /// Precisa de quadro novo?
    pub fn needs_redraw(&self) -> bool { self.shell.needs_redraw() }
    pub fn busy(&self) -> bool { self.shell.is_animating() || self.down || self.shell.fs_busy() }
    /// Desenha e devolve o canvas e o retângulo do corpo da janela (o que vai para a interface).
    pub fn render(&mut self) -> (&Canvas, Rect) {
        let b = win::body_rect(self.shell.w as f32, self.shell.h as f32, self.shell.u);
        (self.shell.render(), b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filesproto::Op;

    #[test]
    fn c3185_the_app_side_is_the_files_app_alone_and_hands_files_to_the_interface() {
        let mut a = FilesApp::new(1024, 768);
        assert_eq!(a.shell.foreground(), Some(AppId::Files), "abre direto no Arquivos");
        assert_eq!(a.shell.screen(), Screen::Home, "sem tela de bloqueio");
        assert_eq!(a.shell.wall.px.len(), 1, "sem papel de parede (memória)");
        a.update(1.0 / 60.0);
        let (tab, path) = a.shell.take_fs_request().expect("a raiz é lida por este processo");
        assert_eq!(path, "/");
        a.shell.fs_listing(tab, "/", Ok(alloc::vec![FsEntry { name: "documentos".into(), dir: true, size: 0 }, FsEntry { name: "nota.txt".into(), dir: false, size: 3 }, FsEntry { name: "x.bin".into(), dir: false, size: 3 }]));
        a.update(1.0 / 60.0);
        // Enter no texto: vira pedido para a interface, não abre o Texto aqui
        a.shell.files.tabs[0].sel = Some(1);
        a.key(Key::Enter);
        assert_eq!(a.take_open(), [Op::Open { path: "/nota.txt".into(), size: 3, siblings: Vec::new() }]);
        assert!(a.shell.take_text_request().is_none());
        assert_eq!(a.shell.foreground(), Some(AppId::Files));
        // tipo que nenhum app abre: só o aviso, aqui mesmo
        a.shell.files.tabs[0].sel = Some(2);
        a.key(Key::Enter);
        assert!(a.take_open().is_empty());
        // Esc sem nada para cancelar não some com a janela
        a.key(Key::Escape);
        for _ in 0..30 { a.update(1.0 / 60.0); }
        assert_eq!(a.shell.foreground(), Some(AppId::Files));
        // X durante uma cópia: espera terminar
        a.shell.files.fake_job(true);
        a.close_step();
        a.update(1.0 / 60.0);
        assert!(a.take_out().iter().all(|m| *m != FromApp::CloseWindow), "não fecha no meio da operação");
        a.shell.files.fake_job(false);
        a.update(1.0 / 60.0);
        assert!(a.take_out().contains(&FromApp::CloseWindow));
        // ninguém bloqueia a tela aqui, nem depois de muito tempo parado
        for _ in 0..(400 * 60) { a.update(1.0 / 60.0); }
        assert_eq!(a.shell.screen(), Screen::Home);
        a.resize(768, 1024);
        assert_eq!((a.shell.w, a.shell.h, a.shell.foreground()), (768, 1024, Some(AppId::Files)));
    }
}
