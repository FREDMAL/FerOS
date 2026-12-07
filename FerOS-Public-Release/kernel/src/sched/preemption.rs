use super::scheduler::Scheduler;

/// Resultado mínimo para que o handler do timer sinalize o ponto de
/// reescalonamento. A troca deve ocorrer em contexto seguro após o IRQ.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreemptionRequest {
    None,
    Reschedule,
}

impl PreemptionRequest {
    /// C16: ponte com o mecanismo (`sched::engine::SchedulerIrqState::tick_request`), que conta o quantum com atomicos.
    pub const fn from_expired(expired: bool) -> Self {
        if expired { Self::Reschedule } else { Self::None }
    }

    pub const fn is_reschedule(self) -> bool {
        matches!(self, Self::Reschedule)
    }
}

pub fn on_timer_tick<const N: usize>(
    scheduler: &mut Scheduler<N>,
) -> PreemptionRequest {
    if scheduler.on_timer_tick() {
        PreemptionRequest::Reschedule
    } else {
        PreemptionRequest::None
    }
}
