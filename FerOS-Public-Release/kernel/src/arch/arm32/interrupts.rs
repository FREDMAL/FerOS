//! ARMv7-A exception metadata. Vector remapping, banked stacks and entry
//! assembly remain platform-specific.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ExceptionKind {
    Reset = 0,
    Undefined = 1,
    SupervisorCall = 2,
    PrefetchAbort = 3,
    DataAbort = 4,
    Reserved = 5,
    Irq = 6,
    Fiq = 7,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExceptionFrame {
    pub r: [u32; 13],
    pub user_sp: u32,
    pub user_lr: u32,
    pub exception_lr: u32,
    pub spsr: u32,
    pub exception_kind: u32,
}

pub const VECTOR_TABLE_ENTRIES: usize = 8;
