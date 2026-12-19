//! **Navegador em processo próprio, lado da interface** (C3.184). A janela "Navegador" continua sendo da interface
//! (barra, X, animações, cartões, teclado de toque); o corpo dela mostra o quadro que o processo `web-app.fer`
//! desenha, e o toque e as teclas da janela vão para ele (`webproto`). Um laço infinito numa página, um pânico no
//! motor de JavaScript ou memória acabando ficam no processo do navegador: a interface segue respondendo, mostra o que
//! aconteceu e um toque reabre.
//!
//! Estados: `Off` (sem processo) → `Starting` (a GUI lançou, esperando o primeiro quadro) → `Running`. O pulso
//! (`Ping`/`Pong`) a cada segundo: sem resposta por 4 s, `Unresponsive`. O processo morreu ou não abriu: `Dead`.
//! Fechar a janela encerra o processo (abrir de novo começa do zero, como qualquer app).
use super::*;
use crate::webproto::{FromApp, ToApp};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum RemoteState { #[default] Off, Starting, Running, Unresponsive, Dead(String) }

const PING_EVERY: f32 = 1.0;
const PONG_LATE: f32 = 4.0;
/// Esperando o primeiro quadro: depois disto, "não está respondendo".
const START_LATE: f32 = 12.0;
/// C3.188: janela fechada, o processo fica estacionado (escondido, sem desenhar) este tempo antes de ser encerrado.
/// Reabrir dentro dele é instantâneo e não cria outro processo (cada criação reserva e zera o heap inteiro no kernel).
pub(super) const PARK_MAX: f32 = 600.0;

/// Um app da interface que roda num processo próprio (o navegador, C3.184; o Arquivos, C3.185): a janela é da
/// interface e o corpo é o quadro do processo. Aqui fica o que os dois têm em comum: lançar, encerrar, pulso, quadro e
/// os avisos.
#[derive(Default)]
pub(super) struct AppRemote {
    /// O app separado está ligado (a GUI desliga se não há nem o módulo nem o pacote). Desligado: o app de dentro da
    /// interface.
    pub on: bool,
    pub pid: Option<u32>,
    pub state: RemoteState,
    since: f32,
    pub frame: Option<Canvas>,
    out: Vec<ToApp>,
    launch: bool,
    kill: Option<u32>,
    sent_size: (usize, usize),
    /// C32: o estilo do sistema que o app já recebeu (`EV_STYLE`; `None` = ainda nenhum).
    sent_style: Option<u8>,
    visible: Option<bool>,
    ping_seq: u32,
    ping_at: f32,
    pong_at: f32,
    /// Quantas vezes o processo foi aberto (o aviso conta).
    pub starts: u32,
    /// C3.188: desde quando a janela está fechada com o processo vivo (estacionado).
    pub parked_since: Option<f32>,
}
pub(super) type WebRemote = AppRemote;

impl AppRemote {
    pub fn started(&mut self, pid: u32, now: f32) {
        self.pid = Some(pid);
        self.state = RemoteState::Starting;
        self.since = now;
        self.pong_at = now;
        self.ping_at = now;
        self.sent_size = (0, 0);
        self.sent_style = None;
        self.visible = None;
        self.starts += 1;
        self.parked_since = None;
    }
    pub fn failed(&mut self, why: String) {
        self.pid = None;
        self.state = RemoteState::Dead(why);
        self.out.clear();
    }
    pub fn take_launch(&mut self) -> bool { core::mem::take(&mut self.launch) }
    pub fn take_kill(&mut self) -> Option<u32> { self.kill.take() }
    pub fn push(&mut self, m: ToApp) { if self.pid.is_some() { self.out.push(m); } }
    pub fn take_messages(&mut self) -> Vec<(u16, Vec<u8>)> {
        if self.pid.is_none() { self.out.clear(); return Vec::new(); }
        core::mem::take(&mut self.out).iter().map(|m| m.encode()).collect()
    }
    /// Linhas `y0..y1` do corpo `w`×`h`, lidas da superfície (`stride` pixels por linha). `false` = recusado.
    pub fn put_frame(&mut self, now: f32, w: usize, h: usize, stride: usize, y0: usize, y1: usize, src: &[u32]) -> bool {
        if w == 0 || h == 0 || stride < w || src.len() < stride * h { return false; }
        let fresh = !self.frame.as_ref().is_some_and(|f| f.w == w && f.h == h);
        if fresh { self.frame = Some(Canvas::new(w, h)); }
        let (y0, y1) = if fresh { (0, h) } else { (y0.min(h), y1.min(h)) };
        let f = self.frame.as_mut().unwrap();
        for y in y0..y1 { f.px[y * w..(y + 1) * w].copy_from_slice(&src[y * stride..y * stride + w]); }
        if matches!(self.state, RemoteState::Starting | RemoteState::Unresponsive) { self.state = RemoteState::Running; }
        self.pong_at = now;
        true
    }
    /// Resposta ao pulso. `true` = voltou a responder (redesenhar).
    pub fn pong(&mut self, now: f32) -> bool {
        self.pong_at = now;
        if self.state == RemoteState::Unresponsive && self.frame.is_some() { self.state = RemoteState::Running; return true; }
        false
    }
    /// A cada quadro: lança/encerra o processo conforme a janela, tamanho da tela, visibilidade e pulso. `true` =
    /// redesenhar.
    pub fn tick(&mut self, open: bool, fg: bool, now: f32, (w, h, u): (usize, usize, f32), unix: u64) -> bool {
        if !self.on { return false; }
        match (&self.state, open) {
            (RemoteState::Off, true) => { self.launch = true; self.state = RemoteState::Starting; self.since = now; self.frame = None; return true; }
            (RemoteState::Dead(_), false) => { self.state = RemoteState::Off; self.frame = None; return false; }
            (_, false) if self.pid.is_some() => {
                // C3.188: estaciona (escondido; o pulso continua) e só encerra depois de `PARK_MAX` fechado
                let since = *self.parked_since.get_or_insert(now);
                if now - since >= PARK_MAX {
                    self.kill = self.pid.take();
                    self.state = RemoteState::Off;
                    self.frame = None;
                    self.out.clear();
                    self.parked_since = None;
                    return false;
                }
            }
            (_, true) => { self.parked_since = None; }
            _ => {}
        }
        if self.pid.is_none() { return false; }
        if self.sent_size != (w, h) {
            self.sent_size = (w, h);
            self.out.push(ToApp::Config { w: w as u16, h: h as u16, u_milli: (u * 1000.0) as u16, net_ep: 0, unix, tz_min: 0 });
        }
        // C32: o estilo (paleta, fonte, cantos, controles) vai ao app ao abrir e sempre que muda
        let st = crate::theme::get();
        if self.sent_style != Some(st) {
            self.sent_style = Some(st);
            self.out.push(ToApp::Event { code: crate::webproto::EV_STYLE, arg: st as i8 });
        }
        if self.visible != Some(fg) {
            self.visible = Some(fg);
            self.out.push(ToApp::Visible(fg));
            // C3.190: escondido, o app fica PAUSADO (parado esperando mensagem, sem gastar processador): sem pulso e sem
            // "não está respondendo". Ao voltar para a frente, a mensagem `Visible(true)` acorda o app na hora e o prazo
            // do pulso recomeça agora.
            if fg { self.pong_at = now; self.ping_at = now - PING_EVERY; }
        }
        if fg && now - self.ping_at >= PING_EVERY {
            self.ping_at = now;
            self.ping_seq = self.ping_seq.wrapping_add(1);
            self.out.push(ToApp::Ping(self.ping_seq));
        }
        let late = match self.state { RemoteState::Starting => now - self.since > START_LATE, RemoteState::Running => fg && now - self.pong_at > PONG_LATE, _ => false };
        if late { self.state = RemoteState::Unresponsive; return true; }
        false
    }
    /// O X da janela. `true` = o processo não está rodando: a interface fecha a janela direto.
    pub fn close_step(&mut self) -> bool {
        if self.state == RemoteState::Running { self.out.push(ToApp::CloseStep); false } else { true }
    }
    /// Toque no corpo da janela. `true` = parado ou sem resposta e foi um toque: reaberto.
    pub fn pointer(&mut self, x: f32, y: f32, down: bool, tap: bool) -> bool {
        match self.state {
            RemoteState::Running | RemoteState::Starting => { self.out.push(ToApp::Pointer { x: x.max(0.0) as u16, y: y.max(0.0) as u16, down }); false }
            RemoteState::Unresponsive | RemoteState::Dead(_) if tap => {
                // reabre: encerra o que ficou (se ainda existe) e lança de novo no próximo quadro
                self.kill = self.pid.take().or(self.kill);
                self.state = RemoteState::Off;
                self.frame = None;
                self.out.clear();
                true
            }
            _ => false,
        }
    }
    pub fn key(&mut self, k: Key) { if self.state == RemoteState::Running { self.out.push(ToApp::Key(k)); } }
}

impl Shell {
    // ───────────── para a GUI ─────────────
    /// O navegador separado está instalado (desligado = o navegador antigo, dentro da interface).
    pub fn set_web_app_available(&mut self, on: bool) { self.browser.remote.on = on; self.dirty = true; }
    pub fn web_app_on(&self) -> bool { self.browser.remote.on }
    /// A GUI deve lançar o processo do navegador agora? (consome o pedido)
    pub fn take_web_launch(&mut self) -> bool { self.browser.remote.take_launch() }
    pub fn web_app_started(&mut self, pid: u32) { let t = self.time; self.browser.remote.started(pid, t); self.dirty = true; }
    /// O processo não abriu, ou morreu (o envio para ele falhou). A janela mostra o motivo; um toque reabre.
    pub fn web_app_failed(&mut self, why: String) { self.browser.remote.failed(why); self.dirty = true; }
    pub fn web_pid(&self) -> Option<u32> { self.browser.remote.pid }
    /// Mensagens a mandar ao processo (tipo, conteúdo).
    pub fn take_web_messages(&mut self) -> Vec<(u16, Vec<u8>)> { self.browser.remote.take_messages() }
    /// Processo a encerrar (a janela fechou, ou não respondia e o usuário tocou para reabrir).
    pub fn take_web_kill(&mut self) -> Option<u32> { self.browser.remote.take_kill() }
    /// Quadro novo: linhas `y0..y1` do corpo `w`×`h`, lidas da superfície (`stride` pixels por linha).
    pub fn web_frame(&mut self, w: usize, h: usize, stride: usize, y0: usize, y1: usize, src: &[u32]) {
        let t = self.time;
        if self.browser.remote.put_frame(t, w, h, stride, y0, y1, src) { self.dirty = true; }
    }
    /// Uma mensagem do processo (o quadro vai por `web_frame`, que precisa da superfície).
    pub fn web_event(&mut self, m: FromApp) {
        match m {
            FromApp::Frame { .. } | FromApp::FsCall(_) => {}
            FromApp::Pong(_) => { let t = self.time; if self.browser.remote.pong(t) { self.dirty = true; } }
            FromApp::Keyboard(on) => { if on { self.osk_auto(); } else { self.osk_set(false); } self.dirty = true; }
            FromApp::OpenMedia(path) => self.web_open_media(&path),
            FromApp::CloseWindow => {
                if let Some(id) = self.win.wins.iter().find(|w| w.app == AppId::Web && !w.closing).map(|w| w.id) { self.win_close(id); }
            }
        }
    }

    // ───────────── por dentro ─────────────
    /// O navegador separado cuida desta janela?
    pub(super) fn web_remote(&self) -> bool { self.browser.remote.on }
    fn web_window_open(&self) -> bool { self.win.wins.iter().any(|w| w.app == AppId::Web && !w.closing) }

    /// A cada quadro: lança/encerra o processo conforme a janela, tamanho da tela, visibilidade e pulso.
    pub(super) fn web_tick(&mut self) {
        if !self.browser.remote.on { return; }
        let (open, fg, now) = (self.web_window_open(), self.browser_active(), self.time);
        let (w, h, u) = (self.w, self.h, self.u);
        let unix = self.browser.epoch_ms / 1000;
        if self.browser.remote.tick(open, fg, now, (w, h, u), unix) { self.dirty = true; }
    }

    /// O X da janela: o navegador fecha a aba atual (ou pede para fechar a janela, se só tem uma).
    pub(super) fn web_close_step(&mut self) {
        if self.browser.remote.close_step() { if let Some(id) = self.win.fg { self.win_close(id); } }
    }
    /// Toque no corpo da janela: vai para o processo; parado ou sem resposta, um toque reabre.
    pub(super) fn web_pointer(&mut self, x: f32, y: f32, down: bool, tap: bool) {
        if self.browser.remote.pointer(x, y, down, tap) { self.say("Abrindo o navegador de novo…".into()); }
        self.dirty = true;
    }
    pub(super) fn web_key(&mut self, k: Key) { self.browser.remote.key(k); }
    /// Arquivo de mídia que o navegador baixou: abre no app certo da interface.
    pub(super) fn web_open_media(&mut self, path: &str) {
        let name = path.rsplit('/').next().unwrap_or(path);
        let u = self.u;
        let b = win::body_rect(self.w as f32, self.h as f32, u);
        let from = Rect::new(b.x + b.w * 0.3, b.y + b.h * 0.3, 140.0 * u, 46.0 * u);
        if super::video::is_video_name(name) { self.vids_open_file(path); }
        else if super::music::is_audio_name(name) { self.music_open_file(path, from); }
    }
}

/// O corpo da janela de um app separado: o quadro do processo, ou o estado dele. `noun` = como o app é chamado nos
/// avisos ("o navegador", "o app Arquivos"); `what` = o que pode travar ("uma página").
pub(super) fn draw_app(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, r: &AppRemote, noun: &str, what: &str) {
    cv.rrect(body, 0.0, Paint::Solid(rgb(0x0b, 0x0b, 0x0e)), 1.0);
    let showing = matches!(r.state, RemoteState::Running | RemoteState::Unresponsive);
    if let (Some(f), true) = (r.frame.as_ref(), showing) {
        let (w, h) = (f.w.min(body.w as usize), f.h.min(body.h as usize));
        cv.blit_region(f, 0, 0, body.x as i32, body.y as i32, w as i32, h as i32);
    }
    let mut cap = String::new();
    let mut cs = noun.chars();
    if let Some(c) = cs.next() { cap.extend(c.to_uppercase()); cap.push_str(cs.as_str()); }
    let (title, sub): (String, String) = match &r.state {
        RemoteState::Off | RemoteState::Starting => (alloc::format!("Abrindo {noun}…"), alloc::format!("Ele roda num processo próprio: se {what} travar, só ele para.")),
        RemoteState::Running => return,
        RemoteState::Unresponsive => (alloc::format!("{cap} não está respondendo"), "Toque para fechar e abrir de novo. O resto do sistema continua funcionando.".into()),
        RemoteState::Dead(why) => (alloc::format!("{cap} parou"), alloc::format!("{why}. Toque para abrir de novo.")),
    };
    // aviso por cima (no meio do corpo; com o último quadro atrás, se havia)
    let card = Rect::new(body.cx() - 260.0 * u, body.y + body.h * 0.38 - 56.0 * u, 520.0 * u, 112.0 * u);
    cv.rrect(card, 16.0 * u, Paint::Solid(argb(235, 0x1c, 0x1c, 0x22)), 1.0);
    cv.text(fonts, Weight::Semi, 19.0 * u, &title, card.cx(), card.y + 24.0 * u, Align::Center, TEXT);
    let s = super::files::fit(fonts, Weight::Regular, 13.0 * u, &sub, card.w - 32.0 * u);
    cv.text(fonts, Weight::Regular, 13.0 * u, &s, card.cx(), card.y + 62.0 * u, Align::Center, DIM);
}
/// O corpo da janela com o navegador separado (avisos: "o navegador não está respondendo", "o navegador parou").
pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, r: &WebRemote) { draw_app(cv, fonts, u, body, r, "o navegador", "uma página"); }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webproto::{self as wp, ToApp};

    fn open_web(s: &mut Shell) {
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.win_open(AppId::Web, Rect::new(10.0, 10.0, 40.0, 40.0));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        s.render();
    }
    fn msgs(s: &mut Shell) -> Vec<ToApp> { s.take_web_messages().into_iter().map(|(k, p)| ToApp::decode(k, &p).unwrap()).collect() }

    #[test]
    fn c3184_the_browser_window_runs_a_separate_process_and_forwards_input() {
        let mut s = Shell::new(1024, 768);
        s.set_web_app_available(true);
        open_web(&mut s);
        assert!(s.take_web_launch(), "abrir a janela pede o processo");
        assert!(!s.take_web_launch());
        assert!(s.take_net_request().is_none(), "o navegador de dentro da interface não pede nada à rede");
        s.web_app_started(77);
        s.update(1.0 / 60.0);
        let m = msgs(&mut s);
        assert!(matches!(m.first(), Some(ToApp::Config { w: 1024, h: 768, .. })), "{m:?}");
        assert!(m.contains(&ToApp::Visible(true)));
        // primeiro quadro: o corpo da janela mostra os pixels do processo
        let b = win::body_rect(s.w as f32, s.h as f32, s.u);
        let (bw, bh) = (b.w as usize, b.h as usize);
        let stride = 1024;
        let src = alloc::vec![0xFF12_3456u32; stride * bh];
        s.web_frame(bw, bh, stride, 0, bh, &src);
        assert_eq!(s.browser.remote.state, RemoteState::Running);
        s.render();
        let px = s.canvas().px[((b.y as usize) + 50) * s.w + 100];
        assert_eq!(px & 0xFF_FFFF, 0x12_3456, "o corpo é o quadro do processo");
        // toque e teclas vão para o processo (sem passar pelo navegador interno)
        let (x, y) = (b.cx(), b.cy());
        s.pointer_down(x, y);
        s.pointer_up(x, y);
        s.key(Key::Char('a'));
        let m = msgs(&mut s);
        assert_eq!(m, [ToApp::Pointer { x: x as u16, y: y as u16, down: true }, ToApp::Pointer { x: x as u16, y: y as u16, down: false }, ToApp::Key(Key::Char('a'))]);
        assert!(!s.browser.editing && s.browser.input.is_empty(), "nada chegou ao navegador interno");
        // pedido de teclado na tela vindo do processo
        s.web_event(wp::FromApp::Keyboard(true));
        assert!(s.osk_open());
        // X: o processo decide (fecha a aba); com uma aba só ele pede para fechar a janela
        let c = win::chrome_rects(s.w as f32, s.u).2;
        s.pointer_down(c.cx(), c.cy()); s.pointer_up(c.cx(), c.cy());
        assert_eq!(msgs(&mut s), [ToApp::CloseStep]);
        s.web_event(wp::FromApp::CloseWindow);
        for _ in 0..60 { s.update(1.0 / 60.0); }
        // C3.188: janela fechada, o processo fica estacionado (escondido) em vez de morrer e nascer de novo
        assert_eq!(s.take_web_kill(), None, "janela fechada: o processo fica estacionado");
        assert_eq!(s.web_pid(), Some(77));
        assert!(msgs(&mut s).contains(&ToApp::Visible(false)), "escondido: não desenha");
        // reabrir: o mesmo processo, sem lançar outro
        s.win_open(AppId::Web, Rect::new(10.0, 10.0, 40.0, 40.0));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        assert!(!s.take_web_launch(), "reabrir não cria outro processo");
        assert!(msgs(&mut s).contains(&ToApp::Visible(true)));
        // fechado por mais de 10 minutos: aí sim é encerrado
        s.web_event(wp::FromApp::CloseWindow);
        for _ in 0..((PARK_MAX * 10.0) as usize + 20) { s.update(0.1); }
        assert_eq!(s.take_web_kill(), Some(77), "estacionado por 10 min: encerrado");
        assert!(s.web_pid().is_none());
    }

    /// C3.190: app escondido fica pausado: sem pulso, nunca "não está respondendo"; ao voltar, pulso na hora.
    #[test]
    fn c3190_hidden_app_is_paused_without_pings_and_wakes_at_once() {
        let mut r = AppRemote { on: true, ..Default::default() };
        let size = (800, 600, 1.0);
        assert!(r.tick(true, true, 0.0, size, 0));
        assert!(r.take_launch());
        r.started(5, 0.0);
        let mut f = alloc::vec![0u32; 4 * 4];
        assert!(r.put_frame(0.1, 4, 4, 4, 0, 4, &mut f));
        r.tick(true, true, 0.2, size, 0);
        r.take_messages();
        // escondido por 30 s sem responder nada: nenhum pulso, continua "rodando"
        let mut t = 0.2;
        let mut pings = 0;
        let mut sent_hidden = false;
        while t < 30.0 {
            t += 0.1;
            r.tick(true, false, t, size, 0);
            for (k, p) in r.take_messages() {
                match ToApp::decode(k, &p) { Some(ToApp::Ping(_)) => pings += 1, Some(ToApp::Visible(false)) => sent_hidden = true, _ => {} }
            }
        }
        assert!(sent_hidden, "o app soube que ficou escondido");
        assert_eq!(pings, 0, "escondido: sem pulso (o app pausado nao acorda a toa)");
        assert_eq!(r.state, RemoteState::Running, "pausado nao e 'nao esta respondendo'");
        // volta para a frente: Visible(true) e pulso na mesma volta; o prazo recomeca agora
        r.tick(true, true, t, size, 0);
        let m: Vec<_> = r.take_messages().iter().filter_map(|(k, p)| ToApp::decode(*k, p)).collect();
        assert!(m.contains(&ToApp::Visible(true)) && m.iter().any(|x| matches!(x, ToApp::Ping(_))), "acorda na hora: {:?}", m);
        r.tick(true, true, t + 1.0, size, 0);
        assert_eq!(r.state, RemoteState::Running, "1 s depois de voltar ainda nao conta atraso");
        r.tick(true, true, t + PONG_LATE + 1.5, size, 0);
        assert_eq!(r.state, RemoteState::Unresponsive, "visivel e calado de verdade: ai sim avisa");
    }

    /// Uma volta da "GUI" e do "processo", ligados só pelo protocolo e por uma superfície (como no aparelho).
    fn pump(host: &mut Shell, app: &mut super::super::WebApp, surf: &mut [u32], side: usize) {
        for (k, p) in host.take_web_messages() {
            match ToApp::decode(k, &p).expect("mensagem válida") {
                ToApp::Config { w, h, unix, .. } => { app.resize(w as usize, h as usize); app.set_time(unix); }
                ToApp::Pointer { x, y, down } => app.pointer(x as f32, y as f32, down),
                ToApp::Key(k) => app.key(k),
                ToApp::CloseStep => app.close_step(),
                ToApp::Ping(n) => host.web_event(wp::FromApp::Pong(n)),
                ToApp::Visible(_) | ToApp::FsDone(_) | ToApp::DrivesChanged | ToApp::Event { .. } => {}
            }
        }
        app.update(1.0 / 60.0);
        let (cv, b) = app.render();
        let (bw, bh, by) = (b.w as usize, b.h as usize, b.y as usize);
        for y in 0..bh { surf[y * side..y * side + bw].copy_from_slice(&cv.px[(by + y) * cv.w..(by + y) * cv.w + bw]); }
        let (k, p) = wp::FromApp::Frame { w: bw as u16, h: bh as u16, stride: side as u16, y0: 0, y1: bh as u16 }.encode();
        if let Some(wp::FromApp::Frame { w, h, stride, y0, y1 }) = wp::FromApp::decode(k, &p) { host.web_frame(w as usize, h as usize, stride as usize, y0 as usize, y1 as usize, surf); }
        for m in app.take_out() { host.web_event(m); }
        host.update(1.0 / 60.0);
        host.render();
    }

    #[test]
    fn c3184_end_to_end_the_interface_and_the_browser_process_through_the_protocol_only() {
        let mut host = Shell::new(1024, 768);
        host.set_web_app_available(true);
        open_web(&mut host);
        assert!(host.take_web_launch());
        host.web_app_started(9);
        host.update(1.0 / 60.0);
        let side = 1024;
        let mut surf = alloc::vec![0u32; side * side];
        let mut app = super::super::WebApp::new(1024, 768);
        for _ in 0..5 { pump(&mut host, &mut app, &mut surf, side); }
        assert_eq!(host.browser.remote.state, RemoteState::Running);
        // o corpo da janela na interface é, pixel a pixel, o corpo do navegador no processo
        let b = win::body_rect(host.w as f32, host.h as f32, host.u);
        let row = b.y as usize + 20;
        assert_eq!(&host.canvas().px[row * 1024..row * 1024 + 1024], &app.shell.canvas().px[row * 1024..row * 1024 + 1024]);
        // toque na barra de endereço da interface: o processo edita e pede o teclado; a interface abre o dela
        let pill = super::super::browser::pill_for_test(&app.shell);
        host.pointer_down(pill.cx(), pill.cy());
        host.pointer_up(pill.cx(), pill.cy());
        pump(&mut host, &mut app, &mut surf, side);
        assert!(app.shell.browser.editing);
        assert!(host.osk_open(), "o teclado de toque é o da interface");
        // as letras do teclado da interface viram digitação no processo
        for c in "wiki".chars() { host.key(Key::Char(c)); }
        pump(&mut host, &mut app, &mut surf, side);
        assert_eq!(app.shell.browser.input, "wiki");
        // a interface gira: o processo acompanha o tamanho novo
        host.set_rotation(1);
        for _ in 0..3 { pump(&mut host, &mut app, &mut surf, side); }
        assert_eq!((app.shell.w, app.shell.h), (768, 1024));
        let b = win::body_rect(host.w as f32, host.h as f32, host.u);
        assert_eq!(host.browser.remote.frame.as_ref().map(|f| (f.w, f.h)), Some((b.w as usize, b.h as usize)));
    }

    #[test]
    fn c3184_a_silent_or_dead_browser_is_reported_and_a_tap_reopens_it() {
        let mut s = Shell::new(1024, 768);
        s.set_web_app_available(true);
        open_web(&mut s);
        assert!(s.take_web_launch());
        s.web_app_started(5);
        let b = win::body_rect(s.w as f32, s.h as f32, s.u);
        s.web_frame(b.w as usize, b.h as usize, 1024, 0, b.h as usize, &alloc::vec![0; 1024 * b.h as usize]);
        // o processo para de responder ao pulso (laço sem fim, por exemplo): a interface continua andando e avisa
        for _ in 0..(5 * 60) { s.update(1.0 / 60.0); }
        assert_eq!(s.browser.remote.state, RemoteState::Unresponsive);
        assert!(msgs(&mut s).iter().filter(|m| matches!(m, ToApp::Ping(_))).count() >= 4, "a interface pulsou a cada segundo");
        s.render();
        // um toque fecha o que travou e abre de novo
        s.pointer_down(b.cx(), b.cy()); s.pointer_up(b.cx(), b.cy());
        assert_eq!(s.take_web_kill(), Some(5));
        s.update(1.0 / 60.0);
        assert!(s.take_web_launch(), "reabre");
        // morreu (pânico, por exemplo): aviso com o motivo, toque reabre
        s.web_app_started(6);
        s.web_app_failed("o processo do navegador terminou".into());
        s.render();
        assert!(matches!(s.browser.remote.state, RemoteState::Dead(_)));
        s.pointer_down(b.cx(), b.cy()); s.pointer_up(b.cx(), b.cy());
        s.update(1.0 / 60.0);
        assert!(s.take_web_launch());
        // sem o pacote, o navegador de sempre (dentro da interface) continua funcionando
        let mut t = Shell::new(1024, 768);
        open_web(&mut t);
        assert!(!t.take_web_launch());
        t.key(Key::Char('x'));
        assert!(t.take_web_messages().is_empty());
        assert_eq!(t.browser.input, "x", "o navegador interno recebe a tecla");
    }
}
