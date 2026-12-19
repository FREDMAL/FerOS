//! Protocolo do App Server nas portas do kernel. Tudo assíncrono: o cliente nunca espera o servidor desenhar e o
//! servidor nunca espera um cliente (escreve com prazo zero; fila cheia = o evento de movimento é descartado, como o
//! BeOS fazia com `B_MOUSE_MOVED` acumulados).
//!
//! | sentido | código | conteúdo |
//! |---|---|---|
//! | cliente → servidor | `AS_CREATE_WINDOW` | porta de resposta, área do buffer, largura, altura, passo, borda da aba, título |
//! | cliente → servidor | `AS_INVALIDATE` | janela, retângulo redesenhado |
//! | cliente → servidor | `AS_SET_TITLE` / `AS_SET_TAB` / `AS_CLOSE_WINDOW` | janela, … |
//! | servidor → cliente | `AS_WINDOW_CREATED` / `AS_ERROR` | id da janela / código |
//! | servidor → cliente | `AS_MOUSE` / `AS_KEY` / `AS_QUIT_REQUESTED` / `AS_FRAME_RESIZED` / `AS_ACTIVATED` | evento |
use crate::desktop::{clip_title, Edge};
use crate::region::Rect;
use alloc::string::String;

pub const SERVER_PORT: &str = "fer:app_server";
pub const MAX_TITLE: usize = 48;
pub const MAX_MSG: usize = 80;

pub const AS_CREATE_WINDOW: i32 = 0x4153_0001;
pub const AS_INVALIDATE: i32 = 0x4153_0002;
pub const AS_SET_TITLE: i32 = 0x4153_0003;
pub const AS_CLOSE_WINDOW: i32 = 0x4153_0004;
pub const AS_SET_TAB: i32 = 0x4153_0005;
/// C3.176: a GUI entrega a tela ao servidor (camada de baixo numa área + onde fica a imagem na abertura).
pub const AS_DESKTOP_ATTACH: i32 = 0x4153_0010;
pub const AS_DESKTOP_DAMAGE: i32 = 0x4153_0011;
pub const AS_DESKTOP_OVERLAY: i32 = 0x4153_0012;
pub const AS_DESKTOP_FORMAT: i32 = 0x4153_0013;
pub const AS_DESKTOP_DETACH: i32 = 0x4153_0014;
pub const AS_DESKTOP_UNFOCUS: i32 = 0x4153_0015;
pub const AS_INPUT_POINTER: i32 = 0x4153_0016;
pub const AS_INPUT_KEY: i32 = 0x4153_0017;
/// C22.8: dano por retângulo (antes só faixa de linhas).
pub const AS_DESKTOP_DAMAGE_RECT: i32 = 0x4153_0018;
/// Interno: a thread da janela pinta a parte dela deste quadro.
pub const AS_SW_DRAW: i32 = 0x4153_0020;
pub const AS_SW_QUIT: i32 = 0x4153_0021;
pub const AS_WINDOW_CREATED: i32 = 0x4153_8001;
pub const AS_ERROR: i32 = 0x4153_8002;
pub const AS_MOUSE: i32 = 0x4153_8010;
pub const AS_KEY: i32 = 0x4153_8011;
pub const AS_QUIT_REQUESTED: i32 = 0x4153_8012;
pub const AS_FRAME_RESIZED: i32 = 0x4153_8013;
pub const AS_ACTIVATED: i32 = 0x4153_8014;
pub const AS_DESKTOP_ATTACHED: i32 = 0x4153_8020;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToServer {
    CreateWindow { reply: i32, area: i32, w: u16, h: u16, stride: u16, edge: Edge, title: String },
    Invalidate { win: u32, r: Rect },
    SetTitle { win: u32, title: String },
    SetTab { win: u32, edge: Edge, off: i16 },
    CloseWindow { win: u32 },
    /// `fb_off`: bytes a partir do início da abertura mapeada (`FB_BASE`) onde começa a imagem que o painel mostra.
    DesktopAttach { reply: i32, area: i32, w: u16, h: u16, stride: u16, fb_off: u32, fb_pitch: u16, red: u8, green: u8, blue: u8, bright: u16 },
    DesktopDamage { y0: u16, y1: u16 },
    /// C22.8: o retângulo `x0..x1` x `y0..y1` da camada mudou (o servidor copia só ele).
    DesktopDamageRect { x0: u16, y0: u16, x1: u16, y1: u16 },
    /// Retângulo do vídeo que a GUI escreve direto na tela (`w == 0`: nenhum).
    DesktopOverlay { r: Rect },
    DesktopFormat { red: u8, green: u8, blue: u8, bright: u16 },
    DesktopDetach,
    DesktopUnfocus,
    InputPointer { x: i16, y: i16, buttons: u8 },
    InputKey { code: u16, pressed: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToClient {
    /// C3.176: `port` = a porta da thread desta janela no servidor (`ServerWindow`); 0 = mande tudo à porta do servidor.
    WindowCreated { win: u32, port: i32 },
    /// A tela foi aceita; `map` = área do mapa da tela (clonar só para leitura).
    DesktopAttached { map: i32 },
    Error { code: i32 },
    Mouse { win: u32, x: i16, y: i16, buttons: u8, transit: u8 },
    Key { win: u32, code: u16, pressed: bool },
    QuitRequested { win: u32 },
    FrameResized { win: u32, w: u16, h: u16 },
    Activated { win: u32, on: bool },
}

struct W { b: [u8; MAX_MSG], n: usize }
impl W {
    fn new() -> W { W { b: [0; MAX_MSG], n: 0 } }
    fn put(&mut self, d: &[u8]) -> &mut W { let k = d.len().min(MAX_MSG - self.n); self.b[self.n..self.n + k].copy_from_slice(&d[..k]); self.n += k; self }
    fn i32(&mut self, v: i32) -> &mut W { self.put(&v.to_le_bytes()) }
    fn u32(&mut self, v: u32) -> &mut W { self.put(&v.to_le_bytes()) }
    fn u16(&mut self, v: u16) -> &mut W { self.put(&v.to_le_bytes()) }
    fn i16(&mut self, v: i16) -> &mut W { self.put(&v.to_le_bytes()) }
    fn u8(&mut self, v: u8) -> &mut W { self.put(&[v]) }
    fn done(&self) -> ([u8; MAX_MSG], usize) { (self.b, self.n) }
}
struct R<'a> { p: &'a [u8], i: usize }
impl R<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> { let s = self.p.get(self.i..self.i + n)?; self.i += n; Some(s) }
    fn i32(&mut self) -> Option<i32> { self.take(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])) }
    fn u32(&mut self) -> Option<u32> { self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) }
    fn u16(&mut self) -> Option<u16> { self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]])) }
    fn i16(&mut self) -> Option<i16> { self.take(2).map(|b| i16::from_le_bytes([b[0], b[1]])) }
    fn u8(&mut self) -> Option<u8> { self.take(1).map(|b| b[0]) }
    fn rest_str(&mut self) -> String { let s = &self.p[self.i.min(self.p.len())..]; self.i = self.p.len(); clip_title(core::str::from_utf8(s).unwrap_or("?")) }
}

