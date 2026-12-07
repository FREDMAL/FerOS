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
use fer_rt::{app_protocol, println, sys};

fer_rt::entry!(main);

/// Bateria e motor dos botões ligam nos mesmos instantes de antes (desde o boot), quando o resto já assentou.
const BATTERY_AT_MS: u64 = 2_500;
const BUTTONS_AT_MS: u64 = 4_000;

fn send(kind: u16, p: &[u8]) {
    // a fila da interface cheia por um instante: tenta algumas vezes (nunca para por muito tempo)
    for _ in 0..20 { if app_protocol::send_parent(kind, p) >= 0 { return; } sys::sleep_ms(2); }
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
    let mut msg = [0u8; 72];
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
        for b in pressed.drain(..) { send(ap::K_BUTTON, &[b]); }
        if bat_on {
            bat.poll();
            let icon = bat.icon();
            if last != Some(icon) || now.saturating_sub(last_sent) > 30_000 {
                last = Some(icon);
                last_sent = now;
                send(ap::K_BATTERY, &ap::encode_battery(icon));
            }
        }
        while sys::recv_nowait(&mut msg) >= 0 {
            if app_protocol::note_parent(&msg) { continue; }
            let kind = u16::from_le_bytes([msg[4], msg[5]]);
            match kind {
                ap::K_PREPARE_S5 => {
                    let r = bot.prepare_s5();
                    println!("[acpi-svc] desligar: \\_S5_ = {:?}", r);
                    send(ap::K_S5, &match r { Some((a, b)) => [1, a, b], None => [0, 0, 0] });
                }
                ap::K_CRASH_TEST => {
                    println!("[acpi-svc] teste de auto-recuperacao: caindo de proposito");
                    unsafe { core::ptr::write_volatile(core::ptr::null_mut::<u32>(), 0xDEAD); }
                }
                _ => {}
            }
        }
        // C22.1: os botões são lidos a cada 25 ms: acordar a cada 10 ms era desperdício (menos calor)
        sys::sleep_ms(25);
    }
}
