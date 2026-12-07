//! C3.164: protocolo IPC de controle, superfícies e entrada para aplicativos `.fer`.
//! Mensagens pequenas (<=64 bytes); o kernel fornece o endpoint remetente autenticado.
use alloc::string::String;
pub const VERSION: u8 = 1;
pub const KIND_HELLO: u16 = 0xA161;
pub const KIND_TITLE: u16 = 0xA162;
pub const KIND_CLOSE_REQUEST: u16 = 0xA163;
pub const KIND_SURFACE: u16 = 0xA164;
pub const KIND_POINTER: u16 = 0xA165;
pub const KIND_KEY: u16 = 0xA166;
pub const KIND_SURFACE_PRESENT: u16 = 0xA167;
/// C3.185.1: interface → app, logo depois de lançar: "eu sou o seu pai" (o kernel carimba o endpoint de quem mandou).
pub const KIND_PARENT: u16 = 0xA168;
/// Máscara de envio para lançar um app: bit 0 = "pode falar com o pai" (o kernel liga o app ao endpoint de verdade
/// da interface). O endpoint fixo `PARENT_ENDPOINT` não é o dela: pedi-lo dava `Kernel(-1)` (EPERM).
pub const TO_PARENT: u32 = 1;
pub const PARENT_ENDPOINT: u32 = 2;
/// C3.185: o endpoint de verdade do processo-pai. O kernel numera a interface na partida (3 em diante), então um filho
/// lançado com "pode falar com o pai" (máscara 1) aprende o número pela primeira mensagem que recebe dela e o guarda
/// aqui. Padrão: `PARENT_ENDPOINT`.
static PARENT_EP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(PARENT_ENDPOINT);
static LEARNED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Quanto esperar o "eu sou o seu pai" no primeiro envio (o app pode rodar antes de a interface mandar).
#[cfg(not(test))]
const LEARN_MS: u64 = 3000;
pub fn set_parent_endpoint(ep: u32) {
    if ep != 0 { PARENT_EP.store(ep, core::sync::atomic::Ordering::Relaxed); LEARNED.store(true, core::sync::atomic::Ordering::Relaxed); }
}
// Usa as syscalls (`crate::sys`), que só existem no runtime bare-metal: fora dos testes de host.
#[cfg(not(test))]
/// O endpoint da interface. Na primeira chamada espera o `KIND_PARENT` (até 3 s); sem ele (interface antiga), o 2.
/// Enquanto espera, o que não for `KIND_PARENT` é descartado: a interface não manda nada antes dele.
pub fn parent_endpoint() -> u32 {
    use core::sync::atomic::Ordering::Relaxed;
    if !LEARNED.load(Relaxed) {
        let t0 = crate::sys::time_ms();
        let mut msg = [0u8; 72];
        loop {
            if crate::sys::recv_nowait(&mut msg) >= 0 {
                if note_parent(&msg) { break; }
                continue;
            }
            if crate::sys::time_ms().saturating_sub(t0) > LEARN_MS { LEARNED.store(true, Relaxed); break; }
            crate::sys::sleep_ms(1);
        }
    }
    PARENT_EP.load(Relaxed)
}
/// Uma mensagem recebida é o "eu sou o seu pai"? Se for, guarda quem mandou.
pub fn note_parent(msg: &[u8; 72]) -> bool {
    let (kind, len) = (u16::from_le_bytes([msg[4], msg[5]]), msg[6] as usize);
    if kind != KIND_PARENT || len != 1 || msg[8] != VERSION { return false; }
    set_parent_endpoint(u32::from_le_bytes([msg[0], msg[1], msg[2], msg[3]]));
    true
}
// Usa as syscalls (`crate::sys`), que só existem no runtime bare-metal: fora dos testes de host.
#[cfg(not(test))]
/// Manda ao processo-pai (a interface).
pub fn send_parent(kind: u16, payload: &[u8]) -> i64 { crate::sys::send(parent_endpoint(), kind, payload) }
pub const MAX_TITLE_BYTES: usize = 56;
/// C3.184: superfície de até 2048×2048 e 16 MiB (o navegador em processo próprio cobre a tela inteira do Surface,
/// 1800×1200, em qualquer rotação). Antes 1280×1024 e 4 MiB.
pub const MAX_SURFACE_SIDE: u32 = 2048;
pub const MAX_SURFACE_BYTES: u64 = 16 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppMessage { Hello, Title(String), CloseRequest, Surface { va: u64, width: u32, height: u32 }, SurfacePresent }
pub fn decode(kind: u16, payload: &[u8]) -> Option<AppMessage> {
    match kind {
        KIND_HELLO if payload.len() == 1 && payload[0] == VERSION => Some(AppMessage::Hello),
        KIND_TITLE if !payload.is_empty() && payload.len() <= MAX_TITLE_BYTES => {
            let title = core::str::from_utf8(payload).ok()?;
            if title.chars().any(|c| c.is_control()) { return None; }
            Some(AppMessage::Title(String::from(title)))
        }
        KIND_CLOSE_REQUEST if payload.is_empty() => Some(AppMessage::CloseRequest),
        KIND_SURFACE if payload.len() == 16 => {
            let va = u64::from_le_bytes(payload[0..8].try_into().ok()?);
            let width = u32::from_le_bytes(payload[8..12].try_into().ok()?);
            let height = u32::from_le_bytes(payload[12..16].try_into().ok()?);
            if va == 0 || width == 0 || height == 0 || width > MAX_SURFACE_SIDE || height > MAX_SURFACE_SIDE || width as u64 * height as u64 * 4 > MAX_SURFACE_BYTES { return None; }
            Some(AppMessage::Surface { va, width, height })
        }
        KIND_SURFACE_PRESENT if payload.is_empty() => Some(AppMessage::SurfacePresent),
        _ => None,
    }
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn hello_requires_exact_version() {
        assert_eq!(decode(KIND_HELLO, &[VERSION]), Some(AppMessage::Hello));
        assert_eq!(decode(KIND_HELLO, &[2]), None);
        assert_eq!(decode(KIND_HELLO, &[VERSION, 0]), None);
    }
    #[test] fn title_is_bounded_utf8_and_printable() {
        assert_eq!(decode(KIND_TITLE, b"Editor"), Some(AppMessage::Title(String::from("Editor"))));
        assert_eq!(decode(KIND_TITLE, &[0xff]), None);
        assert_eq!(decode(KIND_TITLE, &[b'a'; 57]), None);
        assert_eq!(decode(KIND_TITLE, b"a\nb"), None);
        assert_eq!(decode(KIND_TITLE, b""), None);
    }
    #[test] fn close_request_has_no_payload() {
        assert_eq!(decode(KIND_CLOSE_REQUEST, &[]), Some(AppMessage::CloseRequest));
        assert_eq!(decode(KIND_CLOSE_REQUEST, &[1]), None);
    }
    #[test] fn surface_descriptor_is_bounded() {
        let mut p = [0u8; 16]; p[..8].copy_from_slice(&0x1_0000u64.to_le_bytes());
        p[8..12].copy_from_slice(&640u32.to_le_bytes()); p[12..16].copy_from_slice(&480u32.to_le_bytes());
        assert_eq!(decode(KIND_SURFACE, &p), Some(AppMessage::Surface { va: 0x1_0000, width: 640, height: 480 }));
        p[8..12].copy_from_slice(&2049u32.to_le_bytes()); assert_eq!(decode(KIND_SURFACE, &p), None);
        p[8..12].copy_from_slice(&2048u32.to_le_bytes()); p[12..16].copy_from_slice(&2048u32.to_le_bytes()); assert!(decode(KIND_SURFACE, &p).is_some(), "2048x2048 = 16 MiB cabe");
    }
    #[test] fn pointer_and_key_inputs_are_decoded() {
        assert_eq!(decode_input(KIND_POINTER, &[10,0,20,0,1]), Some(AppInput::Pointer { x: 10, y: 20, buttons: 1 }));
        assert_eq!(decode_input(KIND_KEY, &[0x1c,0,1]), Some(AppInput::Key { code: 0x1c, pressed: true }));
        assert_eq!(decode_input(KIND_KEY, &[0,0]), None);
    }
}

