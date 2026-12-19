//! C3.176 — **a GUI como camada de baixo do App Server** (o App Server é o dono da tela).
//!
//! Quando o `app-server` está aberto (a GUI o lança com `CAP_FB`), a GUI não escreve mais a interface no
//! framebuffer: apresenta numa **área** do kernel do tamanho da tela (mesmo formato, mesmo passo), avisa as linhas que
//! mudaram e o servidor compõe a tela: esta camada embaixo, as janelas dos aplicativos por cima. O vídeo continua indo
//! direto à tela, no buraco dele (o servidor não pinta ali: é o overlay), salvo quando uma janela o cobre — o mapa da
//! tela avisa e o vídeo passa a ir pela camada.
//!
//! A entrada continua chegando aqui (os drivers de toque e teclado são da GUI): o mapa diz onde estão as janelas; um
//! toque numa delas (e o arrasto que começou nela) vai ao servidor; o resto é do shell. Se o servidor some, ou a tela
//! muda (resolução, rotação, escala), a GUI retoma a tela e redesenha tudo.
use alloc::string::String;
use fer_window::proto::{ToClient, ToServer, SERVER_PORT};
use fer_window::region::Rect;
use fer_window::screenmap::{Map, Route, Router, Snapshot};
use fer_rt::kernel_kit::{self as kk, Area, Port};

/// Geometria da tela entregue: (largura, altura, passo em pixels, deslocamento na abertura em bytes).
pub type Geometry = (usize, usize, usize, usize);

pub struct DeskClient {
    server: Port,
    _reply: Port,
    layer: Area,
    map: Area,
    pub geom: Geometry,
    router: Router,
    snap: Snapshot,
    overlay: Option<(usize, usize, usize, usize)>,
    fmt: (u8, u8, u8, u32),
    last_alive: u64,
    pub frames_damaged: u64,
    /// C22.8: quadros com dano por retângulo e pixels de dano somados (para o teste do compositor).
    pub rect_frames: u64,
    pub damage_px: u64,
    /// C18: mensagens que nao couberam na porta do servidor (ela estava cheia): vao na proxima volta. A interface nunca
    /// espera o servidor (antes cada movimento do ponteiro podia esperar ate 20 ms pela porta).
    outbox: alloc::collections::VecDeque<ToServer>,
    /// Quantas mensagens foram descartadas porque a fila local encheu (servidor parado).
    pub dropped: u64,
}

/// Teto da fila local para o App Server.
const DESK_OUTBOX: usize = 256;

