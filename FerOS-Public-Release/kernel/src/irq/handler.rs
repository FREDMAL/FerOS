use super::{IrqNumber, IrqResult, Vector};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InterruptContext {
    pub vector: Vector,
    pub irq: Option<IrqNumber>,
    pub instruction_pointer: u64,
    pub stack_pointer: u64,
    pub error_code: Option<u64>,
}

pub trait InterruptHandler {
    fn handle(&mut self, context: &mut InterruptContext) -> IrqResult;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    VectorOutOfRange,
    NoHandler,
}

/// Dispatcher limitado, sem alocação dinâmica. A instalação dos vetores
/// físicos continua sendo responsabilidade do backend da arquitetura.
pub struct HandlerTable<const N: usize> {
    slots: [Option<fn(&mut InterruptContext) -> IrqResult>; N],
}

impl<const N: usize> HandlerTable<N> {
    pub const fn new() -> Self {
        Self { slots: [None; N] }
    }

    pub fn install(
        &mut self,
        vector: Vector,
        handler: fn(&mut InterruptContext) -> IrqResult,
    ) -> Result<(), DispatchError> {
        let index = vector.0 as usize;
        let slot = self.slots.get_mut(index).ok_or(DispatchError::VectorOutOfRange)?;
        *slot = Some(handler);
        Ok(())
    }

    pub fn dispatch(
        &self,
        context: &mut InterruptContext,
    ) -> Result<IrqResult, DispatchError> {
        let index = context.vector.0 as usize;
        let handler = self.slots.get(index)
            .and_then(|entry| *entry)
            .ok_or(DispatchError::NoHandler)?;
        Ok(handler(context))
    }
}
