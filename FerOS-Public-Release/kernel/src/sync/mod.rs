//! Kernel synchronization primitives.

pub mod spinlock;

pub use spinlock::{SpinLock, SpinLockGuard};

pub mod smp;
pub use smp::{CpuRegistry, CpuRegistryError, CpuState, DEFAULT_MAX_CPUS, UNKNOWN_APIC_ID};

// Primitivas completas (ticket lock, semáforo, condvar, wait queue, lock tracker).
pub mod primitives;
