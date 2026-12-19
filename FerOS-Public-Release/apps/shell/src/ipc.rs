//! C3.126: caixa de entrada única do IPC da GUI. Há dois serviços falando com a GUI (`net-svc` e o FerMedia
//! `media-svc`); antes só a rede lia a fila e engolia o que não era dela. Agora uma bomba lê tudo e separa pelo
//! remetente (o kernel carimba o endpoint de quem mandou, não dá para falsificar).
//!
//! C27: **o distribuidor da volta** (camada 2 das duas rodovias). A interface tem duas filas no kernel: a IDA, com os
//! comandos dos apps (quadros do navegador, títulos, pedidos de bloco do FerMedia), e a VOLTA, com as respostas dos
//! serviços (que sempre cabem: o pedido reservou o lugar) e os eventos (rede, bateria, botões, quadros de vídeo,
//! campainha do toque). A bomba esvazia as duas (a volta primeiro) e separa pelo remetente. E a interface DORME na
//! própria volta (`wait`): a campainha do toque, o botão liga/desliga e as respostas a acordam na hora; os avisos de
//! progresso de download, não (eles esperam a volta seguinte, como antes).
use alloc::collections::VecDeque;
use fer_rt::rodovia::{self, Carta};
use fer_rt::svc_protocol as sp;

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

/// C27: o que passou pelas rodovias da interface (para o Monitor e o serial).
#[derive(Clone, Copy, Default)]
pub struct Painel { pub ida: u64, pub volta: u64, pub respostas: u64, pub campainhas: u64, pub acordadas: u64 }
static mut PAINEL: Painel = Painel { ida: 0, volta: 0, respostas: 0, campainhas: 0, acordadas: 0 };
fn painel() -> &'static mut Painel { unsafe { &mut *core::ptr::addr_of_mut!(PAINEL) } }
pub fn stats() -> Painel { *painel() }

/// Separa uma mensagem pelo remetente.
fn route(m: [u8; 72]) {
    let (net, media, apps) = qs();
    let c = Carta::new(m);
    let (from, kind) = (c.from(), c.kind());
    let p = painel();
    if c.volta() { p.volta += 1; } else { p.ida += 1; }
    if c.resposta() { p.respostas += 1; }
    // C27: campainha (o toque encostou, o botão foi apertado): só acorda, não carrega nada
    if kind == sp::K_ACORDA { p.campainhas += 1; return; }
    // C3.184: mensagens do navegador em processo proprio (0xA180..0xA184) tambem sao de app
    // C30: janela/tela cheia (0xA169), banco de sons (0xA16B) e sons (0xA16C) dos apps .fer
    if matches!(kind, 0xA161 | 0xA162 | 0xA163 | 0xA164 | 0xA167 | 0xA169 | 0xA16B | 0xA16C | 0xA180..=0xA185 | 0xA190) { if apps.len() < 128 { apps.push_back(m); } }
    else if from != 0 && from == media_ep() { media.push_back(m); }
    else if from != 0 && from == unsafe { ACPI_EP } { let q = acpi_q(); if q.len() < 64 { q.push_back(m); } }
    else if from != 0 && from == unsafe { USB_EP } { let q = usb_q(); if q.len() < 64 { q.push_back(m); } }
    else if from != 0 && from == unsafe { AUDIO_EP } { let q = audio_q(); if q.len() < 64 { q.push_back(m); } }
    else if from != 0 && from == unsafe { INPUT_EP } { let q = input_q(); if q.len() < 256 { q.push_back(m); } }
    else { net.push_back(m); }
}

/// Lê tudo que chegou (a volta primeiro: respostas e eventos do que já está em andamento) e separa pelo remetente.
pub fn pump() {
    let mut m = [0u8; 72];
    while rodovia::receber(&mut m, 0) >= 0 { route(m); }
}

/// C27: esta mensagem tira a interface do sono agora? Com a tela apagada (`lazy`), só a campainha, os botões e as
/// respostas (alguém espera por elas); acesa, tudo menos o progresso de download (que vem dezenas de vezes por segundo
/// e só muda um número na tela: espera a volta seguinte).
pub fn wakes(c: &Carta, lazy: bool) -> bool {
    let k = c.kind();
    if k == sp::K_ACORDA || c.resposta() || k == fer_rt::acpi_protocol::K_BUTTON || k == fermedia::proto::K_READ { return true; }
    !lazy && k != netcore::proto::K_PROG
}

/// C27: dorme na volta (e na ida) até `us` µs ou até chegar uma mensagem que acorde a interface (`wakes`); o que
/// chegar antes, sem acordar, fica separado para a volta seguinte. `true` = acordou antes do prazo.
pub fn wait(us: u64, lazy: bool) -> bool {
    let t0 = fer_rt::kernel_kit::system_time();
    let mut m = [0u8; 72];
    loop {
        let left = us.saturating_sub(fer_rt::kernel_kit::system_time().saturating_sub(t0));
        if left == 0 { return false; }
        if rodovia::esperar(&mut m, left) < 0 { return false; }
        let c = Carta::new(m);
        route(m);
        if wakes(&c, lazy) { painel().acordadas += 1; pump(); return true; }
    }
}
pub fn next_net() -> Option<[u8; 72]> { qs().0.pop_front() }
pub fn next_media() -> Option<[u8; 72]> { qs().1.pop_front() }
pub fn next_app() -> Option<[u8; 72]> { qs().2.pop_front() }

/// `(tipo, payload)` de uma mensagem.
pub fn parts(m: &[u8; 72]) -> (u16, &[u8]) { let len = (m[6] as usize).min(64); (u16::from_le_bytes([m[4], m[5]]), &m[8..8 + len]) }
