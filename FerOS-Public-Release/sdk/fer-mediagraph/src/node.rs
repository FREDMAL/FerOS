//! Nós de mídia (`BMediaNode`) e o laço de eventos (`BMediaEventLooper`).
//!
//! O laço guarda os eventos do nó numa [`TimedEventQueue`] e entrega cada um no instante ideal:
//! `real_for(tempo_de_apresentação) − (latência do nó + latência a jusante)`. Quem chega tarde demais segundo a
//! [`LatePolicy`] é descartado (o buffer volta ao grupo) — o resto do grafo continua no tempo. Comandos (start, stop,
//! seek) não esperam. O laço não dorme sozinho: [`EventLooper::wake_at`] diz até quando o chamador pode esperar por
//! mensagens na porta (`read_port_etc` com prazo absoluto).
use crate::buffer::BufferHeader;
use crate::event::{EventKind, TimedEvent, TimedEventQueue};
use crate::time::ClockView;
use crate::wire::Msg;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind { Producer, Consumer, Filter, TimeSource }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatePolicy {
    /// Descarta buffers que passarem do instante ideal por mais de `tolerance_us` (vídeo).
    Drop { tolerance_us: u64 },
    /// Entrega mesmo atrasado (áudio: um buraco é pior que um atraso pequeno).
    Present,
}

/// O que o nó quer fazer depois de um evento.
#[derive(Clone, Debug, Default)]
pub struct Outbox {
    /// Mensagens para o próximo nó (buffers prontos, comandos).
    pub downstream: Vec<Msg>,
    /// Buffers para devolver ao grupo de origem (descartados ou já consumidos).
    pub recycle: Vec<BufferHeader>,
}

pub trait MediaNode {
    /// Tempo que o nó leva para processar um buffer (µs) — entra na latência do grafo.
    fn processing_latency(&self) -> u64;
    /// Um evento venceu. `lateness` = µs depois do instante ideal (negativo = adiantado).
    fn handle_event(&mut self, ev: &TimedEvent, lateness: i64, out: &mut Outbox);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LooperStats { pub handled: u64, pub dropped: u64, pub max_lateness: i64, pub seeks: u64 }

#[derive(Clone, Debug)]
pub struct EventLooper {
    pub queue: TimedEventQueue,
    pub downstream_latency: u64,
    pub policy: LatePolicy,
    pub running: bool,
    pub stats: LooperStats,
}

impl EventLooper {
    pub fn new(policy: LatePolicy) -> EventLooper { EventLooper { queue: TimedEventQueue::new(), downstream_latency: 0, policy, running: false, stats: LooperStats::default() } }

    /// Antecedência com que um evento é entregue.
    pub fn lead<N: MediaNode + ?Sized>(&self, node: &N) -> u64 { node.processing_latency() + self.downstream_latency }

    /// Recebe uma mensagem da porta. As que o laço não trata (devoluções, troca de fonte de tempo) voltam ao chamador.
    pub fn receive(&mut self, m: Msg, out: &mut Outbox) -> Option<Msg> {
        match m {
            Msg::Buffer(h) => { self.queue.push(TimedEvent { time: h.start_time, kind: EventKind::Buffer(h) }); None }
            Msg::Start { perf } => { self.queue.push(TimedEvent { time: i64::MIN, kind: EventKind::Start }); let _ = perf; None }
            Msg::Stop { .. } => { self.queue.push(TimedEvent { time: i64::MIN, kind: EventKind::Stop }); None }
            Msg::Seek { to } => {
                self.flush(out);
                self.stats.seeks += 1;
                self.queue.push(TimedEvent { time: i64::MIN, kind: EventKind::Seek { to } });
                None
            }
            Msg::Latency(us) => { self.downstream_latency = us; None }
            other => Some(other),
        }
    }

    /// Devolve todos os buffers enfileirados (seek/stop).
    pub fn flush(&mut self, out: &mut Outbox) -> usize {
        let taken = self.queue.take_where(|e| matches!(e.kind, EventKind::Buffer(_)));
        for e in &taken { if let EventKind::Buffer(h) = e.kind { out.recycle.push(h); } }
        taken.len()
    }

    /// Até quando (µs reais) o chamador pode esperar mensagens antes do próximo evento. `None` = sem prazo.
    pub fn wake_at<N: MediaNode + ?Sized, C: ClockView + ?Sized>(&self, node: &N, clock: &mut C) -> Option<u64> {
        let e = self.queue.peek()?;
        if e.is_control() { return Some(0); }
        if !self.running { return None; }
        clock.real_for(e.time).map(|r| r.saturating_sub(self.lead(node)))
    }

    /// Entrega tudo o que venceu até `now`. Devolve quantos eventos foram tratados (inclusive descartes).
    pub fn dispatch<N: MediaNode + ?Sized, C: ClockView + ?Sized>(&mut self, node: &mut N, clock: &mut C, now: u64, out: &mut Outbox) -> usize {
        let mut n = 0;
        while let Some(e) = self.queue.peek().copied() {
            if e.is_control() {
                self.queue.pop();
                match e.kind { EventKind::Start => self.running = true, EventKind::Stop => { self.running = false; self.flush(out); } _ => {} }
                node.handle_event(&e, 0, out);
                n += 1;
                continue;
            }
            if !self.running { break; }
            let Some(due_real) = clock.real_for(e.time) else { break };
            let due = due_real.saturating_sub(self.lead(node));
            if now < due { break; }
            self.queue.pop();
            n += 1;
            let lateness = now as i64 - due as i64;
            if let (EventKind::Buffer(h), LatePolicy::Drop { tolerance_us }) = (e.kind, self.policy) {
                if lateness > tolerance_us as i64 { out.recycle.push(h); self.stats.dropped += 1; continue; }
            }
            self.stats.max_lateness = self.stats.max_lateness.max(lateness);
            self.stats.handled += 1;
            node.handle_event(&e, lateness, out);
        }
        n
    }
}
