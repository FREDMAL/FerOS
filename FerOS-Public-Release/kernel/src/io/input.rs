//! Entrada: teclado e mouse PS/2 (controlador 8042) por polling.
//!
//! A parte pura (decodificadores e fila de eventos) e testada no host; so `init_hw` e
//! `poll_hw` tocam portas de E/S e so existem no alvo bare-metal.
//!
//! Evento de 8 bytes entregue ao userland (`SYS_INPUT_POLL`):
//!   [0] tipo (1 = tecla, 2 = mouse)   [1] flags/botoes
//!   [2..4] i16 LE: tecla => codigo (scancode set 1; `0x100 | cod` se prefixo E0); mouse => dx
//!   [4..6] i16 LE: mouse => dy (positivo = para baixo)   [6..8] reservado (0)
//! Tecla: `flags & 1` = pressionada. Mouse: `flags & 7` = botoes (bit0 esq, bit1 dir, bit2 meio).

pub const EV_KEY: u8 = 1;
pub const EV_MOUSE: u8 = 2;
pub const EVENT_SIZE: usize = 8;
pub const QUEUE_LEN: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: u8,
    pub flags: u8,
    pub a: i16,
    pub b: i16,
}

impl Event {
    pub const NONE: Event = Event { kind: 0, flags: 0, a: 0, b: 0 };
    pub fn key(code: u16, pressed: bool) -> Event { Event { kind: EV_KEY, flags: pressed as u8, a: code as i16, b: 0 } }
    pub fn mouse(dx: i16, dy: i16, buttons: u8) -> Event { Event { kind: EV_MOUSE, flags: buttons & 7, a: dx, b: dy } }
    pub fn to_wire(self) -> [u8; EVENT_SIZE] {
        let (a, b) = (self.a.to_le_bytes(), self.b.to_le_bytes());
        [self.kind, self.flags, a[0], a[1], b[0], b[1], 0, 0]
    }
}

/// Decodificador de scancodes set 1 (o 8042 traduz o set 2 para set 1 por padrao).
#[derive(Default)]
pub struct KbDecoder {
    ext: bool,
    skip: u8, // bytes restantes da sequencia "Pause" (E1 ...), que ignoramos
}

impl KbDecoder {
    pub const fn new() -> Self { Self { ext: false, skip: 0 } }
    pub fn feed(&mut self, b: u8) -> Option<Event> {
        if self.skip > 0 { self.skip -= 1; return None; }
        match b {
            0xE0 => { self.ext = true; None }
            0xE1 => { self.skip = 5; self.ext = false; None }
            0x00 | 0xFA | 0xFE | 0xFF => { self.ext = false; None } // ack/reenvio/estouro
            _ => {
                let code = (b & 0x7f) as u16 | if self.ext { 0x100 } else { 0 };
                self.ext = false;
                Some(Event::key(code, b & 0x80 == 0))
            }
        }
    }
}

/// Decodificador de pacotes de 3 bytes do mouse PS/2 padrao.
#[derive(Default)]
pub struct MouseDecoder {
    buf: [u8; 3],
    n: usize,
}

impl MouseDecoder {
    pub const fn new() -> Self { Self { buf: [0; 3], n: 0 } }
    pub fn feed(&mut self, b: u8) -> Option<Event> {
        // O bit 3 do primeiro byte e sempre 1: serve para ressincronizar apos lixo.
        if self.n == 0 && b & 0x08 == 0 { return None; }
        self.buf[self.n] = b;
        self.n += 1;
        if self.n < 3 { return None; }
        self.n = 0;
        let [s, x, y] = self.buf;
        if s & 0xC0 != 0 { return None; } // overflow em X ou Y: descarta o pacote
        let dx = x as i16 - (((s as i16) << 4) & 0x100);
        let dy = y as i16 - (((s as i16) << 3) & 0x100);
        Some(Event::mouse(dx, -dy, s & 7)) // o PS/2 conta Y para cima; a tela, para baixo
    }
}

/// Fila circular de eventos. Movimentos consecutivos do mouse com os mesmos botoes sao
/// fundidos (soma saturada) para que uma rajada nao esgote a fila; se encher, descarta o
/// evento novo e conta em `dropped`.
pub struct EventQueue {
    buf: [Event; QUEUE_LEN],
    head: usize,
    len: usize,
    pub dropped: u32,
}

