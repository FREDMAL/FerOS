use crate::proc::ThreadId;

use super::ready_queue::{QueueError, ReadyQueue};
use super::timer::{SchedulerClock, TimerError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleError {
    QueueFull,
    DuplicateThread,
    Timer(TimerError),
    ContextSwitchFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleDecision {
    KeepRunning(ThreadId),
    SwitchTo(ThreadId),
    Idle,
}

/// Scheduler Round Robin de CPU única, com armazenamento estático.
pub struct Scheduler<const N: usize> {
    ready: ReadyQueue<N>,
    current: Option<ThreadId>,
    clock: SchedulerClock,
}

impl<const N: usize> Scheduler<N> {
    pub fn new(frequency_hz: u64, quantum_ticks: u64) -> Result<Self, ScheduleError> {
        let clock = SchedulerClock::new(frequency_hz, quantum_ticks)
            .map_err(ScheduleError::Timer)?;
        Ok(Self {
            ready: ReadyQueue::new(),
            current: None,
            clock,
        })
    }

    pub fn enqueue(&mut self, id: ThreadId) -> Result<(), ScheduleError> {
        if self.current == Some(id) {
            return Err(ScheduleError::DuplicateThread);
        }
        self.ready.push_back(id).map_err(map_queue_error)
    }

    pub fn remove_ready(&mut self, id: ThreadId) -> Result<(), ScheduleError> {
        self.ready.remove(id).map_err(map_queue_error)
    }

    pub const fn current(&self) -> Option<ThreadId> {
        self.current
    }

    pub const fn ready_count(&self) -> usize {
        self.ready.len()
    }

    /// Deve ser chamado pelo caminho de interrupção do timer.
    /// O chamador decide quando executar `reschedule` fora da parte crítica.
    pub fn on_timer_tick(&mut self) -> bool {
        self.clock.on_tick()
    }

    /// Seleciona a próxima thread e solicita a troca ao backend da arquitetura.
    /// Em falha, a thread escolhida volta à fila e o scheduler fica sem current;
    /// o kernel deve tratar a falha antes de retornar ao fluxo normal.
    pub fn reschedule<B>(&mut self, backend: &mut B) -> Result<ScheduleDecision, ScheduleError>
    where
        B: crate::proc::context::ContextSwitchBackend,
    {
        let previous = self.current.take();

        if let Some(id) = previous {
            self.ready.push_back(id).map_err(map_queue_error)?;
        }

        let next = match self.ready.pop_front() {
            Some(id) => id,
            None => {
                self.current = None;
                return Ok(ScheduleDecision::Idle);
            }
        };

        let previous_raw = previous.map(|id| id.0);
        if backend.switch(previous_raw, next.0).is_err() {
            let _ = self.ready.push_back(next);
            self.current = None;
            return Err(ScheduleError::ContextSwitchFailed);
        }

        self.current = Some(next);
        Ok(ScheduleDecision::SwitchTo(next))
    }

    /// Despacha a primeira thread quando a CPU está ociosa.
    pub fn dispatch_first<B>(&mut self, backend: &mut B) -> Result<ScheduleDecision, ScheduleError>
    where
        B: crate::proc::context::ContextSwitchBackend,
    {
        if let Some(current) = self.current {
            return Ok(ScheduleDecision::KeepRunning(current));
        }
        let next = match self.ready.pop_front() {
            Some(id) => id,
            None => return Ok(ScheduleDecision::Idle),
        };
        if backend.switch(None, next.0).is_err() {
            let _ = self.ready.push_back(next);
            return Err(ScheduleError::ContextSwitchFailed);
        }
        self.current = Some(next);
        Ok(ScheduleDecision::SwitchTo(next))
    }
}

fn map_queue_error(error: QueueError) -> ScheduleError {
    match error {
        QueueError::Full => ScheduleError::QueueFull,
        QueueError::Duplicate | QueueError::NotFound => ScheduleError::DuplicateThread,
    }
}
