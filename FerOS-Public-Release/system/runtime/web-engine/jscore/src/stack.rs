//! Pilha grande para o motor: o interpretador é recursivo (cada chamada JS gasta alguns KB de pilha) e a pilha da GUI
//! do Fer é pequena. [`on_big_stack`] troca o `rsp` para um bloco do heap, roda a função e volta — assim o limite de
//! chamadas (`MAX_CALL_DEPTH`) cabe com folga sem aumentar a pilha de todo o programa.
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

/// Tamanho da pilha do motor (medido no host: 180 chamadas aninhadas com callbacks usam ~1 MiB; aqui sobra 4x).
pub const BIG_STACK: usize = 4 << 20;

struct Big { mem: UnsafeCell<Vec<u8>>, active: AtomicBool }
// `active` garante um dono por vez: quem chega com ela ocupada (código já rodando nela, ou outra thread nos testes do
// host) roda na própria pilha.
unsafe impl Sync for Big {}
static BIG: Big = Big { mem: UnsafeCell::new(Vec::new()), active: AtomicBool::new(false) };

/// Roda `f` na pilha grande (reentrante: chamada de dentro dela roda direto).
pub fn on_big_stack<R>(f: impl FnOnce() -> R) -> R {
    if BIG.active.swap(true, Ordering::Acquire) { return f(); }
    // SAFETY: só o dono de `active` mexe em `mem`.
    let mem = unsafe { &mut *BIG.mem.get() };
    if mem.len() < BIG_STACK { mem.resize(BIG_STACK, 0); }
    let top = (mem.as_mut_ptr() as usize + mem.len() - 64) & !15;
    let r = switch(top, f);
    BIG.active.store(false, Ordering::Release);
    r
}

#[cfg(target_arch = "x86_64")]
fn switch<R, F: FnOnce() -> R>(top: usize, f: F) -> R {
    let mut f = Some(f);
    let mut r: Option<R> = None;
    let mut data: (&mut Option<F>, &mut Option<R>) = (&mut f, &mut r);
    extern "C" fn tramp<R, F: FnOnce() -> R>(p: *mut u8) {
        // SAFETY: `p` aponta para `data`, vivo durante a chamada.
        let d = unsafe { &mut *(p as *mut (&mut Option<F>, &mut Option<R>)) };
        let f = d.0.take().unwrap();
        *d.1 = Some(f());
    }
    // SAFETY: `top` é o fim (alinhado a 16) de um bloco do heap só nosso; r12 (preservado pela convenção C) guarda o
    // `rsp` antigo, que volta depois da chamada.
    unsafe {
        core::arch::asm!(
            "mov r12, rsp",
            "mov rsp, {top}",
            "call {f}",
            "mov rsp, r12",
            top = in(reg) top,
            f = in(reg) tramp::<R, F> as *const () as usize,
            in("rdi") &mut data as *mut _ as *mut u8,
            out("r12") _,
            clobber_abi("C"),
        );
    }
    r.unwrap()
}

#[cfg(not(target_arch = "x86_64"))]
fn switch<R, F: FnOnce() -> R>(_top: usize, f: F) -> R { f() }