impl EventQueue {
    pub const fn new() -> Self { Self { buf: [Event::NONE; QUEUE_LEN], head: 0, len: 0, dropped: 0 } }
    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
    pub fn push(&mut self, e: Event) {
        if e.kind == EV_MOUSE && self.len > 0 {
            let last = (self.head + self.len - 1) % QUEUE_LEN;
            let l = &mut self.buf[last];
            if l.kind == EV_MOUSE && l.flags == e.flags {
                l.a = l.a.saturating_add(e.a);
                l.b = l.b.saturating_add(e.b);
                return;
            }
        }
        if self.len == QUEUE_LEN { self.dropped = self.dropped.saturating_add(1); return; }
        self.buf[(self.head + self.len) % QUEUE_LEN] = e;
        self.len += 1;
    }
    pub fn pop(&mut self) -> Option<Event> {
        if self.len == 0 { return None; }
        let e = self.buf[self.head];
        self.head = (self.head + 1) % QUEUE_LEN;
        self.len -= 1;
        Some(e)
    }
}

/// Estado global (single-core): decodificadores + fila.
pub struct Input {
    pub kb: KbDecoder,
    pub mouse: MouseDecoder,
    pub queue: EventQueue,
}

impl Input {
    pub const fn new() -> Self { Self { kb: KbDecoder::new(), mouse: MouseDecoder::new(), queue: EventQueue::new() } }
    /// Entrega um byte lido da porta 0x60; `from_mouse` vem do bit 5 do status (0x64).
    pub fn feed(&mut self, byte: u8, from_mouse: bool) {
        let ev = if from_mouse { self.mouse.feed(byte) } else { self.kb.feed(byte) };
        if let Some(e) = ev { self.queue.push(e); }
    }
}

// ---------------------------------------------------------------- hardware (8042)

/// C3.120 (boot rápido): sem controlador 8042 (máquinas "legacy-free", como o Surface Go), a porta 0x64 não é decodificada
/// e lê 0xFF. Esse valor tem "buffer de entrada cheio" (bit 1) ligado para sempre, então esperar o 8042 ficar livre
/// gastaria o laço inteiro (100 mil leituras de porta, ~100-200 ms) só para descobrir que não há nada ali.
pub const fn controller_absent(status: u8) -> bool { status == 0xFF }

#[cfg(all(target_os = "none", not(test)))]
pub mod hw {
    use super::Input;
    use crate::arch::x86_64::cpu::{inb, outb};
    const DATA: u16 = 0x60;
    const STATUS: u16 = 0x64;
    const SPIN: u32 = 100_000;

    unsafe fn wait_write() -> bool { unsafe { for _ in 0..SPIN { if inb(STATUS) & 2 == 0 { return true; } } false }}
    unsafe fn wait_read() -> Option<u8> { unsafe { for _ in 0..SPIN { if inb(STATUS) & 1 != 0 { return Some(inb(DATA)); } } None }}
    unsafe fn flush() { unsafe { for _ in 0..64 { if inb(STATUS) & 1 == 0 { break; } let _ = inb(DATA); } }}
    unsafe fn mouse_cmd(c: u8) -> bool { unsafe {
        if !wait_write() { return false; }
        outb(STATUS, 0xD4);
        if !wait_write() { return false; }
        outb(DATA, c);
        wait_read() == Some(0xFA)
    }}

    /// C25: existe controlador PS/2 (a porta de estado responde)?
    pub unsafe fn present() -> bool { unsafe { !super::controller_absent(inb(STATUS)) } }

    /// Habilita a porta auxiliar e liga o mouse em modo "stream". Devolve se o mouse respondeu.
    pub unsafe fn init() -> bool { unsafe {
        if super::controller_absent(inb(STATUS)) { return false; } // C3.120: sem 8042, nada de sondar
        flush();
        if !wait_write() { return false; }
        outb(STATUS, 0xA8); // habilita porta auxiliar
        let ok = mouse_cmd(0xF6) && mouse_cmd(0xF4); // defaults + habilita relatorio de dados
        flush();
        ok
    }}

