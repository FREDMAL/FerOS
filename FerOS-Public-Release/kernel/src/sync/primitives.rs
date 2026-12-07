//! Primitivas de sincronização do kernel FerOS (C3.141).
//!
//! Implementações `no_std`, sem alocação e sem dependências externas.
//! Esperas são spin-wait nesta etapa; integração com bloqueio/parking do
//! escalonador permanece uma etapa posterior. Não usar em caminhos longos
//! nem manter travas durante I/O bloqueante.

use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Erros explícitos para operações de sincronização.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyncError {
    /// A contagem do semáforo atingiu o limite representável.
    SemaphoreOverflow,
    /// A pilha de rastreamento de travas ficou cheia.
    LockStackFull,
    /// A fila de espera atingiu sua capacidade fixa.
    WaitQueueFull,
    /// O slot solicitado já está registrado na fila.
    WaiterAlreadyQueued,
    /// A ordem de aquisição violaria a hierarquia declarada.
    LockOrderViolation { held_rank: u16, requested_rank: u16 },
    /// A trava liberada não é a última registrada.
    UnlockOrderViolation,
}

/// Spinlock FIFO por ticket. A ordem de chegada é preservada entre CPUs.
pub struct TicketLock<T> {
    next: AtomicUsize,
    serving: AtomicUsize,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Send for TicketLock<T> {}
unsafe impl<T: Send> Sync for TicketLock<T> {}

impl<T> TicketLock<T> {
    pub const fn new(value: T) -> Self {
        Self {
            next: AtomicUsize::new(0),
            serving: AtomicUsize::new(0),
            value: UnsafeCell::new(value),
        }
    }

    pub fn lock(&self) -> TicketGuard<'_, T> {
        let ticket = self.next.fetch_add(1, Ordering::Relaxed);
        while self.serving.load(Ordering::Acquire) != ticket {
            spin_loop();
        }
        TicketGuard { lock: self }
    }

    pub fn try_lock(&self) -> Option<TicketGuard<'_, T>> {
        let serving = self.serving.load(Ordering::Acquire);
        self.next
            .compare_exchange(serving, serving.wrapping_add(1), Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| TicketGuard { lock: self })
    }

    pub fn is_locked(&self) -> bool {
        self.next.load(Ordering::Relaxed) != self.serving.load(Ordering::Acquire)
    }
}

pub struct TicketGuard<'a, T> {
    lock: &'a TicketLock<T>,
}

impl<T> Deref for TicketGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: somente o ticket servido possui acesso exclusivo.
        unsafe { &*self.lock.value.get() }
    }
}
impl<T> DerefMut for TicketGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: somente o ticket servido possui acesso exclusivo.
        unsafe { &mut *self.lock.value.get() }
    }
}
impl<T> Drop for TicketGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.serving.fetch_add(1, Ordering::Release);
    }
}

/// Spinlock simples para seções críticas curtas.
pub struct SpinLock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}
unsafe impl<T: Send> Send for SpinLock<T> {}
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> SpinGuard<'_, T> {
        while self.held.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.held.load(Ordering::Relaxed) {
                spin_loop();
            }
        }
        SpinGuard { lock: self }
    }

    pub fn try_lock(&self) -> Option<SpinGuard<'_, T>> {
        self.held.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok().map(|_| SpinGuard { lock: self })
    }

    pub fn is_locked(&self) -> bool {
        self.held.load(Ordering::Relaxed)
    }
}

pub struct SpinGuard<'a, T> { lock: &'a SpinLock<T> }
impl<T> Deref for SpinGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T { unsafe { &*self.lock.value.get() } }
}
impl<T> DerefMut for SpinGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T { unsafe { &mut *self.lock.value.get() } }
}
impl<T> Drop for SpinGuard<'_, T> {
    fn drop(&mut self) { self.lock.held.store(false, Ordering::Release); }
}

/// Mutex de kernel com semântica de exclusão mútua; atualmente spin-based.
pub type KernelMutex<T> = SpinLock<T>;

/// Semáforo contador. acquire() aguarda ativamente; try_acquire() não bloqueia.
pub struct Semaphore {
    permits: AtomicUsize,
}
impl Semaphore {
    pub const fn new(initial_permits: usize) -> Self {
        Self { permits: AtomicUsize::new(initial_permits) }
    }

    pub fn available(&self) -> usize {
        self.permits.load(Ordering::Acquire)
    }

