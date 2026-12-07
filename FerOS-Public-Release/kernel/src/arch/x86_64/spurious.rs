//! Minimal spurious-interrupt accounting for the xAPIC vector 0xFF.
//! The handler deliberately performs no EOI and no logging.

use core::sync::atomic::{AtomicU64, Ordering};

static SPURIOUS_COUNT: AtomicU64 = AtomicU64::new(0);

/// Record one delivery of the architectural APIC spurious vector.
#[inline]
pub fn record() {
    SPURIOUS_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// Return the number of spurious-vector entries observed since boot.
pub fn count() -> u64 {
    SPURIOUS_COUNT.load(Ordering::Relaxed)
}
