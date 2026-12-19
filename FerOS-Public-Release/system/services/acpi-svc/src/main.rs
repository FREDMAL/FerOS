//! **Bateria e botões físicos em processo próprio** (C21). Até a C20 o motor AML do ACPI (o interpretador das tabelas
//! do firmware que diz a carga da bateria e entrega os botões de energia e volume) rodava DENTRO da interface: ligar o
//! motor parava a tela 200 a 240 ms no QEMU, e um laço do AML ou uma leitura do EC que não voltasse travava tudo.
//!
//! Agora ele roda aqui, sozinho. A interface só recebe mensagens prontas (`fer_rt::acpi_protocol`): a bateria quando
//! muda (e a cada 30 s), cada botão apertado e a resposta do "vai desligar". Se este processo travar no AML ou cair, a
//! interface continua respondendo e o supervisor dela o recria (C21).
//!
//! Privilégios: `CAP_PCI` (as syscalls filtradas de ACPI: tabelas, portas do EC e da FADT, memória do GPIO), `CAP_FS`
//! (os diagnósticos em `/downloads`) e `CAP_IPC` (falar com a interface). Sem tela, sem teclado, sem DMA.
#![no_std]
#![no_main]
#![allow(dead_code)]
extern crate alloc;

mod acpi;
mod arq;
mod bateria;
mod botoes;

use alloc::vec::Vec;
use fer_rt::acpi_protocol as ap;
use fer_rt::{app_protocol, println, rodovia, sys};

fer_rt::entry!(main);

/// Bateria e motor dos botões ligam nos mesmos instantes de antes (desde o boot), quando o resto já assentou.
const BATTERY_AT_MS: u64 = 2_500;
const BUTTONS_AT_MS: u64 = 4_000;

/// C27: avisos à interface que a volta dela recusou (cheia por um instante): saem na próxima volta deste serviço, sem
/// parar (antes: até 20 tentativas com 2 ms de sono entre elas, o botão esperando atrás).
static mut HELD: Vec<(u16, Vec<u8>)> = Vec::new();
fn held() -> &'static mut Vec<(u16, Vec<u8>)> { unsafe { &mut *core::ptr::addr_of_mut!(HELD) } } // um fio só

/// Evento pela volta da interface. Nunca espera.
fn send(kind: u16, p: &[u8]) {
    flush();
    if held().is_empty() && rodovia::avisar(app_protocol::parent_endpoint(), kind, p) >= 0 { return; }
    let h = held();
    if h.len() < 16 { h.push((kind, p.to_vec())); }
}
fn flush() {
    let h = held();
    let mut n = 0;
    while n < h.len() && rodovia::avisar(app_protocol::parent_endpoint(), h[n].0, &h[n].1) >= 0 { n += 1; }
    h.drain(..n);
}

fn status(text: &str) {
    let b = text.as_bytes();
    let mut n = b.len().min(64);
    while !text.is_char_boundary(n) { n -= 1; }
    send(ap::K_STATUS, &b[..n]);
}

