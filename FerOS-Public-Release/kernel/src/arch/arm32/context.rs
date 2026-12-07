//! ARMv7-A AAPCS32 kernel context layout.
//! VFP/NEON preservation, banked modes and exception return remain backend work.
use super::super::traits::Context;

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ContextFrame {
    pub r4_r11: [u32; 8],
    pub sp: u32,
    pub lr: u32,
    pub pc: u32,
    pub cpsr: u32,
}

impl Context for ContextFrame {
    fn instruction_pointer(&self) -> u64 { self.pc as u64 }
    fn stack_pointer(&self) -> u64 { self.sp as u64 }
}

impl ContextFrame {
    pub fn validate(&self) -> bool {
        self.pc != 0 && self.sp != 0 && self.sp % 8 == 0
    }

    pub fn new_kernel(entry: u32, stack_top: u32) -> Option<Self> {
        let frame = Self { sp: stack_top, pc: entry, ..Self::default() };
        frame.validate().then_some(frame)
    }
}