    pub fn try_acquire(&self) -> bool {
        let mut current = self.permits.load(Ordering::Acquire);
        loop {
            if current == 0 { return false; }
            match self.permits.compare_exchange_weak(
                current, current - 1, Ordering::AcqRel, Ordering::Acquire
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    pub fn acquire(&self) {
        while !self.try_acquire() { spin_loop(); }
    }

    pub fn release(&self) -> Result<usize, SyncError> {
        let mut current = self.permits.load(Ordering::Acquire);
        loop {
            let Some(next) = current.checked_add(1) else {
                return Err(SyncError::SemaphoreOverflow);
            };
            match self.permits.compare_exchange_weak(
                current, next, Ordering::AcqRel, Ordering::Acquire
            ) {
                Ok(_) => return Ok(next),
                Err(actual) => current = actual,
            }
        }
    }
}

/// Variável de condição baseada em geração. O chamador deve sempre revalidar
/// seu predicado após o retorno, mantendo o mutex associado no protocolo.
pub struct ConditionVariable {
    generation: AtomicUsize,
}
impl ConditionVariable {
    pub const fn new() -> Self { Self { generation: AtomicUsize::new(0) } }
    pub fn generation(&self) -> usize { self.generation.load(Ordering::Acquire) }
    pub fn notify_one(&self) { self.generation.fetch_add(1, Ordering::Release); }
    pub fn notify_all(&self) { self.generation.fetch_add(1, Ordering::Release); }
    pub fn wait_for_change(&self, observed_generation: usize) -> usize {
        let mut current = self.generation();
        while current == observed_generation {
            spin_loop();
            current = self.generation();
        }
        current
    }
}
impl Default for ConditionVariable {
    fn default() -> Self { Self::new() }
}


/// Fila FIFO limitada de threads aguardando um evento.
///
/// A fila armazena slots do scheduler, não ponteiros: sua vida útil não depende
/// de processos e não há alocação dinâmica. O chamador deve serializar mutações
/// (normalmente sob a trava global do scheduler) e só marcar a thread como
/// bloqueada depois de confirmar `enqueue`, evitando perder notificações.
pub struct WaitQueue<const N: usize = 32> {
    slots: [Option<usize>; N],
    len: usize,
}

impl<const N: usize> WaitQueue<N> {
    pub const fn new() -> Self { Self { slots: [None; N], len: 0 } }
    pub fn len(&self) -> usize { self.len }
    pub const fn capacity(&self) -> usize { N }
    pub fn is_empty(&self) -> bool { self.len == 0 }

    pub fn enqueue(&mut self, slot: usize) -> Result<(), SyncError> {
        if self.slots[..self.len].iter().any(|entry| *entry == Some(slot)) {
            return Err(SyncError::WaiterAlreadyQueued);
        }
        if self.len == N { return Err(SyncError::WaitQueueFull); }
        self.slots[self.len] = Some(slot);
        self.len += 1;
        Ok(())
    }

    /// Remove e retorna o primeiro slot da fila.
    pub fn wake_one(&mut self) -> Option<usize> {
        if self.len == 0 { return None; }
        let first = self.slots[0].take();
        for i in 1..self.len { self.slots[i - 1] = self.slots[i].take(); }
        self.len -= 1;
        first
    }

    /// Remove um slot específico, por exemplo quando uma thread termina.
    pub fn remove(&mut self, slot: usize) -> bool {
        let Some(index) = self.slots[..self.len].iter().position(|entry| *entry == Some(slot)) else { return false; };
        for i in index + 1..self.len { self.slots[i - 1] = self.slots[i].take(); }
        self.len -= 1;
        self.slots[self.len] = None;
        true
    }

    /// Acorda até `out.len()` threads, preservando a ordem FIFO.
    pub fn wake_all(&mut self, out: &mut [usize]) -> usize {
        let mut count = 0;
        while count < out.len() {
            match self.wake_one() { Some(slot) => { out[count] = slot; count += 1; }, None => break }
        }
        count
    }
}
impl<const N: usize> Default for WaitQueue<N> { fn default() -> Self { Self::new() } }

/// Rastreador explícito por contexto/CPU. Cada CPU deve possuir seu próprio
/// LockTracker; ele não usa TLS nem estado global oculto.
pub struct LockTracker<const N: usize = 16> {
    ranks: [u16; N],
    depth: usize,
}
impl<const N: usize> LockTracker<N> {
    pub const fn new() -> Self { Self { ranks: [0; N], depth: 0 } }
    pub fn depth(&self) -> usize { self.depth }
    pub fn highest_rank(&self) -> Option<u16> {
        if self.depth == 0 { None } else { Some(self.ranks[self.depth - 1]) }
    }
    pub fn enter(&mut self, rank: u16) -> Result<(), SyncError> {
        if let Some(held) = self.highest_rank() {
            if rank < held {
                return Err(SyncError::LockOrderViolation { held_rank: held, requested_rank: rank });
            }
        }
        if self.depth == N { return Err(SyncError::LockStackFull); }
        self.ranks[self.depth] = rank;
        self.depth += 1;
        Ok(())
    }
    pub fn exit(&mut self, rank: u16) -> Result<(), SyncError> {
        if self.depth == 0 || self.ranks[self.depth - 1] != rank {
            return Err(SyncError::UnlockOrderViolation);
        }
        self.depth -= 1;
        Ok(())
    }
}
impl<const N: usize> Default for LockTracker<N> {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn ticket_lock_mutates_and_releases() {
        let lock = TicketLock::new(4usize);
        { let mut guard = lock.lock(); *guard += 3; }
        assert_eq!(*lock.lock(), 7);
        assert!(!lock.is_locked());
    }

    #[test]
    fn spinlock_try_lock_is_exclusive() {
        let lock = SpinLock::new(9u32);
        let guard = lock.try_lock().unwrap();
        assert!(lock.try_lock().is_none());
        assert_eq!(*guard, 9);
        drop(guard);
        assert!(lock.try_lock().is_some());
    }

    #[test]
    fn semaphore_counts_and_rejects_empty() {
        let sem = Semaphore::new(1);
        assert!(sem.try_acquire());
        assert!(!sem.try_acquire());
        assert_eq!(sem.release(), Ok(1));
        assert_eq!(sem.available(), 1);
    }

    #[test]
    fn semaphore_detects_overflow() {
        let sem = Semaphore::new(usize::MAX);
        assert_eq!(sem.release(), Err(SyncError::SemaphoreOverflow));
    }

    #[test]
    fn condition_variable_observes_generation() {
        let cv = ConditionVariable::new();
        let old = cv.generation();
        cv.notify_all();
        assert_ne!(cv.wait_for_change(old), old);
    }

    #[test]
    fn lock_tracker_enforces_order_and_lifo() {
        let mut tracker = LockTracker::<4>::new();
        assert_eq!(tracker.enter(10), Ok(()));
        assert_eq!(tracker.enter(20), Ok(()));
        assert!(matches!(tracker.enter(5), Err(SyncError::LockOrderViolation { .. })));
        assert_eq!(tracker.exit(10), Err(SyncError::UnlockOrderViolation));
        assert_eq!(tracker.exit(20), Ok(()));
        assert_eq!(tracker.exit(10), Ok(()));
    }

    #[test]
    fn lock_tracker_detects_capacity() {
        let mut tracker = LockTracker::<1>::new();
        assert_eq!(tracker.enter(1), Ok(()));
        assert_eq!(tracker.enter(2), Err(SyncError::LockStackFull));
    }

    #[test]
    fn wait_queue_is_fifo_and_wakes_one_at_a_time() {
        let mut q = WaitQueue::<3>::new();
        q.enqueue(4).unwrap(); q.enqueue(7).unwrap(); q.enqueue(9).unwrap();
        assert_eq!(q.wake_one(), Some(4));
        assert_eq!(q.wake_one(), Some(7));
        assert_eq!(q.wake_one(), Some(9));
        assert_eq!(q.wake_one(), None);
    }

    #[test]
    fn wait_queue_rejects_duplicates_and_overflow() {
        let mut q = WaitQueue::<1>::new();
        q.enqueue(2).unwrap();
        assert_eq!(q.enqueue(2), Err(SyncError::WaiterAlreadyQueued));
        assert_eq!(q.enqueue(3), Err(SyncError::WaitQueueFull));
    }

    #[test]
    fn wait_queue_remove_and_wake_all_preserve_order() {
        let mut q = WaitQueue::<4>::new();
        q.enqueue(1).unwrap(); q.enqueue(2).unwrap(); q.enqueue(3).unwrap();
        assert!(q.remove(2)); assert!(!q.remove(2));
        let mut out = [usize::MAX; 4];
        assert_eq!(q.wake_all(&mut out), 2);
        assert_eq!(&out[..2], &[1, 3]);
        assert!(q.is_empty());
    }

}
