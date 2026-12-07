//! C3.173 — acesso ao hardware com relogio: o que o driver de exibicao precisa alem de ler/escrever registradores.
//!
//! Tudo no driver (AUX, treinamento do enlace, sequenciador do painel, modeset) e escrito sobre `Hw`, para rodar igual
//! no Surface Go (fer-gui: BAR0 mapeada + relogio do kernel) e no simulador dos testes (tempo virtual).
use crate::{Mmio, MmioW};

/// Registradores + tempo. `now_us` e monotono; `sleep_us` pode dormir mais do que o pedido (nunca menos).
pub trait Hw: MmioW {
    fn now_us(&mut self) -> u64;
    fn sleep_us(&mut self, us: u32);
}

/// Espera `(rd(off) & mask) == want` por ate `timeout_us`. Devolve o ultimo valor lido em `Ok` ou `Err`.
/// Leitura `0xFFFFFFFF` (bloco sem energia) conta como falha imediata.
pub fn wait_for<H: Hw + ?Sized>(h: &mut H, off: usize, mask: u32, want: u32, timeout_us: u32) -> Result<u32, u32> {
    let t0 = h.now_us();
    loop {
        let v = h.rd(off);
        if v == 0xFFFF_FFFF { return Err(v); }
        if v & mask == want { return Ok(v); }
        if h.now_us().saturating_sub(t0) >= timeout_us as u64 { return Err(v); }
        h.sleep_us(if timeout_us >= 20_000 { 1000 } else { 50 });
    }
}

/// Le-modifica-escreve.
pub fn rmw<H: MmioW + ?Sized>(h: &mut H, off: usize, clear: u32, set: u32) -> u32 {
    let v = (h.rd(off) & !clear) | set;
    h.wr(off, v);
    v
}

/// Adaptador para codigo antigo (C3.127/C3.170) que so tinha um relogio em ms por closure: vira um `Hw`.
/// `sleep_us` gira lendo o relogio (sem dormir de verdade); serve para esperas curtas do AUX.
pub struct MsClock<'a, M: MmioW + ?Sized> {
    pub m: &'a mut M,
    pub now_ms: &'a mut dyn FnMut() -> u32,
    /// Microssegundos "andados" dentro do mesmo milissegundo (o relogio em ms nao ve esperas curtas).
    extra_us: u64,
    last_ms: u32,
}

impl<'a, M: MmioW + ?Sized> MsClock<'a, M> {
    pub fn new(m: &'a mut M, now_ms: &'a mut dyn FnMut() -> u32) -> Self {
        let last_ms = now_ms();
        MsClock { m, now_ms, extra_us: 0, last_ms }
    }
}

impl<M: MmioW + ?Sized> Mmio for MsClock<'_, M> { fn rd(&mut self, off: usize) -> u32 { self.m.rd(off) } }
impl<M: MmioW + ?Sized> MmioW for MsClock<'_, M> { fn wr(&mut self, off: usize, v: u32) { self.m.wr(off, v) } }
impl<M: MmioW + ?Sized> Hw for MsClock<'_, M> {
    fn now_us(&mut self) -> u64 {
        let ms = (self.now_ms)();
        if ms != self.last_ms { self.last_ms = ms; self.extra_us = 0; }
        ms as u64 * 1000 + self.extra_us.min(999)
    }
    fn sleep_us(&mut self, us: u32) {
        // sem `sleep` aqui: conta o tempo pedido e deixa o relogio real alcançar se ele andar
        let target = self.now_us() + us as u64;
        let mut spins = 0u32;
        while self.now_us() < target {
            spins += 1;
            if spins > 64 { self.extra_us += 1; spins = 0; }
        }
    }
}
