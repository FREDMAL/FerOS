//! IDT metadata and interrupt frame layout. Loading IDTR and ISR assembly
//! stubs are deliberately left for the privileged boot/interrupt backend.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum GateType {
    Interrupt = 0xE,
    Trap = 0xF,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IdtGate {
    pub handler: u64,
    pub selector: u16,
    pub ist: u8,
    pub gate_type: GateType,
    pub dpl: u8,
    pub present: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdtError {
    InvalidHandler,
    InvalidDpl,
    InvalidIst,
}

impl IdtGate {
    pub fn validate(&self) -> Result<(), IdtError> {
        if self.handler == 0 { return Err(IdtError::InvalidHandler); }
        if self.dpl > 3 { return Err(IdtError::InvalidDpl); }
        if self.ist > 7 { return Err(IdtError::InvalidIst); }
        Ok(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InterruptFrame {
    pub r15: u64, pub r14: u64, pub r13: u64, pub r12: u64,
    pub r11: u64, pub r10: u64, pub r9: u64, pub r8: u64,
    pub rsi: u64, pub rdi: u64, pub rbp: u64, pub rdx: u64,
    pub rcx: u64, pub rbx: u64, pub rax: u64,
    pub vector: u64, pub error_code: u64,
    pub rip: u64, pub cs: u64, pub rflags: u64,
    pub rsp: u64, pub ss: u64,
}

pub const EXCEPTION_VECTOR_COUNT: usize = 32;
pub const TIMER_VECTOR_DEFAULT: u8 = 32;
