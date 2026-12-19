//! **Protocolo interface ↔ navegador** (C3.184). O navegador roda num processo próprio (`web-app.fer`): a janela
//! "Navegador" continua sendo da interface (barra, X, animações, cartões, teclado de toque) e o conteúdo vem do
//! processo, por uma superfície compartilhada. Tudo o que passa entre os dois cabe numa mensagem IPC (≤ 64 bytes).
//!
//! Interface → navegador: tamanho da tela e endpoint do serviço de rede (`Config`), toque (`Pointer`, coordenadas do
//! canvas lógico da interface: as duas pontas têm o mesmo layout), teclas (`Key`), o X da janela (`CloseStep`), se a
//! janela está à vista (`Visible`) e o pulso (`Ping`).
//!
//! Navegador → interface: quadro novo na superfície (`Frame`: tamanho do corpo, passo da linha e as linhas que
//! mudaram), resposta ao pulso (`Pong`), pedido do teclado de toque (`Keyboard`), arquivo de mídia para os apps Vídeos
//! ou Música (`OpenMedia`) e "pode fechar a janela" (`CloseWindow`, X com uma aba só).
//!
//! C3.185: o app **Arquivos** em processo próprio usa as mesmas mensagens, mais três: `FsCall` (app → interface: há
//! um pedido de pendrive na caixa de correio da superfície, ver `filesproto`), `FsDone` (interface → app: a resposta
//! está lá) e `DrivesChanged` (interface → app: um pendrive entrou ou saiu).
use crate::keymap::Key;
use alloc::string::String;
use alloc::vec::Vec;

pub const K_CONFIG: u16 = 0xA170;
pub const K_POINTER: u16 = 0xA171;
pub const K_KEY: u16 = 0xA172;
pub const K_CLOSE_STEP: u16 = 0xA173;
pub const K_PING: u16 = 0xA174;
pub const K_VISIBLE: u16 = 0xA175;
pub const K_FS_DONE: u16 = 0xA176;
pub const K_DRIVES: u16 = 0xA177;
/// C3.187: um acontecimento da interface para um app separado (`EV_*`, com um argumento pequeno).
pub const K_EVENT: u16 = 0xA178;
/// Imagens: há uma imagem nova para abrir (o app pede os detalhes pela caixa de correio).
pub const EV_OPEN_PENDING: u8 = 1;
/// Vídeos: anterior (−1) ou próximo (+1) no player da interface.
pub const EV_VIDS_STEP: u8 = 2;
/// Vídeos: a estrela do player (favorito do vídeo que está tocando).
pub const EV_VIDS_FAV: u8 = 3;
/// Vídeos: a interface começou a tocar um vídeo (para os vistos recentemente).
pub const EV_VIDS_PLAYED: u8 = 4;
/// C27.5: um arquivo mudou (excluído): o Vídeos varre de novo.
pub const EV_VIDS_RESCAN: u8 = 5;
/// C27.5: há algo novo copiado em outro app: o Arquivos pega com `CTL_CLIP_TAKE`.
pub const EV_CLIP: u8 = 6;
/// C32: o estilo do sistema (`arg` = `theme::FER` ou `theme::FERSTYLE`): o app separado troca e redesenha tudo.
pub const EV_STYLE: u8 = 7;

pub const K_FRAME: u16 = 0xA180;
pub const K_PONG: u16 = 0xA181;
pub const K_KEYBOARD: u16 = 0xA182;
pub const K_OPEN_MEDIA: u16 = 0xA183;
pub const K_CLOSE_WINDOW: u16 = 0xA184;
pub const K_FS_CALL: u16 = 0xA185;

