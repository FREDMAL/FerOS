//! C3.147: fila fixa de requisicoes ATA com tickets e conclusao consultavel.
//!
//! A fila e protegida pelo BKL no chamador. `submit`/`try_take` sao nao-bloqueantes;
//! consumidores que precisem dormir associam-se a `WAIT_QUEUE_ID` e revalidam o
//! ticket depois do despertar. O backend Ring 3 e serial; a chamada VFS cliente
//! ainda e sincrona, embora o contexto do driver agora aguarde IRQ14 sem polling.

pub const WAIT_QUEUE_ID: u32 = 0x7fff_fffd;
pub const DEFAULT_CAPACITY: usize = 16;

const FREE: u8 = 0;
const QUEUED: u8 = 1;
const ISSUED: u8 = 2;
const COMPLETE: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtaRequest {
    pub id: u32,
    pub op: u32,
    pub lba: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueError { Full, InvalidTicket, NotIssued }

#[derive(Clone, Copy)]
struct Entry {
    state: u8,
    request: AtaRequest,
    result: i64,
}
impl Entry {
    const EMPTY: Self = Self { state: FREE, request: AtaRequest { id: 0, op: 0, lba: 0 }, result: 0 };
}

pub struct AtaRequestQueue<const N: usize = DEFAULT_CAPACITY> {
    entries: [Entry; N],
    fifo: [u32; N],
    head: usize,
    tail: usize,
    len: usize,
    next_id: u32,
}
impl<const N: usize> AtaRequestQueue<N> {
    pub const fn new() -> Self {
        Self { entries: [Entry::EMPTY; N], fifo: [0; N], head: 0, tail: 0, len: 0, next_id: 1 }
    }
    fn find(&self, id: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.state != FREE && e.request.id == id)
    }
    /// Registra um pedido e devolve seu ticket. Nunca sobrescreve pedidos ativos.
    pub fn submit(&mut self, op: u32, lba: u32) -> Result<u32, QueueError> {
        if N == 0 || self.len == N { return Err(QueueError::Full); }
        let Some(slot) = self.entries.iter().position(|e| e.state == FREE) else { return Err(QueueError::Full) };
        let mut id = self.next_id.max(1);
        while self.find(id).is_some() { id = id.wrapping_add(1).max(1); }
        self.next_id = id.wrapping_add(1).max(1);
        let request = AtaRequest { id, op, lba };
        self.entries[slot] = Entry { state: QUEUED, request, result: 0 };
        self.fifo[self.tail] = id;
        self.tail = (self.tail + 1) % N;
        self.len += 1;
        Ok(id)
    }
    /// Retira o proximo pedido pendente e marca-o como emitido.
    pub fn try_take(&mut self) -> Option<AtaRequest> {
        if N == 0 { return None; }
        while self.len != 0 {
            let id = self.fifo[self.head];
            self.head = (self.head + 1) % N;
            self.len -= 1;
            let Some(i) = self.find(id) else { continue; }; // ticket cancelado
            if self.entries[i].state != QUEUED { continue; }
            self.entries[i].state = ISSUED;
            return Some(self.entries[i].request);
        }
        None
    }
    /// Publica o resultado de um pedido em andamento.
    pub fn complete(&mut self, id: u32, result: i64) -> Result<(), QueueError> {
        let i = self.find(id).ok_or(QueueError::InvalidTicket)?;
        if self.entries[i].state != ISSUED { return Err(QueueError::NotIssued); }
        self.entries[i].result = result;
        self.entries[i].state = COMPLETE;
        Ok(())
    }
    /// Consulta sem bloquear; `None` significa ainda pendente ou ticket invalido.
    pub fn poll(&mut self, id: u32) -> Option<i64> {
        let i = self.find(id)?;
        if self.entries[i].state != COMPLETE { return None; }
        let result = self.entries[i].result;
        self.entries[i] = Entry::EMPTY;
        Some(result)
    }
    /// Cancela somente pedidos ainda nao emitidos.
    pub fn cancel(&mut self, id: u32) -> Result<(), QueueError> {
        let i = self.find(id).ok_or(QueueError::InvalidTicket)?;
        if self.entries[i].state != QUEUED { return Err(QueueError::NotIssued); }
        self.entries[i] = Entry::EMPTY;
        // FIFO pode conter um ticket cancelado; try_take o ignora.
        Ok(())
    }
    pub fn queued(&self) -> usize { self.len }
    pub fn active(&self) -> usize { self.entries.iter().filter(|e| e.state == ISSUED).count() }
}
impl<const N: usize> Default for AtaRequestQueue<N> { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test] fn submit_take_complete_poll_lifecycle() {
        let mut q = AtaRequestQueue::<2>::new();
        let id = q.submit(1, 42).unwrap();
        assert_eq!(q.queued(), 1);
        assert_eq!(q.try_take(), Some(AtaRequest { id, op: 1, lba: 42 }));
        assert_eq!(q.active(), 1);
        assert_eq!(q.poll(id), None);
        q.complete(id, -5).unwrap();
        assert_eq!(q.poll(id), Some(-5));
        assert_eq!(q.poll(id), None);
    }
    #[test] fn bounded_queue_refuses_overflow_without_overwrite() {
        let mut q = AtaRequestQueue::<1>::new();
        let id = q.submit(1, 1).unwrap();
        assert_eq!(q.submit(2, 2), Err(QueueError::Full));
        assert_eq!(q.try_take().unwrap().id, id);
    }
    #[test] fn cancel_only_queued_and_stale_fifo_entry_is_skipped() {
        let mut q = AtaRequestQueue::<3>::new();
        let a = q.submit(1, 10).unwrap();
        let b = q.submit(2, 20).unwrap();
        q.cancel(a).unwrap();
        assert_eq!(q.try_take().unwrap().id, b);
        assert_eq!(q.cancel(b), Err(QueueError::NotIssued));
    }
    #[test] fn invalid_and_duplicate_completion_are_rejected() {
        let mut q = AtaRequestQueue::<2>::new();
        assert_eq!(q.complete(99, 0), Err(QueueError::InvalidTicket));
        let id = q.submit(1, 0).unwrap();
        assert_eq!(q.complete(id, 0), Err(QueueError::NotIssued));
        q.try_take(); q.complete(id, 0).unwrap();
        assert_eq!(q.complete(id, 1), Err(QueueError::NotIssued));
    }
}
