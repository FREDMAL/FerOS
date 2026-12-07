#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimerError {
    ZeroFrequency,
    InvalidQuantum,
}

/// Base de tempo lógica. O driver de timer real deverá chamar `on_tick`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchedulerClock {
    frequency_hz: u64,
    quantum_ticks: u64,
    elapsed_ticks: u64,
}

impl SchedulerClock {
    pub const fn new(frequency_hz: u64, quantum_ticks: u64) -> Result<Self, TimerError> {
        if frequency_hz == 0 {
            return Err(TimerError::ZeroFrequency);
        }
        if quantum_ticks == 0 {
            return Err(TimerError::InvalidQuantum);
        }
        Ok(Self {
            frequency_hz,
            quantum_ticks,
            elapsed_ticks: 0,
        })
    }

    /// Retorna true quando o quantum atual terminou.
    pub fn on_tick(&mut self) -> bool {
        self.elapsed_ticks = self.elapsed_ticks.saturating_add(1);
        if self.elapsed_ticks >= self.quantum_ticks {
            self.elapsed_ticks = 0;
            true
        } else {
            false
        }
    }

    /// C16: versão `const` que falha na compilação com parâmetros inválidos (usada pelo `sched::engine`).
    pub const fn checked(frequency_hz: u64, quantum_ticks: u64) -> Self {
        match Self::new(frequency_hz, quantum_ticks) {
            Ok(clock) => clock,
            Err(_) => panic!("SchedulerClock: frequencia e quantum devem ser > 0"),
        }
    }

    /// Ticks já consumidos do quantum atual.
    pub const fn elapsed_ticks(&self) -> u64 {
        self.elapsed_ticks
    }

    /// Ticks que faltam para o quantum atual vencer.
    pub const fn remaining_ticks(&self) -> u64 {
        self.quantum_ticks - self.elapsed_ticks
    }

    /// Recomeça o quantum (nova fatia de tempo).
    pub fn restart(&mut self) {
        self.elapsed_ticks = 0;
    }

    /// Duração do quantum em nanossegundos (para `sched::policy::TimeSliceNs`).
    pub const fn quantum_ns(&self) -> u64 {
        self.quantum_ticks.saturating_mul(1_000_000_000) / self.frequency_hz
    }

    pub const fn frequency_hz(&self) -> u64 {
        self.frequency_hz
    }

    pub const fn quantum_ticks(&self) -> u64 {
        self.quantum_ticks
    }
}
