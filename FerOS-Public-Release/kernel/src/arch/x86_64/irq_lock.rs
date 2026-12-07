//! x86_64 IRQ-safe spinlock. Saves RFLAGS, masks local maskable interrupts,
//! serializes CPUs with an atomic lock, then restores the previous IF state.

use core::ops::{Deref, DerefMut};
use crate::sync::{SpinLock, SpinLockGuard};

pub struct IrqSpinLock<T> {
    inner: SpinLock<T>,
}

impl<T> IrqSpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self { inner: SpinLock::new(value) }
    }

    pub fn lock(&self) -> IrqSpinLockGuard<'_, T> {
        let saved_flags = save_and_disable_interrupts();
        let guard = self.inner.lock();
        IrqSpinLockGuard {
            guard: Some(guard),
            restore_if: saved_flags & (1 << 9) != 0,
        }
    }

    pub fn try_lock(&self) -> Option<IrqSpinLockGuard<'_, T>> {
        let saved_flags = save_and_disable_interrupts();
        match self.inner.try_lock() {
            Some(guard) => Some(IrqSpinLockGuard {
                guard: Some(guard),
                restore_if: saved_flags & (1 << 9) != 0,
            }),
            None => {
                restore_if(saved_flags & (1 << 9) != 0);
                None
            }
        }
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.inner.get_mut()
    }

    pub fn into_inner(self) -> T {
        self.inner.into_inner()
    }
}

pub struct IrqSpinLockGuard<'a, T> {
    guard: Option<SpinLockGuard<'a, T>>,
    restore_if: bool,
}

impl<T> Deref for IrqSpinLockGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.guard.as_deref().expect("IRQ lock guard released")
    }
}

impl<T> DerefMut for IrqSpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.guard.as_deref_mut().expect("IRQ lock guard released")
    }
}

impl<T> Drop for IrqSpinLockGuard<'_, T> {
    fn drop(&mut self) {
        // Unlock before STI, so an interrupt cannot observe a held lock.
        drop(self.guard.take());
        restore_if(self.restore_if);
    }
}

#[cfg(test)]
#[inline]
fn save_and_disable_interrupts() -> u64 {
    // Testes no host rodam em Ring 3: CLI/STI gerariam #GP (SIGSEGV).
    // Simula IF=0 para exercitar apenas a lógica de exclusão do lock.
    0
}

#[cfg(not(test))]
#[inline]
fn save_and_disable_interrupts() -> u64 {
    let flags: u64;
    // SAFETY: this module is x86_64 ring-0-only; caller must run privileged.
    unsafe {
        core::arch::asm!(
            "pushfq",
            "pop {flags}",
            "cli",
            flags = out(reg) flags,
        );
    }
    flags
}

#[cfg(test)]
#[inline]
fn restore_if(_enable: bool) {}

#[cfg(not(test))]
#[inline]
fn restore_if(enable: bool) {
    if enable {
        // SAFETY: restore IF only when it was set on entry to the critical section.
        unsafe {
            core::arch::asm!("sti", options(nomem, nostack));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IrqSpinLock;

    #[test]
    fn guard_protects_value_and_try_lock_detects_contention() {
        let lock = IrqSpinLock::new(4u64);
        {
            let mut guard = lock.lock();
            *guard += 3;
            assert!(lock.try_lock().is_none());
        }
        let guard = lock.try_lock().expect("lock released by guard");
        assert_eq!(*guard, 7);
    }
}
