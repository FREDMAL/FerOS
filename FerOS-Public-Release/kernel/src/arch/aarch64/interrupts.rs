//! AArch64 exception metadata. VBAR_EL1 setup and vector assembly are pending.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ExceptionLevelSource {
    CurrentSp0 = 0,
    CurrentSpx = 1,
    LowerAarch64 = 2,
    LowerAarch32 = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VectorSlot {
    pub source: ExceptionLevelSource,
    pub synchronous: bool,
    pub slot_offset: u16,
}

impl VectorSlot {
    pub fn validate(&self) -> bool {
        self.slot_offset < 0x800 && self.slot_offset % 0x80 == 0
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExceptionFrame {
    pub x: [u64; 31],
    pub sp_el0: u64,
    pub elr_el1: u64,
    pub spsr_el1: u64,
    pub esr_el1: u64,
    pub far_el1: u64,
}

pub const VECTOR_SLOT_SIZE: usize = 0x80;
pub const VECTOR_TABLE_SIZE: usize = 0x800;
