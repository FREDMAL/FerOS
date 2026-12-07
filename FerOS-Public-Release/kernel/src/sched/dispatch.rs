use crate::proc::ThreadId;

use super::scheduler::{ScheduleDecision, Scheduler};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    NoCurrentThread,
    NotCurrentThread,
}

/// Helpers para bloquear/ceder a CPU sem acoplar o scheduler ao mecanismo
/// de estados da tabela de threads. O gerenciador de processos atualiza estados.
pub fn current_thread<const N: usize>(
    scheduler: &Scheduler<N>,
) -> Option<ThreadId> {
    scheduler.current()
}

pub fn verify_current<const N: usize>(
    scheduler: &Scheduler<N>,
    expected: ThreadId,
) -> Result<(), DispatchError> {
    match scheduler.current() {
        None => Err(DispatchError::NoCurrentThread),
        Some(actual) if actual != expected => Err(DispatchError::NotCurrentThread),
        Some(_) => Ok(()),
    }
}

pub const fn is_idle(decision: ScheduleDecision) -> bool {
    matches!(decision, ScheduleDecision::Idle)
}
