//! C3.126: caixa de entrada única do IPC da GUI. Há dois serviços falando com a GUI (`net-svc` e o FerMedia
//! `media-svc`); antes só a rede lia a fila e engolia o que não era dela. Agora uma bomba lê tudo e separa pelo
//! remetente (o kernel carimba o endpoint de quem mandou, não dá para falsificar).
use alloc::collections::VecDeque;

static mut NET_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut MEDIA_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut APP_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut MEDIA_EP: u32 = 0;
/// C21: bateria e botões (`acpi-svc`).
static mut ACPI_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut ACPI_EP: u32 = 0;
pub fn set_acpi_ep(ep: u32) { unsafe { ACPI_EP = ep; } }
fn acpi_q() -> &'static mut VecDeque<[u8; 72]> { unsafe { &mut *core::ptr::addr_of_mut!(ACPI_Q) } }
pub fn next_acpi() -> Option<[u8; 72]> { acpi_q().pop_front() }
/// C22: drivers em processo próprio (`usb-svc`, `audio-svc`, `input-svc`): uma fila para cada, separada pelo remetente.
static mut USB_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut USB_EP: u32 = 0;
static mut AUDIO_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut AUDIO_EP: u32 = 0;
static mut INPUT_Q: VecDeque<[u8; 72]> = VecDeque::new();
static mut INPUT_EP: u32 = 0;
pub fn set_usb_ep(ep: u32) { unsafe { USB_EP = ep; } }
pub fn set_audio_ep(ep: u32) { unsafe { AUDIO_EP = ep; } }
pub fn set_input_ep(ep: u32) { unsafe { INPUT_EP = ep; } }
fn usb_q() -> &'static mut VecDeque<[u8; 72]> { unsafe { &mut *core::ptr::addr_of_mut!(USB_Q) } }
fn audio_q() -> &'static mut VecDeque<[u8; 72]> { unsafe { &mut *core::ptr::addr_of_mut!(AUDIO_Q) } }
fn input_q() -> &'static mut VecDeque<[u8; 72]> { unsafe { &mut *core::ptr::addr_of_mut!(INPUT_Q) } }
pub fn next_usb() -> Option<[u8; 72]> { usb_q().pop_front() }
pub fn next_audio() -> Option<[u8; 72]> { audio_q().pop_front() }
pub fn next_input() -> Option<[u8; 72]> { input_q().pop_front() }

fn qs() -> (&'static mut VecDeque<[u8; 72]>, &'static mut VecDeque<[u8; 72]>, &'static mut VecDeque<[u8; 72]>) {
    // SAFETY: a GUI tem um fio só e ninguém guarda estas referências além da chamada.
    unsafe { (&mut *core::ptr::addr_of_mut!(NET_Q), &mut *core::ptr::addr_of_mut!(MEDIA_Q), &mut *core::ptr::addr_of_mut!(APP_Q)) }
}

pub fn set_media_ep(ep: u32) { unsafe { MEDIA_EP = ep; } }
pub fn media_ep() -> u32 { unsafe { MEDIA_EP } }

/// Lê tudo que chegou e separa pelo remetente.
pub fn pump() {
    let (net, media, apps) = qs();
    let mut m = [0u8; 72];
    while fer_rt::sys::recv_nowait(&mut m) >= 0 {
        let from = u32::from_le_bytes([m[0], m[1], m[2], m[3]]);
        let kind = u16::from_le_bytes([m[4], m[5]]);
        // C3.184: mensagens do navegador em processo proprio (0xA180..0xA184) tambem sao de app
        if matches!(kind, 0xA161 | 0xA162 | 0xA163 | 0xA164 | 0xA167 | 0xA180..=0xA185 | 0xA190) { if apps.len() < 128 { apps.push_back(m); } }
        else if from != 0 && from == media_ep() { media.push_back(m); }
        else if from != 0 && from == unsafe { ACPI_EP } { let q = acpi_q(); if q.len() < 64 { q.push_back(m); } }
        else if from != 0 && from == unsafe { USB_EP } { let q = usb_q(); if q.len() < 64 { q.push_back(m); } }
        else if from != 0 && from == unsafe { AUDIO_EP } { let q = audio_q(); if q.len() < 64 { q.push_back(m); } }
        else if from != 0 && from == unsafe { INPUT_EP } { let q = input_q(); if q.len() < 256 { q.push_back(m); } }
        else { net.push_back(m); }
    }
}
pub fn next_net() -> Option<[u8; 72]> { qs().0.pop_front() }
pub fn next_media() -> Option<[u8; 72]> { qs().1.pop_front() }
pub fn next_app() -> Option<[u8; 72]> { qs().2.pop_front() }

/// `(tipo, payload)` de uma mensagem.
pub fn parts(m: &[u8; 72]) -> (u16, &[u8]) { let len = (m[6] as usize).min(64); (u16::from_le_bytes([m[4], m[5]]), &m[8..8 + len]) }
