//! C22.8: **carregador UEFI do FerOS** — `\EFI\BOOT\BOOTX64.EFI` no disco instalado (o GRUB fica em
//! `\feros\<slot>\grubx64.efi`, de reserva).
//!
//! 1. Lê o `grubenv` e escolhe o slot com as mesmas regras do `grub.cfg` (versão nova tenta uma vez; teste não
//!    confirmado vai para a quarentena). Conta as próprias tentativas (`fer_uefi_fail`; o FerOS apaga ao confirmar o
//!    boot): na 2ª seguida sem confirmação, ou com uma tecla apertada, passa a vez ao GRUB.
//! 2. Lê o `boot.cfg` do slot, carrega o kernel (ELF, nos endereços físicos dele) e os módulos abaixo de 1 GiB.
//! 3. Escolhe o modo de vídeo da GOP (o nativo do painel desde o início: 1800x1200 no Surface Go).
//! 4. Monta a informação Multiboot2 (linha de comando, módulos, framebuffer, RSDP, mapa EFI), sai dos serviços de boot
//!    e pula na entrada de 64 bits do kernel ("FER64ENT").
//!
//! Qualquer falha antes de sair dos serviços de boot (arquivo faltando, kernel antigo sem a entrada de 64 bits,
//! memória ocupada) mostra a mensagem e passa ao GRUB.
#![cfg_attr(not(test), no_std, no_main)]
extern crate alloc;

mod logic;

#[cfg(not(test))]
mod efi;

#[cfg(test)]
fn main() {}
