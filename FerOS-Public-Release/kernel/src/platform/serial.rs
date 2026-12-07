//! Console serial COM1 (115200 8N1, polling) e macros `kprint!`/`kprintln!`.
use crate::arch::x86_64::cpu::{inb, outb};
use core::fmt;

const COM1: u16 = 0x3F8;

pub fn init() {
    unsafe {
        outb(COM1 + 1, 0x00); // sem interrupcoes
        outb(COM1 + 3, 0x80); // DLAB
        outb(COM1, 0x01); // divisor 1 => 115200
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x03); // 8N1
        outb(COM1 + 2, 0xC7); // FIFO
        outb(COM1 + 4, 0x0B);
    }
}

fn put(byte: u8) {
    unsafe {
        while inb(COM1 + 5) & 0x20 == 0 { core::hint::spin_loop(); }
        outb(COM1, byte);
    }
}

/// C3.135: a serial tem trava propria (antes, a trava global serializava todo `kprintln!`). Cada pedaco sai inteiro.
pub static SERIAL_LOCK: crate::sched::smp::Spin = crate::sched::smp::Spin::new();

/// Escreve bytes convertendo `\n` em `\r\n`.
pub fn write_bytes(bytes: &[u8]) {
    let _g = SERIAL_LOCK.lock_bounded(20_000_000);
    for &b in bytes {
        if b == b'\n' { put(b'\r'); }
        put(b);
    }
}

pub struct Serial;
impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result { write_bytes(s.as_bytes()); Ok(()) }
}

#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => {{ use core::fmt::Write as _; let _ = write!($crate::platform::serial::Serial, $($arg)*); }};
}
#[macro_export]
macro_rules! kprintln {
    () => { $crate::kprint!("\n") };
    ($($arg:tt)*) => {{ $crate::kprint!($($arg)*); $crate::kprint!("\n"); }};
}