impl ToServer {
    pub fn encode(&self) -> (i32, [u8; MAX_MSG], usize) {
        let mut w = W::new();
        let code = match self {
            ToServer::CreateWindow { reply, area, w: ww, h, stride, edge, title } => { w.i32(*reply).i32(*area).u16(*ww).u16(*h).u16(*stride).u8(edge.code()).put(clip_title(title).as_bytes()); AS_CREATE_WINDOW }
            ToServer::Invalidate { win, r } => { w.u32(*win).i16(r.x as i16).i16(r.y as i16).i16(r.w as i16).i16(r.h as i16); AS_INVALIDATE }
            ToServer::SetTitle { win, title } => { w.u32(*win).put(clip_title(title).as_bytes()); AS_SET_TITLE }
            ToServer::SetTab { win, edge, off } => { w.u32(*win).u8(edge.code()).i16(*off); AS_SET_TAB }
            ToServer::CloseWindow { win } => { w.u32(*win); AS_CLOSE_WINDOW }
            ToServer::DesktopAttach { reply, area, w: ww, h, stride, fb_off, fb_pitch, red, green, blue, bright } => {
                w.i32(*reply).i32(*area).u16(*ww).u16(*h).u16(*stride).u32(*fb_off).u16(*fb_pitch).u8(*red).u8(*green).u8(*blue).u16(*bright); AS_DESKTOP_ATTACH }
            ToServer::DesktopDamage { y0, y1 } => { w.u16(*y0).u16(*y1); AS_DESKTOP_DAMAGE }
            ToServer::DesktopDamageRect { x0, y0, x1, y1 } => { w.u16(*x0).u16(*y0).u16(*x1).u16(*y1); AS_DESKTOP_DAMAGE_RECT }
            ToServer::DesktopOverlay { r } => { w.i16(r.x as i16).i16(r.y as i16).i16(r.w as i16).i16(r.h as i16); AS_DESKTOP_OVERLAY }
            ToServer::DesktopFormat { red, green, blue, bright } => { w.u8(*red).u8(*green).u8(*blue).u16(*bright); AS_DESKTOP_FORMAT }
            ToServer::DesktopDetach => AS_DESKTOP_DETACH,
            ToServer::DesktopUnfocus => AS_DESKTOP_UNFOCUS,
            ToServer::InputPointer { x, y, buttons } => { w.i16(*x).i16(*y).u8(*buttons); AS_INPUT_POINTER }
            ToServer::InputKey { code, pressed } => { w.u16(*code).u8(*pressed as u8); AS_INPUT_KEY }
        };
        let (b, n) = w.done();
        (code, b, n)
    }
    pub fn decode(code: i32, p: &[u8]) -> Option<ToServer> {
        let mut r = R { p, i: 0 };
        Some(match code {
            AS_CREATE_WINDOW => ToServer::CreateWindow { reply: r.i32()?, area: r.i32()?, w: r.u16()?, h: r.u16()?, stride: r.u16()?, edge: Edge::from_code(r.u8()?), title: r.rest_str() },
            AS_INVALIDATE => ToServer::Invalidate { win: r.u32()?, r: Rect::new(r.i16()? as i32, r.i16()? as i32, r.i16()? as i32, r.i16()? as i32) },
            AS_SET_TITLE => ToServer::SetTitle { win: r.u32()?, title: r.rest_str() },
            AS_SET_TAB => ToServer::SetTab { win: r.u32()?, edge: Edge::from_code(r.u8()?), off: r.i16()? },
            AS_CLOSE_WINDOW => ToServer::CloseWindow { win: r.u32()? },
            AS_DESKTOP_ATTACH => ToServer::DesktopAttach { reply: r.i32()?, area: r.i32()?, w: r.u16()?, h: r.u16()?, stride: r.u16()?, fb_off: r.u32()?, fb_pitch: r.u16()?, red: r.u8()?, green: r.u8()?, blue: r.u8()?, bright: r.u16()? },
            AS_DESKTOP_DAMAGE => ToServer::DesktopDamage { y0: r.u16()?, y1: r.u16()? },
            AS_DESKTOP_DAMAGE_RECT => ToServer::DesktopDamageRect { x0: r.u16()?, y0: r.u16()?, x1: r.u16()?, y1: r.u16()? },
            AS_DESKTOP_OVERLAY => ToServer::DesktopOverlay { r: Rect::new(r.i16()? as i32, r.i16()? as i32, r.i16()? as i32, r.i16()? as i32) },
            AS_DESKTOP_FORMAT => ToServer::DesktopFormat { red: r.u8()?, green: r.u8()?, blue: r.u8()?, bright: r.u16()? },
            AS_DESKTOP_DETACH => ToServer::DesktopDetach,
            AS_DESKTOP_UNFOCUS => ToServer::DesktopUnfocus,
            AS_INPUT_POINTER => ToServer::InputPointer { x: r.i16()?, y: r.i16()?, buttons: r.u8()? },
            AS_INPUT_KEY => ToServer::InputKey { code: r.u16()?, pressed: r.u8()? != 0 },
            _ => return None,
        })
    }
}

