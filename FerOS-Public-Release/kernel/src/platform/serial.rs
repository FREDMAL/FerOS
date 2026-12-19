//! Console serial COM1 (115200 8N1, polling) e macros `kprint!`/`kprintln!`.
use crate::arch::x86_64::cpu::{inb, outb};
use core::fmt;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const COM1: u16 = 0x3F8;

/// C27.4: existe uma UART ali? No Surface Go não há porta serial: cada letra do registro custava duas idas a uma porta
/// vazia, e uma porta que lesse 0 (em vez de 0xFF) prendia o kernel para sempre no primeiro `kprintln!`.
static PRESENT: AtomicBool = AtomicBool::new(false);
/// Esperas seguidas que estouraram o prazo (a UART parou de responder).
static STUCK: AtomicU32 = AtomicU32::new(0);
pub fn present() -> bool { PRESENT.load(Ordering::Relaxed) }

/// O registrador de rascunho da UART guarda o que se escreve; uma porta vazia lê sempre a mesma coisa.
unsafe fn probe() -> bool { unsafe {
    for v in [0x5Au8, 0xA5] {
        outb(COM1 + 7, v);
        if inb(COM1 + 7) != v { return false; }
    }
    inb(COM1 + 5) != 0xFF
}}

pub fn init() {
    let here = unsafe { probe() };
    PRESENT.store(here, Ordering::Relaxed);
    if !here { return; }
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
        // C27.4: com prazo. 115200 bauds = ~87 us por letra; 20 mil leituras de porta passam de 10 ms
        let mut left = 20_000u32;
        while inb(COM1 + 5) & 0x20 == 0 {
            left -= 1;
            if left == 0 {
                if STUCK.fetch_add(1, Ordering::Relaxed) >= 16 { PRESENT.store(false, Ordering::Relaxed); }
                return;
            }
            core::hint::spin_loop();
        }
        STUCK.store(0, Ordering::Relaxed);
        outb(COM1, byte);
    }
}

/// C3.135: a serial tem trava propria (antes, a trava global serializava todo `kprintln!`). Cada pedaco sai inteiro.
pub static SERIAL_LOCK: crate::sched::smp::Spin = crate::sched::smp::Spin::new();

/// Escreve bytes convertendo `\n` em `\r\n`.
pub fn write_bytes(bytes: &[u8]) {
    let _g = SERIAL_LOCK.lock_bounded(20_000_000);
    crate::platform::tela::log(bytes); // C27.4: as ultimas linhas ficam na memoria, para a tela de parada
    if !present() { return; }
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
