#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimerMode {
    OneShot,
    Periodic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimerConfig {
    pub frequency_hz: u64,
    pub mode: TimerMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimerError {
    InvalidFrequency,
    BackendUnavailable,
    InvalidDeadline,
}

/// Contract for architecture/platform timer drivers (PIT/APIC, ARM generic
/// timer, SoC timer). Units for deadlines are monotonic nanoseconds.
pub trait TimerDevice {
    type Error;

    fn configure(&mut self, config: TimerConfig) -> Result<(), Self::Error>;
    fn now_ns(&self) -> u64;
    fn set_deadline_ns(&mut self, deadline_ns: u64) -> Result<(), Self::Error>;
    fn acknowledge(&mut self) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TickCounter {
    ticks: u64,
}

impl TickCounter {
    pub const fn new() -> Self { Self { ticks: 0 } }
    pub fn increment(&mut self) -> u64 {
        self.ticks = self.ticks.saturating_add(1);
        self.ticks
    }
    pub const fn get(&self) -> u64 { self.ticks }
}
