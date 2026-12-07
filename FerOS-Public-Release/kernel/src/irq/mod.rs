//! Interrupt abstraction. Concrete controller drivers (APIC, GICv2, SoC IRQ)
//! and vector installation are implemented by architecture/platform stages.

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IrqNumber(pub u32);

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IrqResult {
    Handled = 0,
    NotHandled = 1,
    Deferred = 2,
}

/// Common interrupt-controller contract. Implementations are platform-specific.
pub trait InterruptController {
    type Error;
    fn mask(&mut self, irq: IrqNumber) -> Result<(), Self::Error>;
    fn unmask(&mut self, irq: IrqNumber) -> Result<(), Self::Error>;
    fn acknowledge(&mut self) -> Result<Option<IrqNumber>, Self::Error>;
    fn end_of_interrupt(&mut self, irq: IrqNumber) -> Result<(), Self::Error>;
}

pub mod vector;
pub mod handler;
pub mod timer;

pub use vector::{Vector, VectorError};
