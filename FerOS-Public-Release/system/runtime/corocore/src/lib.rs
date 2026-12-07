//! **Corrotinas com pilha própria** (x86_64 System V, uma única thread, sem kernel).
//!
//! Por quê: o kernel é cooperativo e não tem threads nem memória compartilhada, então o driver USB, que precisa *esperar* o hardware
//! (até segundos quando um pendrive não responde), congelava a interface inteira. Com uma corrotina, o trabalho do USB roda numa pilha
//! separada e, quando chega num ponto de espera (`pause`), **devolve o controle ao laço da tela**; o laço o retoma no quadro seguinte.
//! Nada de kernel novo: é só uma troca de contexto de ~6 registradores.
//!
//! Regras: uma thread só; a corrotina não pode tocar em nada que o laço principal esteja usando ao mesmo tempo (o chamador garante,
//! entregando os dados por ponteiro bruto e só mexendo neles de novo depois que a corrotina terminou); `panic = "abort"`.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::{boxed::Box, vec, vec::Vec};

core::arch::global_asm!(
    ".global corocore_switch",
    "corocore_switch:",
    "push rbp",
    "push rbx",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov [rdi], rsp",
    "mov rsp, rsi",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbx",
    "pop rbp",
    "ret",
);
extern "C" {
    /// Guarda a pilha atual em `*save` e passa a usar `to`.
    fn corocore_switch(save: *mut usize, to: usize);
}

const CANARY: u64 = 0xC0DE_C0DE_5AFE_57AC;
pub const DEFAULT_STACK: usize = 384 * 1024;

pub struct Coro {
    stack: Vec<u8>,
    sp: usize,
    caller: usize,
    f: Option<Box<dyn FnOnce()>>,
    done: bool,
}

// Corrotina em execucao. No aparelho ha UMA thread (o userland nao tem threads), entao um `static` basta. Nos testes de host o
// `cargo test` roda os testes em threads PARALELAS: com um `static` compartilhado elas trocavam a corrotina "atual" uma da outra
// (SIGSEGV/SIGABRT em ~1/3 das execucoes). Nos testes ele e por thread.
#[cfg(not(test))]
static mut CURRENT_PTR: *mut Coro = core::ptr::null_mut();
#[cfg(not(test))]
#[inline] fn cur() -> *mut Coro { unsafe { CURRENT_PTR } }
#[cfg(not(test))]
#[inline] fn set_cur(c: *mut Coro) { unsafe { CURRENT_PTR = c } }
#[cfg(test)]
std::thread_local! { static CURRENT_TL: core::cell::Cell<*mut Coro> = const { core::cell::Cell::new(core::ptr::null_mut()) }; }
#[cfg(test)]
fn cur() -> *mut Coro { CURRENT_TL.with(|c| c.get()) }
#[cfg(test)]
fn set_cur(p: *mut Coro) { CURRENT_TL.with(|c| c.set(p)) }

extern "C" fn trampoline() -> ! {
    unsafe {
        let c = cur();
        if let Some(f) = (*c).f.take() { f(); }
        (*c).done = true;
        // volta ao chamador para sempre (quem retomar uma corrotina terminada é erro de uso e `resume` recusa)
        loop { corocore_switch(&mut (*c).sp, (*c).caller); }
    }
}

impl Coro {
    pub fn new(f: impl FnOnce() + 'static) -> Box<Coro> { Coro::with_stack(DEFAULT_STACK, f) }

    pub fn with_stack(bytes: usize, f: impl FnOnce() + 'static) -> Box<Coro> {
        let bytes = bytes.max(16 * 1024) & !15;
        let mut stack = vec![0u8; bytes];
        stack[..8].copy_from_slice(&CANARY.to_le_bytes());
        let top = (stack.as_mut_ptr() as usize + bytes) & !15;
        // [slot] = endereço da trampolim (alinhado em 16); [slot+8] = "endereço de retorno" falso; abaixo, os 6 registradores salvos
        let slot = top - 16;
        unsafe {
            *(slot as *mut usize) = trampoline as *const () as usize;
            *((slot + 8) as *mut usize) = 0;
            for i in 1..=6 { *((slot - 8 * i) as *mut usize) = 0; }
        }
        Box::new(Coro { stack, sp: slot - 48, caller: 0, f: Some(Box::new(f)), done: false })
    }

    pub fn done(&self) -> bool { self.done }

    /// A pilha estourou? (o canário no fundo foi sobrescrito)
    pub fn overflowed(&self) -> bool { self.stack[..8] != CANARY.to_le_bytes() }

    /// Roda a corrotina até ela pausar (`pause`) ou terminar. Devolve `true` se terminou.
    pub fn resume(&mut self) -> bool {
        if self.done { return true; }
        unsafe {
            let prev = cur();
            set_cur(self);
            corocore_switch(&mut self.caller, self.sp);
            set_cur(prev);
        }
        self.done
    }
}

/// Estamos dentro de uma corrotina?
pub fn inside() -> bool { !cur().is_null() }

/// Devolve o controle a quem retomou esta corrotina; volta aqui no próximo `resume`. Fora de corrotina não faz nada e devolve `false`.
pub fn suspend() -> bool {
    unsafe {
        let c = cur();
        if c.is_null() { return false; }
        corocore_switch(&mut (*c).sp, (*c).caller);
        true
    }
}

#[cfg(test)]
mod tests;