    /// Le tudo que o 8042 tiver pendente (no maximo 64 bytes por chamada).
    pub unsafe fn poll(inp: &mut Input) { unsafe {
        for _ in 0..64 {
            let st = inb(STATUS);
            if st & 1 == 0 || super::controller_absent(st) { break; } // sem 8042, 0xFF nao e dado
            let b = inb(DATA);
            inp.feed(b, st & 0x20 != 0);
        }
    }}
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn c3120_absent_8042_is_detected_without_spinning() {
        assert!(controller_absent(0xFF), "porta nao decodificada");
        for st in [0x00u8, 0x1C, 0x1D, 0x2D, 0x14] { assert!(!controller_absent(st), "status real {st:#x}"); }
    }

    #[test]
    fn keyboard_make_break_and_extended() {
        let mut k = KbDecoder::new();
        assert_eq!(k.feed(0x1E), Some(Event::key(0x1E, true)));
        assert_eq!(k.feed(0x9E), Some(Event::key(0x1E, false)));
        assert_eq!(k.feed(0xE0), None);
        assert_eq!(k.feed(0x48), Some(Event::key(0x148, true))); // seta para cima
        assert_eq!(k.feed(0x48), Some(Event::key(0x48, true)), "E0 vale so para o byte seguinte");
    }

    #[test]
    fn keyboard_ignores_pause_sequence_and_acks() {
        let mut k = KbDecoder::new();
        for b in [0xE1, 0x1D, 0x45, 0xE1, 0x9D, 0xC5] { assert_eq!(k.feed(b), None); }
        assert_eq!(k.feed(0xFA), None);
        assert_eq!(k.feed(0x01), Some(Event::key(1, true)));
    }

    #[test]
    fn mouse_packets_signs_and_resync() {
        let mut m = MouseDecoder::new();
        // lixo sem o bit 3 => ressincroniza
        assert_eq!(m.feed(0x00), None);
        // botao esquerdo, dx=+5, dy(cima)=+3 => tela: dy=-3
        assert_eq!(m.feed(0x09), None);
        assert_eq!(m.feed(5), None);
        assert_eq!(m.feed(3), Some(Event::mouse(5, -3, 1)));
        // dx=-2 (bit de sinal X, 0x10), dy(cima)=-4 (bit de sinal Y, 0x20) => tela dy=+4
        assert_eq!(m.feed(0x08 | 0x10 | 0x20), None);
        assert_eq!(m.feed(0xFE), None);
        assert_eq!(m.feed(0xFC), Some(Event::mouse(-2, 4, 0)));
        // overflow: pacote descartado, sem perder o alinhamento seguinte
        assert_eq!(m.feed(0x08 | 0x40), None);
        assert_eq!(m.feed(1), None);
        assert_eq!(m.feed(1), None);
        assert_eq!(m.feed(0x0C), None);
        assert_eq!(m.feed(7), None);
        assert_eq!(m.feed(0), Some(Event::mouse(7, 0, 4)));
    }

    #[test]
    fn queue_fifo_merges_mouse_and_counts_drops() {
        let mut q = EventQueue::new();
        q.push(Event::mouse(1, 1, 0));
        q.push(Event::mouse(2, -3, 0)); // funde
        q.push(Event::mouse(1, 0, 1)); // botoes mudaram: evento novo
        q.push(Event::key(30, true));
        assert_eq!(q.len(), 3);
        assert_eq!(q.pop(), Some(Event::mouse(3, -2, 0)));
        assert_eq!(q.pop(), Some(Event::mouse(1, 0, 1)));
        assert_eq!(q.pop(), Some(Event::key(30, true)));
        assert_eq!(q.pop(), None);
        for i in 0..QUEUE_LEN + 5 { q.push(Event::key(i as u16 & 0x7f, i % 2 == 0)); }
        assert_eq!((q.len(), q.dropped), (QUEUE_LEN, 5));
        assert_eq!(q.pop(), Some(Event::key(0, true)), "descarta o novo, nao o antigo");
    }

    #[test]
    fn merged_mouse_saturates_instead_of_wrapping() {
        let mut q = EventQueue::new();
        q.push(Event::mouse(i16::MAX - 1, 0, 0));
        q.push(Event::mouse(10, 0, 0));
        assert_eq!(q.pop().unwrap().a, i16::MAX);
    }

    #[test]
    fn wire_format_is_stable() {
        assert_eq!(Event::key(0x148, true).to_wire(), [1, 1, 0x48, 0x01, 0, 0, 0, 0]);
        assert_eq!(Event::mouse(-1, 2, 5).to_wire(), [2, 5, 0xFF, 0xFF, 2, 0, 0, 0]);
    }
}
