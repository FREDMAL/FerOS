//! Fila temporizada de eventos (`BTimedEventQueue`): eventos ordenados pelo tempo de apresentação. O laço do nó
//! dorme até o próximo vencer (menos a latência) ou até chegar uma mensagem.
use crate::buffer::BufferHeader;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Buffer(BufferHeader),
    Start,
    Stop,
    /// Pular para o tempo de apresentação `to`.
    Seek { to: i64 },
    /// Evento do próprio nó (ex.: "produza o próximo quadro").
    Custom { what: u32, data: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimedEvent { pub time: i64, pub kind: EventKind }

impl TimedEvent {
    pub fn is_control(&self) -> bool { matches!(self.kind, EventKind::Start | EventKind::Stop | EventKind::Seek { .. }) }
}

#[derive(Clone, Debug, Default)]
pub struct TimedEventQueue { ev: Vec<TimedEvent> }

impl TimedEventQueue {
    pub fn new() -> TimedEventQueue { TimedEventQueue::default() }
    pub fn len(&self) -> usize { self.ev.len() }
    pub fn is_empty(&self) -> bool { self.ev.is_empty() }
    /// Insere mantendo a ordem por tempo (estável: iguais saem na ordem de chegada).
    pub fn push(&mut self, e: TimedEvent) {
        let at = self.ev.partition_point(|x| x.time <= e.time);
        self.ev.insert(at, e);
    }
    pub fn peek(&self) -> Option<&TimedEvent> { self.ev.first() }
    pub fn next_time(&self) -> Option<i64> { self.ev.first().map(|e| e.time) }
    pub fn pop(&mut self) -> Option<TimedEvent> { if self.ev.is_empty() { None } else { Some(self.ev.remove(0)) } }
    /// Retira os eventos que satisfazem `f` (para o seek: devolver os buffers enfileirados).
    pub fn take_where(&mut self, mut f: impl FnMut(&TimedEvent) -> bool) -> Vec<TimedEvent> {
        let mut out = Vec::new();
        let mut keep = Vec::with_capacity(self.ev.len());
        for e in self.ev.drain(..) { if f(&e) { out.push(e) } else { keep.push(e) } }
        self.ev = keep;
        out
    }
    pub fn iter(&self) -> impl Iterator<Item = &TimedEvent> { self.ev.iter() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_stable_and_filterable() {
        let mut q = TimedEventQueue::new();
        let b = |t, id| TimedEvent { time: t, kind: EventKind::Buffer(BufferHeader { id, ..Default::default() }) };
        q.push(b(300, 3));
        q.push(b(100, 1));
        q.push(b(200, 2));
        q.push(TimedEvent { time: 200, kind: EventKind::Stop });
        assert_eq!(q.next_time(), Some(100));
        assert_eq!(q.pop().unwrap().time, 100);
        assert!(matches!(q.pop().unwrap().kind, EventKind::Buffer(h) if h.id == 2), "iguais na ordem de chegada");
        assert!(q.pop().unwrap().is_control());
        let out = q.take_where(|e| matches!(e.kind, EventKind::Buffer(_)));
        assert_eq!((out.len(), q.len()), (1, 0));
    }
}