fn main() -> u8 {
    // aprende o endpoint da interface (o "eu sou o seu pai" que ela manda logo depois de lançar)
    let parent = app_protocol::parent_endpoint();
    println!("[acpi-svc] bateria e botoes em processo proprio (interface no endpoint {})", parent);
    let mut bat = bateria::Bateria::new();
    let mut bot = botoes::Botoes::new();
    let (mut bat_on, mut bot_on) = (false, false);
    let mut last: Option<Option<(u8, bool)>> = None;
    let mut last_sent = 0u64;
    let mut pressed: Vec<u8> = Vec::new();
    // C25: detalhe da bateria e nomes já mandados, e a porta para acordar a interface no botão
    let (mut last_detail, mut detail_sent, mut names_sent) = (None::<fer_rt::acpi_protocol::BatteryDetail>, 0u64, alloc::string::String::new());
    let mut wake = fer_rt::acorda::GuiWake::new();
    let mut msg = [0u8; 72];
    let mut woke: Option<[u8; 72]> = None;
    // o diagnostico ACPI somente leitura (acpi-diagnostico.txt, acpi-gpio.txt...), que antes a interface rodava no boot
    let t = sys::time_ms();
    acpi::probe();
    println!("[acpi-svc] diagnostico ACPI gravado em /downloads em {} ms", sys::time_ms().saturating_sub(t));
    loop {
        let now = sys::time_ms();
        if !bat_on && now > BATTERY_AT_MS {
            bat_on = true;
            let m = bat.start();
            println!("[acpi-svc] bateria: {}", m);
            status(&alloc::format!("bateria: {}", m));
        }
        if !bot_on && bat_on && now > BUTTONS_AT_MS {
            bot_on = true;
            let m = bot.auto();
            println!("[acpi-svc] botoes: {}", m);
            status(&alloc::format!("botoes: {}", m));
        }
        bot.poll(now, &mut pressed);
        // C25: com a tela apagada a interface dorme 250 ms por volta: o botão a acorda na hora pela porta
        if !pressed.is_empty() { wake.poke(now); }
        for b in pressed.drain(..) { send(ap::K_BUTTON, &[b]); }
        if bat_on {
            bat.poll();
            let icon = bat.icon();
            if last != Some(icon) || now.saturating_sub(last_sent) > 30_000 {
                last = Some(icon);
                last_sent = now;
                send(ap::K_BATTERY, &ap::encode_battery(icon));
            }
            let d = bat.detail();
            if d.is_some() && (d != last_detail || now.saturating_sub(detail_sent) > 10_000) {
                last_detail = d;
                detail_sent = now;
                if let Some(d) = d { send(ap::K_BATTERY_INFO, &d.encode()); }
                let n = bat.names();
                if n != names_sent && n.len() > 2 {
                    let b = n.as_bytes();
                    let mut k = b.len().min(64);
                    while !n.is_char_boundary(k) { k -= 1; }
                    send(ap::K_BATTERY_NAME, &b[..k]);
                    names_sent = n;
                }
            }
        }
        flush();
        let mut got = woke.take();
        while got.is_some() || rodovia::receber(&mut msg, 0) >= 0 {
            if let Some(m) = got.take() { msg = m; }
            if app_protocol::note_parent(&msg) { continue; }
            let carta = rodovia::Carta::new(msg);
            let kind = carta.kind();
            match kind {
                ap::K_PREPARE_S5 => {
                    let r = bot.prepare_s5();
                    println!("[acpi-svc] desligar: \\_S5_ = {:?}", r);
                    // C27: a resposta ao pedido (pela volta, com o lugar que o pedido reservou)
                    let p = match r { Some((a, b)) => [1, a, b], None => [0, 0, 0] };
                    if rodovia::devolver(&carta, ap::K_S5, &p) < 0 { send(ap::K_S5, &p); }
                }
                ap::K_CRASH_TEST => {
                    println!("[acpi-svc] teste de auto-recuperacao: caindo de proposito");
                    unsafe { core::ptr::write_volatile(core::ptr::null_mut::<u32>(), 0xDEAD); }
                }
                _ => {}
            }
        }
        // C22.1: os botões são lidos a cada 25 ms: acordar a cada 10 ms era desperdício (menos calor)
        // C25: com a tela apagada, a cada 50 ms (o aperto do botão dura mais que isso; a bateria tem prazos próprios)
        // C26: no sono profundo, a cada 100 ms: o botão liga/desliga fica marcado no PM1_STS até ser lido, então não se perde
        // C27: dorme na própria ida: um pedido da interface (preparar o desligamento) acorda o serviço na hora
        if rodovia::esperar_ms(&mut msg, sys::pace(25, 50, 100)) >= 0 { woke = Some(msg); }
    }
}
