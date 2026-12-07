//! Minimal no_std spinlock for protecting shared kernel data.
//!
//! The lock uses Acquire/Release ordering and an RAII guard. It does not disable
//! local interrupts: callers must not acquire it from an interrupt handler that
//! can preempt code holding the same lock. Use an IRQ-save wrapper before enabling
//! timer/APIC interrupts or sharing a lock with interrupt context.

use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

/// A non-reentrant spinlock protecting one value.
pub struct SpinLock<T: ?Sized> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: moving the lock is safe when the protected value can be sent to
// another thread; access to the value is serialized by `locked`.
unsafe impl<T: ?Sized + Send> Send for SpinLock<T> {}

// SAFETY: shared access to the lock only exposes the value while a guard owns
// the lock. The atomic flag serializes all such guards across CPUs.
unsafe impl<T: ?Sized + Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    /// Creates an unlocked spinlock containing `value`.
    pub const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    /// Acquires the lock, spinning until it becomes available.
    ///
    /// This is not interrupt-safe by itself. Do not call from an interrupt
    /// handler if the interrupted context may hold this lock.
    pub fn lock(&self) -> SpinLockGuard<'_, T> {
        loop {
            if let Some(guard) = self.try_lock() {
                return guard;
            }
            while self.locked.load(Ordering::Relaxed) {
                spin_loop();
            }
        }
    }

    /// Attempts to acquire the lock without waiting.
    pub fn try_lock(&self) -> Option<SpinLockGuard<'_, T>> {
        if self.locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            // SAFETY: successful compare_exchange gives this caller exclusive
            // ownership until the returned guard is dropped.
            Some(unsafe { self.guard_unchecked() })
        } else {
            None
        }
    }

    /// Returns a mutable reference when the lock itself is exclusively borrowed.
    pub fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }

    /// Consumes the lock and returns the protected value.
    pub fn into_inner(self) -> T
    where
        T: Sized,
    {
        self.value.into_inner()
    }

    /// Builds a guard after the caller has acquired `locked`.
    ///
    /// # Safety
    /// The caller must own the lock and keep it held until the guard is dropped.
    unsafe fn guard_unchecked(&self) -> SpinLockGuard<'_, T> {
        SpinLockGuard { lock: self }
    }
}

/// RAII lock guard. Dropping it releases the lock.
pub struct SpinLockGuard<'a, T: ?Sized> {
    lock: &'a SpinLock<T>,
}

impl<T: ?Sized> Deref for SpinLockGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        // SAFETY: this guard owns the lock, so no mutable guard can coexist.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T: ?Sized> DerefMut for SpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // SAFETY: this guard uniquely owns the lock.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T: ?Sized> Drop for SpinLockGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::SpinLock;

    #[test]
    fn guard_protects_mutation_and_releases_on_drop() {
        let lock = SpinLock::new(7u64);
        {
            let mut value = lock.lock();
            *value += 5;
        }
        assert_eq!(*lock.lock(), 12);
    }

    #[test]
    fn try_lock_fails_while_guard_is_alive() {
        let lock = SpinLock::new(1u8);
        let guard = lock.lock();
        assert!(lock.try_lock().is_none());
        drop(guard);
        let acquired = lock.try_lock();
        assert!(acquired.is_some());
        drop(acquired);
    }

    #[test]
    fn get_mut_and_into_inner_work() {
        let mut lock = SpinLock::new(3u32);
        *lock.get_mut() = 9;
        assert_eq!(lock.into_inner(), 9);
    }
}
