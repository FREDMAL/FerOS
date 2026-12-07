use super::traits::Architecture;
pub struct Arm32;
impl Architecture for Arm32 {
    const NAME: &'static str = "arm32";
    const POINTER_WIDTH: u8 = 4;
    const PAGE_SIZE: usize = 4096;
}

// C3 boundary only: ARMv7-A modes, short-descriptor/LPAE MMU, VFP/NEON
// context preservation and GIC/SoC interrupt controller are pending.

pub mod paging;

pub mod context;

pub mod interrupts;
