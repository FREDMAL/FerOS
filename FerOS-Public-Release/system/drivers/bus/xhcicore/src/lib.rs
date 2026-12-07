//! USB xHCI em Ring 3 (estagio 1: controlador, enumeracao de dispositivos na raiz e atras de hubs, armazenamento em massa BOT/SCSI).
//!
//! Tudo passa pelo trait [`hw::Hw`], entao a logica roda igual no aparelho e num xHC simulado (`sim`) nos testes do host: aneis de
//! comando/evento/transferencia, contextos, enderecamento, descritores, hubs (USB 2 com TT e USB 3 com route string) e SCSI.
//! Limite honesto: a validacao em hardware real (Intel Sunrise Point-LP 8086:9D2F do Surface Go) so existe no aparelho.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod hw;
pub mod ring;
pub mod driver;
pub mod msc;
#[cfg(test)]
mod sim;
#[cfg(test)]
mod tests;

/// Controladores que o driver procura, na ordem: Surface Go (Sunrise Point-LP) e o do QEMU.
pub const IDS: [(u16, u16, &str); 2] = [(0x8086, 0x9D2F, "Intel Sunrise Point-LP USB 3.0 xHCI (Surface Go)"), (0x1B36, 0x000D, "QEMU xHCI (qemu-xhci)")];
/// Tamanho da BAR0 que o driver mapeia (o kernel mede o tamanho real e recusa se for maior que o teto da lista).
pub const BAR0_LEN: usize = 16 * 1024;