// Usa as syscalls (`crate::sys`), que só existem no runtime bare-metal: fora dos testes de host.
#[cfg(not(test))]
/// Registra no compositor a superfície compartilhada retornada por `sys::app_surface_alloc`.
pub fn publish_surface(va: u64, width: u32, height: u32) -> Result<(), i64> {
    if va == 0 || width == 0 || height == 0 || width > MAX_SURFACE_SIDE || height > MAX_SURFACE_SIDE
        || width as u64 * height as u64 * 4 > MAX_SURFACE_BYTES { return Err(-22); }
    let mut p = [0u8; 16]; p[..8].copy_from_slice(&va.to_le_bytes());
    p[8..12].copy_from_slice(&width.to_le_bytes()); p[12..16].copy_from_slice(&height.to_le_bytes());
    let r = crate::sys::send(parent_endpoint(), KIND_SURFACE, &p);
    if r == 0 { Ok(()) } else { Err(r) }
}
// Usa as syscalls (`crate::sys`), que só existem no runtime bare-metal: fora dos testes de host.
#[cfg(not(test))]
/// Notifica que o aplicativo terminou de escrever um novo quadro.
pub fn present_surface() -> Result<(), i64> {
    let r = crate::sys::send(parent_endpoint(), KIND_SURFACE_PRESENT, &[]);
    if r == 0 { Ok(()) } else { Err(r) }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppInput { Pointer { x: u16, y: u16, buttons: u8 }, Key { code: u16, pressed: bool } }
// Usa as syscalls (`crate::sys`), que só existem no runtime bare-metal: fora dos testes de host.
#[cfg(not(test))]
pub fn poll_input() -> Option<AppInput> {
    let mut msg = [0u8; 72];
    if crate::sys::recv_nowait(&mut msg) < 0 { return None; }
    if note_parent(&msg) { return None; }
    let kind = u16::from_le_bytes([msg[4], msg[5]]);
    let len = (msg[6] as usize).min(64);
    decode_input(kind, &msg[8..8 + len])
}
pub fn decode_input(kind: u16, payload: &[u8]) -> Option<AppInput> {
    match kind {
        KIND_POINTER if payload.len() == 5 => Some(AppInput::Pointer {
            x: u16::from_le_bytes([payload[0], payload[1]]),
            y: u16::from_le_bytes([payload[2], payload[3]]), buttons: payload[4] }),
        KIND_KEY if payload.len() == 3 => Some(AppInput::Key {
            code: u16::from_le_bytes([payload[0], payload[1]]), pressed: payload[2] != 0 }),
        _ => None,
    }
}
