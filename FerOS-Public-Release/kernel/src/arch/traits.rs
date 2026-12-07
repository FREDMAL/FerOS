/// Architecture properties used by common kernel code.
pub trait Architecture {
    const NAME: &'static str;
    const POINTER_WIDTH: u8;
    const PAGE_SIZE: usize;
}

/// Operations that require privileged CPU instructions.
///
/// Implementations must only be called after the corresponding architecture
/// backend has completed early initialization.
pub trait CpuControl {
    fn disable_interrupts();
    fn enable_interrupts();
    fn halt();
}

/// A saved CPU context is backend-specific and must not be serialized as ABI.
pub trait Context {
    fn instruction_pointer(&self) -> u64;
    fn stack_pointer(&self) -> u64;
}
