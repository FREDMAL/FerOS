//! Entrada/saída de dispositivos: teclado/mouse, armazenamento em blocos,
//! máquina ATA PIO, fila de pedidos ATA, conclusão por IRQ e catálogo dos
//! drivers isolados em Ring 3. (Legado: `Io/`.)

pub mod ata_pio;
pub mod ata_requests;
pub mod input;
pub mod irq_completion;
#[cfg(any(target_os = "none", test))]
pub mod storage;
/// C20: disco esparso em memória (raiz do modo live).
#[cfg(any(target_os = "none", test))]
pub mod ramdisk;
#[cfg(any(target_os = "none", test))]
pub mod user_drivers;
