use super::traits::Architecture;
pub struct Aarch64;
impl Architecture for Aarch64 {
    const NAME: &'static str = "aarch64";
    const POINTER_WIDTH: u8 = 8;
    const PAGE_SIZE: usize = 4096;
}

// C3 boundary only: EL1 setup, translation tables, VBAR and GIC are pending.

pub mod paging;

pub mod context;

pub mod interrupts;
