use super::traits::Architecture;
pub struct X86_64;
impl Architecture for X86_64 {
    const NAME: &'static str = "x86_64";
    const POINTER_WIDTH: u8 = 8;
    const PAGE_SIZE: usize = 4096;
}

// C3 boundary only: privileged instructions, GDT/IDT, APIC and context switch
// are deliberately not implemented until the boot/interrupt stages.

pub mod paging;

pub mod context;

pub mod interrupts;
pub mod idt;

pub mod irq_lock;

pub mod local_apic;

pub mod spurious;

// CPU completa (GDT/TSS/IDT/SYSCALL/PIC/PIT/SSE/PAT), MSI e SMP (legado `HAL/arch.rs`, `HAL/msi.rs`, `Ke/smp_hw.rs`).
#[cfg(any(target_os = "none", test))]
pub mod cpu;
#[cfg(any(target_os = "none", test))]
pub mod msi;
#[cfg(target_os = "none")]
pub mod smp_hw;
