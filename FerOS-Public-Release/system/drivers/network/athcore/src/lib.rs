//! Wi-Fi **Qualcomm Atheros QCA6174** (PCIe 168C:003E — é o chip do Surface Go 1, confirmado no aparelho) — **estágio 1: somente leitura**.
//!
//! O que existe: (1) ler os contêineres de firmware do `ath10k` (`firmware-6.bin`, `board-2.bin`) e conferir versão/tamanhos;
//! (2) dizer se o `board-2.bin` tem uma entrada para ESTE cartão (pelo subsistema PCI); (3) interpretar a configuração PCI.
//! Nada é escrito no chip nem mapeado: o `ath10k` do Linux precisa ESCREVER (acordar o SoC) antes de ler registradores.
//!
//! Formato (do `ath10k/core.c` do Linux, conferido contra os dois arquivos reais): magia ASCII terminada em 0 e alinhada a 4 bytes;
//! depois entradas `(id: u32 LE, len: u32 LE, dados, preenchimento até 4)`. Firmware: ids 0 versão, 1 carimbo, 2 recursos, 3 imagem,
//! 4 OTP, 5 versão WMI, 6 versão HTT. Board: id 0 = pacote com sub-entradas (0 nome, 1 dados).
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::{format, string::String, vec::Vec};

pub mod fw;
pub mod step2;
pub mod ce;
pub mod reset;
pub mod bmi;
pub mod hw;
pub mod pipe;
pub mod rom;
pub mod preflight;
pub mod dma_sync;
pub mod bmi_transport;
pub mod qca6174;
pub mod boot;
pub mod fwload;
pub mod htc;
pub mod wmi_ids;
pub mod wmi;
pub mod htt;
pub mod ieee80211;
pub mod crypto;
pub mod wpa;
pub mod driver;
pub mod reconnect;
#[cfg(test)]
mod sim;
#[cfg(test)]
mod golden_wmi;
mod sha256;
pub use sha256::sha256_hex;
pub use fw::*;

pub const VENDOR: u16 = 0x168C;
pub const DEVICE: u16 = 0x003E;
pub const BAR0_LEN: usize = 2 * 1024 * 1024;

/// Interpreta o registrador de comando PCI.
pub fn pci_command(cmd: u32) -> String {
    let b = |m: u32| if cmd & m != 0 { "sim" } else { "não" };
    format!("memória {} · bus-master {} · E/S {} · INTx desligado {}", b(2), b(4), b(1), b(0x400))
}

/// Estado de energia (PMCSR bits 1:0): D0..D3hot.
pub fn power_state(pmcsr: u32) -> &'static str { ["D0 (ligado)", "D1", "D2", "D3hot (desligado)"][(pmcsr & 3) as usize] }

/// Percorre a lista de capacidades PCI. `rd(off)` lê um dword da configuração. Devolve `(id, offset)` de cada uma (no máximo 48).
pub fn capabilities(mut rd: impl FnMut(u16) -> u32) -> Vec<(u8, u16)> {
    let mut out = Vec::new();
    if rd(4) >> 16 & 0x10 == 0 { return out; } // status bit 4: tem lista de capacidades
    let mut p = (rd(0x34) & 0xFC) as u16;
    while p >= 0x40 && out.len() < 48 {
        let d = rd(p);
        out.push(((d & 0xFF) as u8, p));
        p = ((d >> 8) & 0xFC) as u16;
    }
    out
}

/// Velocidade/largura do enlace PCIe a partir do "Link Status" (16 bits).
pub fn link_status(ls: u16) -> String {
    let speed = match ls & 0xF { 1 => "2,5 GT/s", 2 => "5 GT/s", 3 => "8 GT/s", _ => "?" };
    format!("{} x{}", speed, (ls >> 4) & 0x3F)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_and_power() {
        assert!(pci_command(0x0006).contains("memória sim") && pci_command(0x0006).contains("bus-master sim"));
        assert_eq!(power_state(3), "D3hot (desligado)");
        assert_eq!(power_state(0x8100), "D0 (ligado)");
    }
    #[test]
    fn walks_capability_list() {
        let regs = |o: u16| match o { 4 => 0x0010_0000, 0x34 => 0x40, 0x40 => 0x0000_5001, 0x50 => 0x0000_0010, _ => 0 };
        assert_eq!(capabilities(regs), [(1, 0x40), (0x10, 0x50)]);
        assert!(capabilities(|o| if o == 4 { 0 } else { 0x40 }).is_empty(), "sem bit de capacidades");
        // laco infinito protegido
        assert!(capabilities(|o| match o { 4 => 0x10_0000, 0x34 => 0x40, _ => 0x4001 }).len() <= 48);
    }
    #[test]
    fn link() { assert_eq!(link_status(0x0011), "2,5 GT/s x1"); assert_eq!(link_status(0x0022), "5 GT/s x2"); }
}
