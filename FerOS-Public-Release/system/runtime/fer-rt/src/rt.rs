//! Runtime bare-metal: `_start`, alocador global, panic handler e `print!`.
use crate::abi::{HEAP_BASE, HEAP_PAGES};
use crate::alloc_pool::ClassAlloc;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use core::fmt::{self, Write};

/// C3.134: com threads, duas linhas do mesmo processo podem alocar ao mesmo tempo (em processadores diferentes): a
/// trava protege o alocador. Sem contencao custa uma troca atomica; quem espera gira um pouco e depois cede a vez (o dono
/// da trava pode ter sido preemptado).
struct Heap(UnsafeCell<ClassAlloc>, AtomicBool);
unsafe impl Sync for Heap {}
impl Heap {
    #[inline]
    fn lock(&self) -> HeapGuard<'_> {
        let mut spins = 0u32;
        while self.1.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            spins += 1;
            if spins < 200 { core::hint::spin_loop(); } else { crate::sys::sleep_ms(0); spins = 0; }
        }
        HeapGuard(self)
    }
}
struct HeapGuard<'a>(&'a Heap);
impl Drop for HeapGuard<'_> { fn drop(&mut self) { self.0 .1.store(false, Ordering::Release); } }

/// O alocador começa depois do cabeçalho que o kernel grava no início do heap (quantas páginas deu).
const HEAP_HEADER: u64 = 64;
#[global_allocator]
static HEAP: Heap = Heap(UnsafeCell::new(ClassAlloc::new((HEAP_BASE + HEAP_HEADER) as usize, 0)), AtomicBool::new(false));

/// Páginas de heap que o kernel deu a este processo (0 no cabeçalho = kernel antigo: o valor fixo de antes).
fn heap_pages() -> u64 {
    let n = unsafe { core::ptr::read_volatile(HEAP_BASE as *const u64) };
    if n == 0 || n > (1 << 20) { HEAP_PAGES } else { n }
}
/// Tamanho total do heap deste processo (bytes).
pub fn heap_size() -> usize { (heap_pages() * 4096 - HEAP_HEADER) as usize }

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _g = self.lock();
        let h = unsafe { &mut *self.0.get() };
        if h.unset() { h.set_limit((HEAP_BASE + heap_pages() * 4096) as usize); }
        unsafe { h.alloc(l.size(), l.align()) }.unwrap_or(core::ptr::null_mut())
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { let _g = self.lock(); unsafe { (*self.0.get()).dealloc(p, l.size(), l.align()) } }
    /// C3.122: se o tamanho novo cai no MESMO bloco (mesma classe), devolve o mesmo ponteiro, sem copiar. Senao, o caminho
    /// de sempre: aloca, copia, libera (e o bloco antigo, se grande, se funde de volta).
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        if ClassAlloc::same_block(l.size(), new_size, l.align()) { return p; }
        let Ok(nl) = Layout::from_size_align(new_size, l.align()) else { return core::ptr::null_mut() };
        let q = unsafe { self.alloc(nl) };
        if !q.is_null() {
            unsafe { core::ptr::copy_nonoverlapping(p, q, l.size().min(new_size)) };
            unsafe { self.dealloc(p, l) };
        }
        q
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { self.alloc(l) };
        if !p.is_null() { unsafe { core::ptr::write_bytes(p, 0, l.size()) }; }
        p
    }
}

/// Memoria do heap em uso agora e pico (bytes), para diagnostico.
pub fn heap_stats() -> (usize, usize) { let _g = HEAP.lock(); unsafe { let h = &*HEAP.0.get(); (h.live, h.peak) } }
/// C3.122: bytes do heap ainda nunca usados ou devolvidos ao topo (servem a QUALQUER tamanho de bloco).
pub fn heap_untouched() -> usize { let _g = HEAP.lock(); unsafe { let h = &*HEAP.0.get(); if h.unset() { heap_size() } else { h.untouched() } } }

struct Console;
impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result { crate::sys::write(1, s.as_bytes()); Ok(()) }
}
pub fn _print(args: fmt::Arguments) { let _ = Console.write_fmt(args); }

#[macro_export]
macro_rules! print { ($($a:tt)*) => { $crate::rt::_print(format_args!($($a)*)) }; }
#[macro_export]
macro_rules! println { () => { $crate::print!("\n") }; ($($a:tt)*) => { $crate::print!("{}\n", format_args!($($a)*)) }; }

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let _ = Console.write_fmt(format_args!("\n[fer PANIC] {}\n", info));
    // C3.183: o motivo tambem vai para um arquivo (o console do kernel nao aparece na tela). Sem alocar: o heap pode
    // ser justamente o que acabou.
    let mut w = PanicBuf { b: [0; 1024], n: 0 };
    let _ = w.write_fmt(format_args!("panico em Ring 3 depois de {} ms de sistema ligado:\n{}\n", crate::sys::time_ms(), info));
    let _ = crate::sys::mkdir("/downloads");
    let mut fd = crate::sys::open("/downloads/panico.txt", crate::abi::O_WRITE | crate::abi::O_CREATE | crate::abi::O_TRUNC);
    // C22.8: processo em sandbox (navegador) só grava em /cache; a interface copia de lá
    if fd < 0 { fd = crate::sys::open("/cache/panico.txt", crate::abi::O_WRITE | crate::abi::O_CREATE | crate::abi::O_TRUNC); }
    if fd >= 0 { crate::sys::write(fd as u64, &w.b[..w.n]); crate::sys::close(fd as u64); }
    crate::sys::exit(101)
}

struct PanicBuf { b: [u8; 1024], n: usize }
impl Write for PanicBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let k = s.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
        Ok(())
    }
}

/// C3.183: valor de `rdi` na partida. O kernel passa ali o motivo quando recria a interface depois de ela cair
/// (`GUI_RESTART_MARK` no bit 63); nos outros programas e 0.
static START_ARG: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
#[no_mangle]
extern "C" fn nx_save_start_arg(a: u64) { START_ARG.store(a, core::sync::atomic::Ordering::Relaxed); }
pub fn start_arg() -> u64 { START_ARG.load(core::sync::atomic::Ordering::Relaxed) }

// O kernel entra com RSP alinhado em 16 e sem endereco de retorno; a ABI exige RSP = 8 (mod 16)
// na entrada da funcao, entao alinhamos e chamamos como se fosse uma `call` normal.
core::arch::global_asm!(
    ".section .text._start,\"ax\"",
    ".global _start",
    "_start:",
    "    xor ebp, ebp",
    "    and rsp, -16",
    "    call nx_save_start_arg",
    "    call nx_main_trampoline",
    "    ud2",
);

extern "Rust" { fn nx_main() -> u8; }

#[no_mangle]
extern "C" fn nx_main_trampoline() -> ! {
    let code = unsafe { nx_main() };
    crate::sys::exit(code)
}

/// Declara o `main` do programa: `fer_rt::entry!(fn_que_devolve_u8)`.
#[macro_export]
macro_rules! entry {
    ($f:path) => {
        #[no_mangle]
        pub extern "Rust" fn nx_main() -> u8 { $f() }
    };
}
