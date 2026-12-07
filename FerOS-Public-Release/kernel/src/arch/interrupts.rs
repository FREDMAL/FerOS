use crate::irq::{IrqNumber, Vector};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InterruptError {
    InvalidVector,
    BackendUnavailable,
    AlreadyInitialized,
    NotInitialized,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExceptionInfo {
    pub vector: Vector,
    pub fault_address: Option<u64>,
    pub error_code: Option<u64>,
    pub from_user: bool,
}

pub trait InterruptArchitecture {
    type Error;

    fn initialize(&mut self) -> Result<(), Self::Error>;
    fn enable(&mut self) -> Result<(), Self::Error>;
    fn disable(&mut self) -> Result<(), Self::Error>;
    fn end_of_interrupt(&mut self, irq: IrqNumber) -> Result<(), Self::Error>;
}
