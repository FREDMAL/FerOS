//! AArch64 context layout following the AAPCS64 callee-saved register set.
//! SIMD preservation policy and EL transition are platform backend work.
use super::super::traits::Context;

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ContextFrame {
    pub x19_x29: [u64; 11],
    pub x30_lr: u64,
    pub sp: u64,
    pub pc: u64,
    pub pstate: u64,
    pub tpidr_el0: u64,
}

impl Context for ContextFrame {
    fn instruction_pointer(&self) -> u64 { self.pc }
    fn stack_pointer(&self) -> u64 { self.sp }
}

impl ContextFrame {
    pub fn validate(&self) -> bool {
        self.pc != 0 && self.sp != 0 && self.sp % 16 == 0
    }

    pub fn new_kernel(entry: u64, stack_top: u64) -> Option<Self> {
        let frame = Self { sp: stack_top, pc: entry, ..Self::default() };
        frame.validate().then_some(frame)
    }
}