impl ToClient {
    pub fn encode(&self) -> (i32, [u8; MAX_MSG], usize) {
        let mut w = W::new();
        let code = match *self {
            ToClient::WindowCreated { win, port } => { w.u32(win).i32(port); AS_WINDOW_CREATED }
            ToClient::DesktopAttached { map } => { w.i32(map); AS_DESKTOP_ATTACHED }
            ToClient::Error { code } => { w.i32(code); AS_ERROR }
            ToClient::Mouse { win, x, y, buttons, transit } => { w.u32(win).i16(x).i16(y).u8(buttons).u8(transit); AS_MOUSE }
            ToClient::Key { win, code, pressed } => { w.u32(win).u16(code).u8(pressed as u8); AS_KEY }
            ToClient::QuitRequested { win } => { w.u32(win); AS_QUIT_REQUESTED }
            ToClient::FrameResized { win, w: ww, h } => { w.u32(win).u16(ww).u16(h); AS_FRAME_RESIZED }
            ToClient::Activated { win, on } => { w.u32(win).u8(on as u8); AS_ACTIVATED }
        };
        let (b, n) = w.done();
        (code, b, n)
    }
    pub fn decode(code: i32, p: &[u8]) -> Option<ToClient> {
        let mut r = R { p, i: 0 };
        Some(match code {
            AS_WINDOW_CREATED => ToClient::WindowCreated { win: r.u32()?, port: r.i32().unwrap_or(0) },
            AS_DESKTOP_ATTACHED => ToClient::DesktopAttached { map: r.i32()? },
            AS_ERROR => ToClient::Error { code: r.i32()? },
            AS_MOUSE => ToClient::Mouse { win: r.u32()?, x: r.i16()?, y: r.i16()?, buttons: r.u8()?, transit: r.u8()? },
            AS_KEY => ToClient::Key { win: r.u32()?, code: r.u16()?, pressed: r.u8()? != 0 },
            AS_QUIT_REQUESTED => ToClient::QuitRequested { win: r.u32()? },
            AS_FRAME_RESIZED => ToClient::FrameResized { win: r.u32()?, w: r.u16()?, h: r.u16()? },
            AS_ACTIVATED => ToClient::Activated { win: r.u32()?, on: r.u8()? != 0 },
            _ => return None,
        })
    }
    /// Movimento com o botão apertado pode ser descartado se a fila do cliente estiver cheia; o resto não.
    pub fn droppable(&self) -> bool { matches!(self, ToClient::Mouse { transit: 1, .. }) }
}