/// Maior lado da superfície (a superfície é quadrada: serve para a tela em qualquer rotação sem realocar).
pub const MAX_SIDE: u32 = 2048;
const MAX_PATH: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub enum ToApp {
    /// Canvas lógico da interface (`w`×`h`, escala `u` em milésimos), endpoint do serviço de rede (0 = sem rede) e a
    /// hora (unix, s) com o fuso (min).
    Config { w: u16, h: u16, u_milli: u16, net_ep: u32, unix: u64, tz_min: i16 },
    Pointer { x: u16, y: u16, down: bool },
    Key(Key),
    CloseStep,
    Ping(u32),
    Visible(bool),
    /// C3.185: a resposta ao pedido `seq` está na caixa de correio.
    FsDone(u32),
    /// C3.185: a lista de pendrives mudou.
    DrivesChanged,
    /// C3.187: `EV_*`.
    Event { code: u8, arg: i8 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromApp {
    /// Corpo de `w`×`h` pixels na superfície com `stride` pixels por linha; linhas `y0..y1` mudaram.
    Frame { w: u16, h: u16, stride: u16, y0: u16, y1: u16 },
    Pong(u32),
    Keyboard(bool),
    OpenMedia(String),
    CloseWindow,
    /// C3.185: o pedido `seq` está na caixa de correio.
    FsCall(u32),
}

fn key_code(k: Key) -> (u8, u32) {
    match k { Key::Char(c) => (0, c as u32), Key::Backspace => (1, 0), Key::Enter => (2, 0), Key::Escape => (3, 0), Key::Tab => (4, 0), Key::Up => (5, 0), Key::Down => (6, 0), Key::Left => (7, 0), Key::Right => (8, 0) }
}
fn key_of(t: u8, c: u32) -> Option<Key> {
    Some(match t { 0 => Key::Char(char::from_u32(c)?), 1 => Key::Backspace, 2 => Key::Enter, 3 => Key::Escape, 4 => Key::Tab, 5 => Key::Up, 6 => Key::Down, 7 => Key::Left, 8 => Key::Right, _ => return None })
}
fn u16_at(p: &[u8], o: usize) -> u16 { u16::from_le_bytes([p[o], p[o + 1]]) }
fn u32_at(p: &[u8], o: usize) -> u32 { u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]]) }

impl ToApp {
    pub fn encode(&self) -> (u16, Vec<u8>) {
        let mut p = Vec::new();
        let k = match self {
            ToApp::Config { w, h, u_milli, net_ep, unix, tz_min } => {
                p.extend_from_slice(&w.to_le_bytes()); p.extend_from_slice(&h.to_le_bytes()); p.extend_from_slice(&u_milli.to_le_bytes());
                p.extend_from_slice(&net_ep.to_le_bytes()); p.extend_from_slice(&unix.to_le_bytes()); p.extend_from_slice(&tz_min.to_le_bytes());
                K_CONFIG
            }
            ToApp::Pointer { x, y, down } => { p.extend_from_slice(&x.to_le_bytes()); p.extend_from_slice(&y.to_le_bytes()); p.push(*down as u8); K_POINTER }
            ToApp::Key(k) => { let (t, c) = key_code(*k); p.push(t); p.extend_from_slice(&c.to_le_bytes()); K_KEY }
            ToApp::CloseStep => K_CLOSE_STEP,
            ToApp::Ping(s) => { p.extend_from_slice(&s.to_le_bytes()); K_PING }
            ToApp::Visible(v) => { p.push(*v as u8); K_VISIBLE }
            ToApp::FsDone(s) => { p.extend_from_slice(&s.to_le_bytes()); K_FS_DONE }
            ToApp::DrivesChanged => K_DRIVES,
            ToApp::Event { code, arg } => { p.push(*code); p.push(*arg as u8); K_EVENT }
        };
        (k, p)
    }
    pub fn decode(kind: u16, p: &[u8]) -> Option<ToApp> {
        Some(match kind {
            K_CONFIG if p.len() == 20 => {
                let (w, h) = (u16_at(p, 0), u16_at(p, 2));
                if w == 0 || h == 0 || w as u32 > MAX_SIDE || h as u32 > MAX_SIDE { return None; }
                ToApp::Config { w, h, u_milli: u16_at(p, 4), net_ep: u32_at(p, 6), unix: u64::from_le_bytes(p[10..18].try_into().ok()?), tz_min: i16::from_le_bytes([p[18], p[19]]) }
            }
            K_POINTER if p.len() == 5 => ToApp::Pointer { x: u16_at(p, 0), y: u16_at(p, 2), down: p[4] != 0 },
            K_KEY if p.len() == 5 => ToApp::Key(key_of(p[0], u32_at(p, 1))?),
            K_CLOSE_STEP if p.is_empty() => ToApp::CloseStep,
            K_PING if p.len() == 4 => ToApp::Ping(u32_at(p, 0)),
            K_VISIBLE if p.len() == 1 => ToApp::Visible(p[0] != 0),
            K_FS_DONE if p.len() == 4 => ToApp::FsDone(u32_at(p, 0)),
            K_DRIVES if p.is_empty() => ToApp::DrivesChanged,
            K_EVENT if p.len() == 2 => ToApp::Event { code: p[0], arg: p[1] as i8 },
            _ => return None,
        })
    }
}

