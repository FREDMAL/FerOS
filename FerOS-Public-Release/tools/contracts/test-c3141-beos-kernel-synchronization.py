#!/usr/bin/env python3
"""Contratos estáticos C3.141; não substitui cargo test nem testes SMP reais."""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
SYNC = ROOT / "kernel/src/sync/primitives.rs"
SYNC_MOD = (ROOT / "kernel/src/sync/mod.rs").read_text()  # C14: sem fachada architecture/
LIB = (ROOT / "kernel/src/lib.rs").read_text()
SRC = SYNC.read_text()
checks = {
    "ticket lock FIFO uses ticket counters": "next: AtomicUsize" in SRC and "serving: AtomicUsize" in SRC,
    "ticket lock acquire ordering": "Ordering::Acquire" in SRC and "Ordering::Release" in SRC,
    "spinlock compare-exchange": "compare_exchange_weak(false, true" in SRC,
    "mutex facade": "pub type KernelMutex<T> = SpinLock<T>;" in SRC,
    "semaphore nonblocking acquire": "pub fn try_acquire(&self) -> bool" in SRC,
    "semaphore overflow protection": "SemaphoreOverflow" in SRC and "checked_add(1)" in SRC,
    "condition variable generation": "pub struct ConditionVariable" in SRC and "wait_for_change" in SRC,
    "lock rank validation": "LockOrderViolation" in SRC and "pub fn enter(&mut self, rank: u16)" in SRC,
    "LIFO unlock validation": "UnlockOrderViolation" in SRC,
    "bounded lock tracking": "pub struct LockTracker<const N: usize = 16>" in SRC,
    "unit tests included": "#[cfg(test)]" in SRC and "fn lock_tracker_detects_capacity()" in SRC,
    "sync::primitives exportado": "pub mod primitives;" in SYNC_MOD,
    "sync declarado no kernel": "pub mod sync;" in LIB,
    "no external synchronization crate": "extern crate" not in SRC,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'FAIL'}] {name}")
print(f"C3.141: {len(checks) - len(failed)}/{len(checks)} contratos")
sys.exit(1 if failed else 0)