impl DeskClient {
    /// Entrega a tela ao servidor. `Err` = não há servidor, ele recusou (sem `CAP_FB`) ou faltou recurso.
    pub fn attach(geom: Geometry, fmt: (u8, u8, u8, u32)) -> Result<DeskClient, String> {
        let (w, h, pitch, fb_off) = geom;
        if w == 0 || h == 0 || pitch < w || w > u16::MAX as usize || h > u16::MAX as usize || pitch > u16::MAX as usize { return Err("geometria".into()); }
        let server = Port::find(SERVER_PORT).map_err(|_| String::from("sem App Server"))?;
        let reply = Port::create(16, "fer:gui:tela").map_err(|e| alloc::format!("porta: {:?}", e))?;
        let pages = (pitch * h * 4).div_ceil(kk::PAGE_SIZE) as u32;
        let layer = Area::create("fer:gui:camada", pages, kk::B_READ_AREA | kk::B_WRITE_AREA | kk::B_CLONEABLE_AREA).map_err(|e| alloc::format!("area da camada: {:?}", e))?;
        let m = ToServer::DesktopAttach { reply: reply.id(), area: layer.id(), w: w as u16, h: h as u16, stride: pitch as u16, fb_off: fb_off as u32, fb_pitch: pitch as u16, red: fmt.0, green: fmt.1, blue: fmt.2, bright: fmt.3 as u16 };
        let (c, b, n) = m.encode();
        server.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 200_000).map_err(|e| alloc::format!("pedido: {:?}", e))?;
        let mut buf = [0u8; 96];
        let deadline = kk::system_time() + 500_000;
        let map_id = loop {
            let (code, len) = reply.read_etc(&mut buf, kk::B_ABSOLUTE_TIMEOUT, deadline).map_err(|e| alloc::format!("sem resposta: {:?}", e))?;
            match ToClient::decode(code, &buf[..len.min(buf.len())]) {
                Some(ToClient::DesktopAttached { map }) => break map,
                Some(ToClient::Error { code }) => return Err(alloc::format!("o servidor recusou ({})", code)),
                _ => {}
            }
        };
        let map = Area::clone_from("fer:gui:mapa", map_id, kk::B_READ_AREA).map_err(|e| alloc::format!("mapa: {:?}", e))?;
        let mut d = DeskClient { server, _reply: reply, layer, map, geom, router: Router::default(), snap: Snapshot::default(), overlay: None, fmt, last_alive: 0, frames_damaged: 0, rect_frames: 0, damage_px: 0, outbox: Default::default(), dropped: 0 };
        d.refresh();
        Ok(d)
    }

    /// A camada (passo = o da tela): `(ponteiro, pixels)`.
    pub fn layer(&mut self) -> (*mut u32, usize) { (self.layer.address() as *mut u32, self.geom.2 * self.geom.1) }

    /// Entra na fila e vai o que couber agora (escrita sem espera: timeout 0).
    fn send(&mut self, m: ToServer) {
        // movimento do ponteiro com os mesmos botoes: so o ultimo importa (uma rajada nao enche a fila)
        if let ToServer::InputPointer { buttons, .. } = m {
            if let Some(ToServer::InputPointer { buttons: b, .. }) = self.outbox.back() { if *b == buttons { self.outbox.pop_back(); } }
        }
        if self.outbox.len() >= DESK_OUTBOX { self.outbox.pop_front(); self.dropped += 1; }
        self.outbox.push_back(m);
        self.flush();
    }
    /// Manda o que couber na porta do servidor, sem esperar. Chamar a cada volta.
    pub fn flush(&mut self) {
        while let Some(m) = self.outbox.front() {
            let (c, b, n) = m.encode();
            match self.server.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 0) {
                Ok(()) => { self.outbox.pop_front(); }
                Err(_) => return, // cheia (ou o servidor sumiu: `alive` percebe e a GUI retoma a tela)
            }
        }
    }

    /// Linhas `y0..y1` da camada mudaram.
    pub fn damage(&mut self, y0: usize, y1: usize) {
        if y1 <= y0 { return; }
        self.frames_damaged += 1;
        self.send(ToServer::DesktopDamage { y0: y0.min(u16::MAX as usize) as u16, y1: y1.min(u16::MAX as usize) as u16 });
    }
    /// Onde o vídeo vai direto à tela (o servidor não pinta ali). Só manda quando muda.
    pub fn set_overlay(&mut self, r: Option<(usize, usize, usize, usize)>) {
        if r == self.overlay { return; }
        self.overlay = r;
        let r = r.map_or(Rect::default(), |(x, y, w, h)| Rect::new(x as i32, y as i32, w as i32, h as i32));
        self.send(ToServer::DesktopOverlay { r });
    }
    /// Ordem de cor e brilho por software da tela (as janelas dos aplicativos ficam iguais ao resto).
    pub fn set_format(&mut self, fmt: (u8, u8, u8, u32)) {
        if fmt == self.fmt { return; }
        self.fmt = fmt;
        self.send(ToServer::DesktopFormat { red: fmt.0, green: fmt.1, blue: fmt.2, bright: fmt.3 as u16 });
    }

    /// Relê o mapa da tela (sem syscall: memória compartilhada).
    pub fn refresh(&mut self) {
        // SEGURANCA: o mapa e uma area de uma pagina mapeada enquanto `self.map` vive
        let m = unsafe { Map::from_ptr(self.map.address() as *mut u32) };
        self.snap = m.read_retry();
    }
    pub fn overlay_covered(&self) -> bool { self.snap.overlay_covered() }
    /// C22.8: o servidor está sem janelas de aplicativo: a GUI apresenta direto na tela (sem a cópia da camada).
    pub fn direct(&self) -> bool { self.snap.direct() }
    /// C22.8: só o retângulo que mudou na camada.
    pub fn damage_rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize) {
        if x1 <= x0 || y1 <= y0 { return; }
        self.frames_damaged += 1;
        self.rect_frames += 1;
        self.damage_px += ((x1 - x0) * (y1 - y0)) as u64;
        let c = |v: usize| v.min(u16::MAX as usize) as u16;
        self.send(ToServer::DesktopDamageRect { x0: c(x0), y0: c(y0), x1: c(x1), y1: c(y1) });
    }

    /// Ponteiro em coordenadas da tela. `true` = foi para o servidor (o shell não vê este evento).
    pub fn route_pointer(&mut self, x: f32, y: f32, buttons: u8) -> bool {
        self.refresh();
        let (xi, yi) = (x as i32, y as i32);
        match self.router.pointer(&self.snap, xi, yi, buttons) {
            Route::Server => { self.send(ToServer::InputPointer { x: xi.clamp(-32768, 32767) as i16, y: yi.clamp(-32768, 32767) as i16, buttons }); true }
            Route::ShellUnfocus => { self.send(ToServer::DesktopUnfocus); false }
            Route::Shell => false,
        }
    }
    /// Tecla: vai ao servidor se o foco está numa janela de aplicativo (ou um arrasto está preso nela).
    pub fn route_key(&mut self, code: u16, pressed: bool) -> bool {
        self.refresh();
        if !(self.snap.owner() && self.snap.app_focus()) { return false; }
        self.send(ToServer::InputKey { code, pressed });
        true
    }

    /// O servidor ainda está de pé e dono da tela? (confere a porta a cada 200 ms; o mapa, sempre)
    pub fn alive(&mut self, now_ms: u64) -> bool {
        self.refresh();
        if !self.snap.owner() { return false; }
        if now_ms.saturating_sub(self.last_alive) >= 200 {
            self.last_alive = now_ms;
            if self.server.count().is_err() { return false; }
        }
        true
    }
}

impl Drop for DeskClient {
    fn drop(&mut self) {
        // o pedido de saida vale esperar um pouco (uma vez so, na troca de dono da tela)
        let (c, b, n) = ToServer::DesktopDetach.encode();
        let _ = self.server.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 20_000);
    }
}
