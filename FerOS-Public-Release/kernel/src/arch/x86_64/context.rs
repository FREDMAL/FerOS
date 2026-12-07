//! x86_64 context layout (SysV-like kernel callee-saved baseline).
//! This is a memory layout contract, not an executable context switch.
use super::super::traits::Context;

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ContextFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbx: u64,
    pub rbp: u64,
    pub rsp: u64,
    pub rip: u64,
    pub rflags: u64,
    pub fs_base: u64,
    pub gs_base: u64,
}

impl Context for ContextFrame {
    fn instruction_pointer(&self) -> u64 { self.rip }
    fn stack_pointer(&self) -> u64 { self.rsp }
}

impl ContextFrame {
    pub fn validate(&self) -> bool {
        self.rip != 0 && self.rsp != 0 && self.rsp % 16 == 0
    }

    pub fn new_kernel(entry: u64, stack_top: u64) -> Option<Self> {
        let frame = Self {
            rsp: stack_top,
            rip: entry,
            rflags: 0x202,
            ..Self::default()
        };
        frame.validate().then_some(frame)
    }
}
