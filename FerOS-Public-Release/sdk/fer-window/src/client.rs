//! Cliente no estilo `BWindow`: a janela é um buffer numa **área** do kernel (o servidor a clona só para leitura) e uma
//! porta de eventos. Desenhar é escrever nos pixels e mandar `invalidate` — sem esperar o servidor.
use crate::desktop::Edge;
use crate::proto::{ToClient, ToServer, SERVER_PORT};
use crate::region::Rect;
use fer_rt::kernel_kit::{self as kk, Area, KitErr, Port};

pub struct Window { server: Port, events: Port, area: Area, pub id: u32, pub w: u32, pub h: u32,
    /// C3.176: porta da thread desta janela no servidor (o `ServerWindow` do BeOS): os pedidos desta janela vão para lá
    /// e não disputam a fila com os das outras. `None` = servidor antigo ou sem thread: vai à porta do servidor.
    window_port: Option<Port> }

impl Window {
    /// Abre uma janela no App Server. `Err` = não há servidor (o aplicativo usa o caminho antigo) ou faltou recurso.
    pub fn open(title: &str, w: u32, h: u32, edge: Edge) -> Result<Window, KitErr> {
        if w == 0 || h == 0 || w > 1280 || h > 1024 { return Err(KitErr::BadValue); }
        let server = Port::find(SERVER_PORT)?;
        let events = Port::create(64, "fer:window")?;
        let bytes = w as usize * h as usize * 4;
        let pages = bytes.div_ceil(kk::PAGE_SIZE) as u32;
        let area = Area::create("fer:window:buffer", pages, kk::B_READ_AREA | kk::B_WRITE_AREA | kk::B_CLONEABLE_AREA)?;
        let m = ToServer::CreateWindow { reply: events.id(), area: area.id(), w: w as u16, h: h as u16, stride: w as u16, edge, title: title.into() };
        let (c, b, n) = m.encode();
        server.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 1_000_000)?;
        // a unica espera do protocolo: o id da janela (ate 1 s)
        let mut buf = [0u8; 96];
        let deadline = kk::system_time() + 1_000_000;
        loop {
            let (code, len) = events.read_etc(&mut buf, kk::B_ABSOLUTE_TIMEOUT, deadline)?;
            match ToClient::decode(code, &buf[..len.min(buf.len())]) {
                Some(ToClient::WindowCreated { win, port }) => {
                    let window_port = (port > 0).then(|| Port::from_id(port));
                    return Ok(Window { server, events, area, id: win, w, h, window_port });
                }
                Some(ToClient::Error { .. }) => return Err(KitErr::NotAllowed),
                _ => continue,
            }
        }
    }

    /// Os pixels da janela (XRGB8888, passo = largura).
    pub fn pixels(&mut self) -> &mut [u32] {
        // SEGURANCA: a area tem pelo menos w*h*4 bytes, mapeada leitura/escrita neste team enquanto `self` vive
        unsafe { core::slice::from_raw_parts_mut(self.area.address() as *mut u32, self.w as usize * self.h as usize) }
    }

    fn send(&self, m: ToServer) {
        let (c, b, n) = m.encode();
        // assincrono: se a fila do servidor estiver cheia por 50 ms, o pedido se perde (o proximo redesenho cobre)
        let to = self.window_port.as_ref().unwrap_or(&self.server);
        if to.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 50_000).is_err() && self.window_port.is_some() {
            // a thread da janela sumiu: o servidor ainda atende pela porta dele
            let _ = self.server.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 50_000);
        }
    }
    pub fn invalidate(&self, r: Rect) { self.send(ToServer::Invalidate { win: self.id, r }); }
    pub fn invalidate_all(&self) { self.invalidate(Rect::new(0, 0, self.w as i32, self.h as i32)); }
    pub fn set_title(&self, t: &str) { self.send(ToServer::SetTitle { win: self.id, title: t.into() }); }
    pub fn set_tab(&self, edge: Edge, off: i16) { self.send(ToServer::SetTab { win: self.id, edge, off }); }

    /// Próximo evento: `timeout_us` = `None` espera sem prazo, `Some(0)` só olha.
    pub fn next_event(&self, timeout_us: Option<u64>) -> Option<ToClient> {
        let mut buf = [0u8; 96];
        let r = match timeout_us { None => self.events.read(&mut buf), Some(t) => self.events.read_etc(&mut buf, kk::B_RELATIVE_TIMEOUT, t) };
        let (code, len) = r.ok()?;
        ToClient::decode(code, &buf[..len.min(buf.len())])
    }
}

impl Drop for Window { fn drop(&mut self) { self.send(ToServer::CloseWindow { win: self.id }); } }
