//! C3.149: fila de requisicoes VFS de bloco com tickets e conclusao por cliente.
//!
//! A fila de bloco e bounded e nao aloca memoria. `submit`/`try_take`/`poll` sao nao
//! bloqueantes; uma requisicao em voo nunca e sobrescrita e cada cliente consulta seu ticket.
//! C3.150 adiciona uma fila de syscalls cliente/worker: a BKL e liberada durante o driver
//! Ring 3 e a espera da IRQ, enquanto o worker serializa o estado VFS. O canal ATA primario
//! ainda aceita uma transferencia fisica por vez.

use crate::io::storage::SECTOR_SIZE;

pub const CAPACITY: usize = 16;
pub const WAIT_QUEUE_ID: u32 = 0x7fff_fffc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VfsIoOp { Read = 1, Write = 2 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VfsIoRequest {
    pub ticket: u32,
    pub client: u32,
    pub op: VfsIoOp,
    pub lba: u32,
    pub data: [u8; SECTOR_SIZE],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VfsIoCompletion { pub ticket: u32, pub client: u32, pub status: i64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueError { Full, InvalidTicket, NotIssued }

/// C3.150: fila de trabalho VFS. O processo cliente entrega o syscall e dorme;
/// o worker do kernel executa o pedido em contexto do scheduler e publica RAX
/// no contexto do cliente antes de acorda-lo. A fila nao guarda ponteiros Ring 3.
pub const WORK_QUEUE_ID: u32 = 0x7fff_fffb;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VfsWorkItem {
    pub slot: usize,
    /// Identidade contra reutilização ABA do slot enquanto o pedido está na fila.
    pub owner_pid: u32,
    pub thread_id: u32,
    pub syscall: u64,
    pub args: [u64; 6],
    /// C18: quando entrou na fila (ms desde o boot), para medir a espera.
    pub queued_ms: u64,
    /// C18: bytes ja lidos/gravados de um `read`/`write` grande feito em fatias (ver `slice_args`).
    pub done: u64,
}

/// C18: um `read`/`write` maior que isto vai em fatias: o trabalhador VFS e um so (serializado) e uma gravacao de
/// 600 KB no disco segurava todo mundo, inclusive a interface, por 7 s. Entre uma fatia e outra os pedidos dos outros
/// processos andam; o cliente continua dormindo e recebe o total no fim, como se fosse uma chamada so.
pub const SLICE_BYTES: u64 = 16 * 1024;

/// Argumentos da proxima fatia de um `read`/`write` (`fd, ptr, len`) e o tamanho dela. `None` = nao fatia.
pub fn slice_args(syscall: u64, args: [u64; 6], done: u64, read_nr: u64, write_nr: u64) -> Option<([u64; 6], u64)> {
    if syscall != read_nr && syscall != write_nr { return None; }
    let len = args[2];
    if len <= SLICE_BYTES && done == 0 { return None; }
    let n = (len - done.min(len)).min(SLICE_BYTES);
    let mut a = args;
    a[1] = args[1].wrapping_add(done);
    a[2] = n;
    Some((a, n))
}

/// Junta o resultado de uma fatia: `Ok(Some(total))` = acabou com esse total; `Ok(None)` = falta, volta para a fila.
pub fn slice_merge(done: u64, len: u64, want: u64, ret: i64) -> Result<Option<i64>, ()> {
    if ret < 0 { return Ok(Some(if done > 0 { done as i64 } else { ret })); }
    let total = done + ret as u64;
    if ret as u64 == want && total < len { return Err(()); }
    Ok(Some(total as i64))
}

pub struct VfsWorkQueue<const N: usize> {
    entries: [Option<VfsWorkItem>; N],
    head: usize,
    tail: usize,
    len: usize,
}

impl<const N: usize> VfsWorkQueue<N> {
    pub const fn new() -> Self {
        Self { entries: [None; N], head: 0, tail: 0, len: 0 }
    }

    pub fn push(&mut self, item: VfsWorkItem) -> Result<(), QueueError> {
        if N == 0 || self.len == N { return Err(QueueError::Full); }
        self.entries[self.tail] = Some(item);
        self.tail = (self.tail + 1) % N;
        self.len += 1;
        Ok(())
    }

    pub fn peek(&self) -> Option<VfsWorkItem> {
        if N == 0 || self.len == 0 { None } else { self.entries[self.head] }
    }

    pub fn pop(&mut self) -> Option<VfsWorkItem> {
        if N == 0 || self.len == 0 { return None; }
        let item = self.entries[self.head].take();
        self.head = (self.head + 1) % N;
        self.len -= 1;
        item
    }

    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
    /// C18: o `i`-esimo da fila (0 = cabeca).
    pub fn get(&self, i: usize) -> Option<VfsWorkItem> {
        if i >= self.len { None } else { self.entries[(self.head + i) % N] }
    }
    /// C18: tira o `i`-esimo da fila (os de tras andam uma posicao; a ordem dos outros se mantem).
    pub fn remove_at(&mut self, i: usize) -> Option<VfsWorkItem> {
        if i >= self.len { return None; }
        let item = self.entries[(self.head + i) % N].take();
        for k in i..self.len - 1 {
            let (a, b) = ((self.head + k) % N, (self.head + k + 1) % N);
            self.entries[a] = self.entries[b].take();
        }
        self.tail = (self.tail + N - 1) % N;
        self.len -= 1;
        item
    }
}

impl<const N: usize> Default for VfsWorkQueue<N> {
    fn default() -> Self { Self::new() }
}

const FREE: u8 = 0;
const QUEUED: u8 = 1;
const ISSUED: u8 = 2;
const COMPLETE: u8 = 3;

#[derive(Clone, Copy)]
struct Entry {
    state: u8,
    request: VfsIoRequest,
    status: i64,
}
impl Entry {
    const EMPTY: Self = Self {
        state: FREE,
        request: VfsIoRequest { ticket: 0, client: 0, op: VfsIoOp::Read, lba: 0, data: [0; SECTOR_SIZE] },
        status: 0,
    };
}

pub struct VfsIoQueue<const N: usize = CAPACITY> {
    entries: [Entry; N],
    fifo: [u32; N],
    head: usize,
    tail: usize,
    len: usize,
    next_ticket: u32,
}

impl<const N: usize> VfsIoQueue<N> {
    pub const fn new() -> Self {
        Self { entries: [Entry::EMPTY; N], fifo: [0; N], head: 0, tail: 0, len: 0, next_ticket: 1 }
    }
    fn find(&self, ticket: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.state != FREE && e.request.ticket == ticket)
    }
    pub fn submit(&mut self, client: u32, op: VfsIoOp, lba: u32, data: Option<&[u8; SECTOR_SIZE]>) -> Result<u32, QueueError> {
        if N == 0 || self.len == N { return Err(QueueError::Full); }
        let Some(slot) = self.entries.iter().position(|e| e.state == FREE) else { return Err(QueueError::Full) };
        let mut ticket = self.next_ticket.max(1);
        while self.find(ticket).is_some() { ticket = ticket.wrapping_add(1).max(1); }
        self.next_ticket = ticket.wrapping_add(1).max(1);
        let mut payload = [0; SECTOR_SIZE];
        if let Some(bytes) = data { payload.copy_from_slice(bytes); }
        let request = VfsIoRequest { ticket, client, op, lba, data: payload };
        self.entries[slot] = Entry { state: QUEUED, request, status: 0 };
        self.fifo[self.tail] = ticket;
        self.tail = (self.tail + 1) % N;
        self.len += 1;
        Ok(ticket)
    }
    pub fn try_take(&mut self) -> Option<VfsIoRequest> {
        if N == 0 { return None; }
        while self.len != 0 {
            let ticket = self.fifo[self.head];
            self.head = (self.head + 1) % N;
            self.len -= 1;
            let Some(i) = self.find(ticket) else { continue; };
            if self.entries[i].state != QUEUED { continue; }
            self.entries[i].state = ISSUED;
            return Some(self.entries[i].request);
        }
        None
    }
    /// Retira somente o ticket que está na cabeça FIFO; nunca consome pedido de outro cliente.
    pub fn try_take_ticket(&mut self, wanted: u32) -> Option<VfsIoRequest> {
        if N == 0 { return None; }
        while self.len != 0 {
            let head_ticket = self.fifo[self.head];
            if self.find(head_ticket).is_none() {
                self.head = (self.head + 1) % N;
                self.len -= 1;
                continue;
            }
            if head_ticket != wanted { return None; }
            return self.try_take();
        }
        None
    }
    pub fn complete(&mut self, ticket: u32, status: i64, read_data: Option<&[u8; SECTOR_SIZE]>) -> Result<(), QueueError> {
        let i = self.find(ticket).ok_or(QueueError::InvalidTicket)?;
        if self.entries[i].state != ISSUED { return Err(QueueError::NotIssued); }
        if self.entries[i].request.op == VfsIoOp::Read && status == 0 {
            if let Some(data) = read_data { self.entries[i].request.data.copy_from_slice(data); }
        }
        self.entries[i].status = status;
        self.entries[i].state = COMPLETE;
        Ok(())
    }
    pub fn poll(&mut self, ticket: u32, read_out: Option<&mut [u8; SECTOR_SIZE]>) -> Option<VfsIoCompletion> {
        let i = self.find(ticket)?;
        if self.entries[i].state != COMPLETE { return None; }
        let e = self.entries[i];
        if e.request.op == VfsIoOp::Read && e.status == 0 {
            if let Some(out) = read_out { out.copy_from_slice(&e.request.data); }
        }
        self.entries[i] = Entry::EMPTY;
        Some(VfsIoCompletion { ticket, client: e.request.client, status: e.status })
    }
    pub fn cancel(&mut self, ticket: u32) -> Result<(), QueueError> {
        let i = self.find(ticket).ok_or(QueueError::InvalidTicket)?;
        if self.entries[i].state != QUEUED { return Err(QueueError::NotIssued); }
        self.entries[i] = Entry::EMPTY;
        Ok(())
    }
    pub fn queued(&self) -> usize { self.len }
    pub fn active(&self) -> usize { self.entries.iter().filter(|e| e.state == ISSUED).count() }
    pub fn completed(&self) -> usize { self.entries.iter().filter(|e| e.state == COMPLETE).count() }
}
impl<const N: usize> Default for VfsIoQueue<N> { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test]
    fn c3149_independent_clients_keep_individual_tickets_and_payloads() {
        let mut q = VfsIoQueue::<3>::new();
        let a_data = [0xA5; SECTOR_SIZE];
        let a = q.submit(11, VfsIoOp::Write, 7, Some(&a_data)).unwrap();
        let b = q.submit(22, VfsIoOp::Read, 9, None).unwrap();
        assert_eq!(q.try_take().unwrap().ticket, a);
        assert_eq!(q.try_take().unwrap().ticket, b);
        assert_eq!(q.active(), 2);
        q.complete(b, 0, Some(&[0x5A; SECTOR_SIZE])).unwrap();
        q.complete(a, 0, None).unwrap();
        let mut out = [0; SECTOR_SIZE];
        assert_eq!(q.poll(b, Some(&mut out)), Some(VfsIoCompletion { ticket: b, client: 22, status: 0 }));
        assert!(out.iter().all(|&v| v == 0x5A));
        assert_eq!(q.poll(a, None).unwrap().client, 11);
    }
    #[test]
    fn c3149_queue_is_bounded_and_never_overwrites_inflight() {
        let mut q = VfsIoQueue::<1>::new();
        let id = q.submit(1, VfsIoOp::Write, 2, Some(&[3; SECTOR_SIZE])).unwrap();
        assert_eq!(q.submit(2, VfsIoOp::Read, 4, None), Err(QueueError::Full));
        assert_eq!(q.try_take().unwrap().ticket, id);
        assert_eq!(q.cancel(id), Err(QueueError::NotIssued));
        assert_eq!(q.active(), 1);
    }
    #[test]
    fn c3149_read_payload_is_not_published_before_success() {
        let mut q = VfsIoQueue::<2>::new();
        let id = q.submit(1, VfsIoOp::Read, 3, None).unwrap();
        q.try_take();
        q.complete(id, -5, Some(&[9; SECTOR_SIZE])).unwrap();
        let mut out = [7; SECTOR_SIZE];
        assert_eq!(q.poll(id, Some(&mut out)).unwrap().status, -5);
        assert!(out.iter().all(|&v| v == 7));
    }
    #[test]
    fn c3149_cancelled_fifo_entries_are_skipped() {
        let mut q = VfsIoQueue::<3>::new();
        let a = q.submit(1, VfsIoOp::Read, 1, None).unwrap();
        let b = q.submit(2, VfsIoOp::Read, 2, None).unwrap();
        q.cancel(a).unwrap();
        assert_eq!(q.try_take().unwrap().ticket, b);
    }
    #[test]
    fn c3150_vfs_work_queue_is_fifo_and_bounded() {
        let mut q = VfsWorkQueue::<2>::new();
        let a = VfsWorkItem { slot: 3, owner_pid: 101, thread_id: 103, syscall: 4, args: [1, 2, 3, 4, 5, 6], queued_ms: 0, done: 0 };
        let b = VfsWorkItem { slot: 7, owner_pid: 201, thread_id: 207, syscall: 5, args: [6, 5, 4, 3, 2, 1], queued_ms: 0, done: 0 };
        assert_eq!(q.push(a), Ok(()));
        assert_eq!(q.push(b), Ok(()));
        assert_eq!(q.push(a), Err(QueueError::Full));
        assert_eq!(q.pop(), Some(a));
        assert_eq!(q.pop(), Some(b));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn c3150_vfs_work_queue_wraps_without_overwriting() {
        let mut q = VfsWorkQueue::<2>::new();
        let a = VfsWorkItem { slot: 1, owner_pid: 11, thread_id: 11, syscall: 3, args: [0; 6], queued_ms: 0, done: 0 };
        let b = VfsWorkItem { slot: 2, owner_pid: 22, thread_id: 22, syscall: 8, args: [1; 6], queued_ms: 0, done: 0 };
        assert_eq!(q.push(a), Ok(()));
        assert_eq!(q.pop(), Some(a));
        assert_eq!(q.push(b), Ok(()));
        assert_eq!(q.pop(), Some(b));
        assert!(q.is_empty());
    }

    #[test]
    fn c3149_ticket_take_never_consumes_another_clients_head_request() {
        let mut q = VfsIoQueue::<3>::new();
        let first = q.submit(10, VfsIoOp::Read, 1, None).unwrap();
        let second = q.submit(20, VfsIoOp::Read, 2, None).unwrap();
        assert_eq!(q.try_take_ticket(second), None);
        assert_eq!(q.queued(), 2);
        assert_eq!(q.try_take_ticket(first).unwrap().ticket, first);
        assert_eq!(q.try_take_ticket(second).unwrap().ticket, second);
    }

    #[test]
    fn c18_remove_at_keeps_the_order_of_the_others_even_wrapped() {
        let it = |slot| VfsWorkItem { slot, owner_pid: slot as u32, thread_id: slot as u32, syscall: 2, args: [0; 6], queued_ms: 0, done: 0 };
        let mut q = VfsWorkQueue::<4>::new();
        for s in 1..=4 { q.push(it(s)).unwrap(); }
        q.pop(); q.pop();
        q.push(it(5)).unwrap(); q.push(it(6)).unwrap(); // 3 4 5 6, com a volta no meio
        assert_eq!(q.remove_at(1).map(|i| i.slot), Some(4));
        assert_eq!((0..q.len()).map(|i| q.get(i).unwrap().slot).collect::<std::vec::Vec<_>>(), [3, 5, 6]);
        q.push(it(7)).unwrap();
        assert_eq!((0..q.len()).map(|i| q.get(i).unwrap().slot).collect::<std::vec::Vec<_>>(), [3, 5, 6, 7]);
        assert_eq!(q.remove_at(3).map(|i| i.slot), Some(7));
        assert_eq!(q.remove_at(9), None);
        assert_eq!(q.pop().map(|i| i.slot), Some(3));
    }

    #[test]
    fn c18_big_reads_and_writes_go_in_slices_and_report_one_total() {
        const R: u64 = 3; const W: u64 = 2;
        let a = [7, 0x1000, 40_000, 0, 0, 0];
        assert_eq!(slice_args(W, [7, 0x1000, 100, 0, 0, 0], 0, R, W), None, "pequeno: uma vez so");
        assert_eq!(slice_args(4, a, 0, R, W), None, "so read/write");
        let (a1, n1) = slice_args(W, a, 0, R, W).unwrap();
        assert_eq!((a1[1], a1[2], n1), (0x1000, SLICE_BYTES, SLICE_BYTES));
        assert_eq!(slice_merge(0, 40_000, n1, n1 as i64), Err(()), "falta: volta para a fila");
        let (a2, n2) = slice_args(W, a, SLICE_BYTES, R, W).unwrap();
        assert_eq!((a2[1], a2[2]), (0x1000 + SLICE_BYTES, SLICE_BYTES));
        assert_eq!(slice_merge(SLICE_BYTES, 40_000, n2, n2 as i64), Err(()));
        let (_, n3) = slice_args(W, a, 2 * SLICE_BYTES, R, W).unwrap();
        assert_eq!(n3, 40_000 - 2 * SLICE_BYTES);
        assert_eq!(slice_merge(2 * SLICE_BYTES, 40_000, n3, n3 as i64), Ok(Some(40_000)));
        // leitura curta (fim do arquivo) termina com o que veio; erro depois de algo lido devolve o que foi lido
        assert_eq!(slice_merge(SLICE_BYTES, 40_000, SLICE_BYTES, 100), Ok(Some(SLICE_BYTES as i64 + 100)));
        assert_eq!(slice_merge(SLICE_BYTES, 40_000, SLICE_BYTES, -5), Ok(Some(SLICE_BYTES as i64)));
        assert_eq!(slice_merge(0, 40_000, SLICE_BYTES, -9), Ok(Some(-9)));
    }
}