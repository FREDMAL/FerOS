/// Scheduler policy identifiers reserved by the kernel ABI.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerPolicy {
    Fifo = 0,
    RoundRobin = 1,
    Priority = 2,
}

/// A bounded time slice expressed in nanoseconds.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TimeSliceNs(pub u64);

impl TimeSliceNs {
    pub const MIN: u64 = 100_000;
    pub const MAX: u64 = 1_000_000_000;

    pub const fn is_valid(self) -> bool {
        self.0 >= Self::MIN && self.0 <= Self::MAX
    }
}