impl FromApp {
    pub fn encode(&self) -> (u16, Vec<u8>) {
        let mut p = Vec::new();
        let k = match self {
            FromApp::Frame { w, h, stride, y0, y1 } => { for v in [w, h, stride, y0, y1] { p.extend_from_slice(&v.to_le_bytes()); } K_FRAME }
            FromApp::Pong(s) => { p.extend_from_slice(&s.to_le_bytes()); K_PONG }
            FromApp::Keyboard(on) => { p.push(*on as u8); K_KEYBOARD }
            FromApp::OpenMedia(path) => {
                // caminho cortado num limite de caractere (o IPC leva 64 bytes)
                let mut end = path.len().min(MAX_PATH);
                while !path.is_char_boundary(end) { end -= 1; }
                p.extend_from_slice(&path.as_bytes()[..end]);
                K_OPEN_MEDIA
            }
            FromApp::CloseWindow => K_CLOSE_WINDOW,
            FromApp::FsCall(s) => { p.extend_from_slice(&s.to_le_bytes()); K_FS_CALL }
        };
        (k, p)
    }
    pub fn decode(kind: u16, p: &[u8]) -> Option<FromApp> {
        Some(match kind {
            K_FRAME if p.len() == 10 => {
                let (w, h, stride, y0, y1) = (u16_at(p, 0), u16_at(p, 2), u16_at(p, 4), u16_at(p, 6), u16_at(p, 8));
                if w == 0 || h == 0 || stride < w || stride as u32 > MAX_SIDE || h as u32 > MAX_SIDE || y0 > y1 || y1 > h { return None; }
                FromApp::Frame { w, h, stride, y0, y1 }
            }
            K_PONG if p.len() == 4 => FromApp::Pong(u32_at(p, 0)),
            K_KEYBOARD if p.len() == 1 => FromApp::Keyboard(p[0] != 0),
            K_OPEN_MEDIA if !p.is_empty() && p.len() <= MAX_PATH => {
                let s = core::str::from_utf8(p).ok()?;
                if !s.starts_with('/') || s.contains("..") || s.chars().any(|c| c.is_control()) { return None; }
                FromApp::OpenMedia(s.into())
            }
            K_CLOSE_WINDOW if p.is_empty() => FromApp::CloseWindow,
            K_FS_CALL if p.len() == 4 => FromApp::FsCall(u32_at(p, 0)),
            _ => return None,
        })
    }
    pub fn is_web_kind(kind: u16) -> bool { (K_FRAME..=K_FS_CALL).contains(&kind) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips_and_fits_in_ipc() {
        let to = [
            ToApp::Config { w: 1800, h: 1200, u_milli: 1500, net_ep: 7, unix: 1_794_744_000, tz_min: -240 },
            ToApp::Pointer { x: 900, y: 1100, down: true }, ToApp::Key(Key::Char('ç')), ToApp::Key(Key::Backspace), ToApp::Key(Key::Right),
            ToApp::CloseStep, ToApp::Ping(42), ToApp::Visible(false), ToApp::FsDone(7), ToApp::DrivesChanged, ToApp::Event { code: EV_VIDS_STEP, arg: -1 },
        ];
        for m in to { let (k, p) = m.encode(); assert!(p.len() <= 64); assert_eq!(ToApp::decode(k, &p), Some(m)); }
        let from = [
            FromApp::Frame { w: 1800, h: 1118, stride: 1800, y0: 10, y1: 400 }, FromApp::Pong(42), FromApp::Keyboard(true),
            FromApp::OpenMedia("/downloads/clipe.mp4".into()), FromApp::CloseWindow, FromApp::FsCall(9),
        ];
        for m in from { let (k, p) = m.encode(); assert!(p.len() <= 64); assert!(FromApp::is_web_kind(k)); assert_eq!(FromApp::decode(k, &p), Some(m)); }
    }

    #[test]
    fn hostile_messages_are_refused() {
        assert_eq!(FromApp::decode(K_FRAME, &FromApp::Frame { w: 10, h: 10, stride: 5, y0: 0, y1: 10 }.encode().1), None, "passo menor que a largura");
        assert_eq!(FromApp::decode(K_FRAME, &FromApp::Frame { w: 10, h: 10, stride: 10, y0: 5, y1: 11 }.encode().1), None, "linhas fora do corpo");
        assert_eq!(FromApp::decode(K_FRAME, &FromApp::Frame { w: 10, h: 3000, stride: 10, y0: 0, y1: 1 }.encode().1), None);
        assert_eq!(FromApp::decode(K_OPEN_MEDIA, b"/downloads/../sistema"), None, "sem subir de pasta");
        assert_eq!(FromApp::decode(K_OPEN_MEDIA, b"relativo.mp4"), None);
        assert_eq!(ToApp::decode(K_KEY, &[0, 0, 0xD8, 0, 0]), None, "caractere inválido");
        assert_eq!(ToApp::decode(K_CONFIG, &[0; 20]), None, "tela vazia");
        // caminho longo cortado sem partir um caractere
        let long = alloc::format!("/downloads/{}", "é".repeat(40));
        let (k, p) = FromApp::OpenMedia(long).encode();
        assert!(p.len() <= MAX_PATH && FromApp::decode(k, &p).is_some());
    }
}
