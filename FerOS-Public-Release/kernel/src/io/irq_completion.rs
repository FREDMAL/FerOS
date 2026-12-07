//! C3.145: mailboxes de conclusao IRQ-safe.
//!
//! A IRQ apenas publica dados atomicos; o consumidor em contexto normal retira
//! o evento e pode acordar WaitQueues. Cada vetor tem uma vaga pendente: eventos
//! repetidos enquanto a vaga estiver ocupada sao recusados (o chamador deve
//! contabilizar/coalescer a condicao no proprio dispositivo).
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU8, Ordering};

pub const MAX_IRQ_SOURCES: usize = 256;
const FREE: u8 = 0;
const WRITING: u8 = 1;
const READY: u8 = 2;
const READING: u8 = 3;

pub struct IrqCompletionMailboxes {
    state: [AtomicU8; MAX_IRQ_SOURCES],
    request_id: [AtomicU32; MAX_IRQ_SOURCES],
    status: [AtomicI32; MAX_IRQ_SOURCES],
}

impl IrqCompletionMailboxes {
    pub const fn new() -> Self {
        Self {
            state: [const { AtomicU8::new(FREE) }; MAX_IRQ_SOURCES],
            request_id: [const { AtomicU32::new(0) }; MAX_IRQ_SOURCES],
            status: [const { AtomicI32::new(0) }; MAX_IRQ_SOURCES],
        }
    }

    /// Publica uma conclusao sem locks, alocacao ou acesso ao scheduler.
    /// `false` significa que a vaga daquele vetor ainda nao foi consumida.
    pub fn publish(&self, source: u8, request_id: u32, status: i32) -> bool {
        let i = source as usize;
        if self.state[i].compare_exchange(FREE, WRITING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return false;
        }
        self.request_id[i].store(request_id, Ordering::Relaxed);
        self.status[i].store(status, Ordering::Relaxed);
        self.state[i].store(READY, Ordering::Release);
        true
    }

    /// Retira uma conclusao em contexto diferido. `None` quando nao ha evento.
    pub fn take(&self, source: u8) -> Option<IrqCompletion> {
        let i = source as usize;
        if self.state[i].compare_exchange(READY, READING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return None;
        }
        let event = IrqCompletion {
            source,
            request_id: self.request_id[i].load(Ordering::Relaxed),
            status: self.status[i].load(Ordering::Relaxed),
        };
        self.state[i].store(FREE, Ordering::Release);
        Some(event)
    }

    pub fn is_pending(&self, source: u8) -> bool {
        self.state[source as usize].load(Ordering::Acquire) == READY
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IrqCompletion {
    pub source: u8,
    pub request_id: u32,
    /// Zero indica sucesso; valores negativos/positivos pertencem ao driver.
    pub status: i32,
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn publishes_and_consumes_payload_with_release_acquire() {
        let q = IrqCompletionMailboxes::new();
        assert!(q.publish(0x2E, 77, -5));
        assert!(q.is_pending(0x2E));
        assert_eq!(q.take(0x2E), Some(IrqCompletion { source: 0x2E, request_id: 77, status: -5 }));
        assert!(!q.is_pending(0x2E));
        assert_eq!(q.take(0x2E), None);
    }

    #[test]
    fn duplicate_pending_completion_is_not_allowed_to_overwrite() {
        let q = IrqCompletionMailboxes::new();
        assert!(q.publish(14, 1, 0));
        assert!(!q.publish(14, 2, 9));
        assert_eq!(q.take(14).unwrap().request_id, 1);
        assert!(q.publish(14, 2, 9));
        assert_eq!(q.take(14).unwrap().status, 9);
    }

    #[test]
    fn different_irq_sources_have_independent_slots() {
        let q = IrqCompletionMailboxes::new();
        assert!(q.publish(14, 10, 0));
        assert!(q.publish(11, 20, 0));
        assert_eq!(q.take(11).unwrap().request_id, 20);
        assert_eq!(q.take(14).unwrap().request_id, 10);
    }
}

/// Mailboxes globais: escritas pelo handler e consumidas pelo laco diferido.
pub static IRQ_COMPLETIONS: IrqCompletionMailboxes = IrqCompletionMailboxes::new();
