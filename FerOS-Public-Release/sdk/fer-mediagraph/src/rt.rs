//! Adaptadores do Media Kit para o kernel do FerOS (C3.174): a fonte de tempo do kernel como [`ClockView`], portas
//! como transporte de [`Msg`] e o laço de um nó com espera por prazo absoluto (`read_port_etc(B_ABSOLUTE_TIMEOUT)`).
use crate::node::{EventLooper, MediaNode, Outbox};
use crate::time::{ClockView, MediaClock};
use crate::wire::Msg;
use fer_rt::kernel_kit::{self as kk, KitErr, Port, TimeSource};

/// A fonte de tempo do kernel vista como relógio de mídia (o mestre publica; os outros nós e teams só leem).
pub struct KernelClock { pub ts: TimeSource }

impl KernelClock {
    pub fn system() -> KernelClock { KernelClock { ts: TimeSource::system() } }
    /// Publica uma âncora calculada no espaço do usuário (por exemplo, pelo [`crate::time::DriftEstimator`]).
    pub fn publish(&self, c: &MediaClock) -> Result<(), KitErr> { self.ts.publish(c.perf_anchor, c.real_anchor, c.drift, c.running) }
}

impl ClockView for KernelClock {
    fn perf_at(&mut self, real: u64) -> i64 {
        // o kernel so responde "agora"; a diferenca ate `real` corre na velocidade nominal (erro <= drift x diferenca)
        let now = kk::system_time();
        self.ts.now().map(|p| p + (real as i64 - now as i64)).unwrap_or(i64::MIN)
    }
    fn real_for(&mut self, perf: i64) -> Option<u64> { self.ts.real_time_for(perf).ok() }
}

pub fn send(port: &Port, m: &Msg) -> Result<(), KitErr> {
    let (code, buf, len) = m.encode();
    port.write(code, &buf[..len])
}
/// Envia sem bloquear: com a fila do destino cheia devolve `WouldBlock` (o produtor descarta ou tenta depois).
pub fn try_send(port: &Port, m: &Msg) -> Result<(), KitErr> {
    let (code, buf, len) = m.encode();
    port.write_etc(code, &buf[..len], kk::B_RELATIVE_TIMEOUT, 0)
}

/// Lê uma mensagem esperando no máximo até `deadline` (µs reais; `None` = sem prazo). `Ok(None)` = prazo vencido.
pub fn recv_until(port: &Port, deadline: Option<u64>) -> Result<Option<Msg>, KitErr> {
    let mut buf = [0u8; 64];
    let r = match deadline {
        None => port.read(&mut buf),
        Some(t) => port.read_etc(&mut buf, kk::B_ABSOLUTE_TIMEOUT, t),
    };
    match r {
        Ok((code, n)) => Ok(Msg::decode(code, &buf[..n.min(buf.len())])),
        Err(KitErr::TimedOut) | Err(KitErr::WouldBlock) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Uma volta do laço de um nó: espera mensagem até o próximo evento vencer, entrega o que venceu e devolve o `Outbox`.
/// `Some(Msg::Quit)` ou outra mensagem não tratada pelo laço volta como segundo valor.
pub fn run_once<N: MediaNode + ?Sized, C: ClockView + ?Sized>(port: &Port, looper: &mut EventLooper, node: &mut N, clock: &mut C) -> Result<(Outbox, Option<Msg>), KitErr> {
    let mut out = Outbox::default();
    let deadline = looper.wake_at(node, clock);
    let mut other = None;
    if let Some(m) = recv_until(port, deadline)? { other = looper.receive(m, &mut out); }
    looper.dispatch(node, clock, kk::system_time(), &mut out);
    Ok((out, other))
}