/// Evento da pilha de janelas → mensagem para o dono (`None` = o dono é o próprio servidor).
pub fn event_for(o: &crate::desktop::Out) -> (i32, ToClient) {
    use crate::desktop::Out;
    match *o {
        Out::Mouse { id, owner, x, y, buttons, transit } => (owner, ToClient::Mouse { win: id, x: x.clamp(-32768, 32767) as i16, y: y.clamp(-32768, 32767) as i16, buttons, transit }),
        Out::Key { id, owner, code, pressed } => (owner, ToClient::Key { win: id, code, pressed }),
        Out::QuitRequested { id, owner } => (owner, ToClient::QuitRequested { win: id }),
        Out::Resized { id, owner, w, h } => (owner, ToClient::FrameResized { win: id, w: w as u16, h: h as u16 }),
        Out::Activated { id, owner, on } => (owner, ToClient::Activated { win: id, on }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    #[test]
    fn every_message_round_trips_and_titles_are_clipped_on_char_boundaries() {
        let long = "Janela de demonstração com um título comprido demais para a aba";
        let to_s = vec![
            ToServer::CreateWindow { reply: 7, area: 9, w: 640, h: 400, stride: 640, edge: Edge::Left, title: "Demonstração".into() },
            ToServer::Invalidate { win: 3, r: Rect::new(1, 2, 30, 40) },
            ToServer::SetTitle { win: 3, title: long.into() },
            ToServer::SetTab { win: 3, edge: Edge::Bottom, off: 25 },
            ToServer::CloseWindow { win: 3 },
            ToServer::DesktopAttach { reply: 4, area: 5, w: 1800, h: 1200, stride: 1800, fb_off: 0x40_0000, fb_pitch: 1856, red: 16, green: 8, blue: 0, bright: 200 },
            ToServer::DesktopDamage { y0: 10, y1: 900 },
            ToServer::DesktopDamageRect { x0: 5, y0: 10, x1: 300, y1: 40 },
            ToServer::DesktopOverlay { r: Rect::new(0, 94, 1800, 1012) },
            ToServer::DesktopFormat { red: 0, green: 8, blue: 16, bright: 256 },
            ToServer::DesktopDetach, ToServer::DesktopUnfocus,
            ToServer::InputPointer { x: 1799, y: -2, buttons: 1 },
            ToServer::InputKey { code: 0x1C, pressed: false },
        ];
        for m in to_s {
            let (c, b, n) = m.encode();
            let back = ToServer::decode(c, &b[..n]).unwrap();
            if let ToServer::SetTitle { title, .. } = &back { assert!(title.len() <= MAX_TITLE && long.starts_with(title.as_str())); } else { assert_eq!(back, m); }
        }
        assert_eq!(ToClient::decode(AS_WINDOW_CREATED, &7u32.to_le_bytes()), Some(ToClient::WindowCreated { win: 7, port: 0 }), "servidor antigo");
        for m in [ToClient::WindowCreated { win: 1, port: 9 }, ToClient::DesktopAttached { map: 12 }, ToClient::Error { code: -12 }, ToClient::Mouse { win: 1, x: -3, y: 9, buttons: 1, transit: 2 },
                  ToClient::Key { win: 1, code: 0x1C, pressed: true }, ToClient::QuitRequested { win: 2 }, ToClient::FrameResized { win: 2, w: 300, h: 200 }, ToClient::Activated { win: 2, on: false }] {
            let (c, b, n) = m.encode();
            assert_eq!(ToClient::decode(c, &b[..n]), Some(m));
        }
        assert_eq!(ToServer::decode(AS_INVALIDATE, &[1, 2]), None, "curta demais");
    }
}
