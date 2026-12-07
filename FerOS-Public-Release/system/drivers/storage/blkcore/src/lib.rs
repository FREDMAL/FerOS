//! **Controladores de disco do Fer** (C19): a lógica, separada do hardware.
//!
//! * [`nvme`]: NVMe por sondagem (sem interrupções): um par de filas de administração e um de E/S, identificação do
//!   controlador e do namespace, leitura/gravação/flush de setores de 512 bytes (namespaces formatados em 4 KiB fazem
//!   ler-modificar-gravar). É o SSD do Surface Go de 128/256 GB.
//! * [`sdhci`]: controlador SD Host (SDHCI, a especificação que o eMMC da Intel segue) em PIO, com cartão **eMMC** (o disco
//!   do Surface Go de 64 GB) ou **SD** (o que o QEMU emula).
//!
//! Os dois falam com o hardware por um trait (registradores, memória de DMA, relógio): no driver de verdade
//! (`disk-svc`) são MMIO e memória física; nos testes, simuladores fiéis à especificação (`nvme::sim`, `sdhci::sim`).
#![no_std]
#[cfg(test)]
extern crate std;

pub mod nvme;
pub mod sdhci;

/// Erro de um controlador, com o motivo para o log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlkError {
    /// O controlador não ficou pronto ou não respondeu dentro do prazo (`&str` = o que estava esperando).
    Timeout(&'static str),
    /// O dispositivo devolveu um erro (código do controlador).
    Device(u32),
    /// Fora do disco.
    Range,
    /// O controlador entrou em falha grave (NVMe CSTS.CFS) ou o cartão não é suportado.
    Fatal(&'static str),
}

impl BlkError {
    /// Código para o kernel (`storage::wire`): 2 tempo esgotado, 3 falha, 4 fora do disco, 5 erro de E/S.
    pub fn wire_status(self) -> i64 {
        match self { BlkError::Timeout(_) => 2, BlkError::Fatal(_) => 3, BlkError::Range => 4, BlkError::Device(_) => 5 }
    }
}
