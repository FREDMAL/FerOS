//! C3.134: threads do kernel para os programas do Fer.
//!
//! Uma thread divide tudo com o processo (memoria, heap, descritores, capabilities); so a pilha e os registradores sao
//! dela. O kernel a escalona como qualquer processo, em qualquer processador: e assim que a interface e o navegador usam
//! mais de um nucleo. Regras:
//! - um `panic!` em qualquer thread termina o processo inteiro (o kernel derruba todas as threads, como uma falta);
//! - a pilha vem do heap e nao tem pagina de guarda: closures de thread devem ser rasas (sem recursao funda);
//! - `JoinHandle` descartado sem `join` = thread solta (a pilha fica com ela ate o processo terminar).
use crate::par::Pool;
use crate::sys;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

/// Pilha padrao de uma thread (64 KiB).
pub const DEFAULT_STACK: usize = 64 * 1024;

type Body = Box<dyn FnOnce() -> i64 + Send>;

// A thread nova comeca aqui: RSP = topo da pilha (alinhado em 16, sem endereco de retorno), RDI = a closure.
core::arch::global_asm!(
    ".section .text.nx_thread_start,\"ax\"",
    ".global nx_thread_start",
    "nx_thread_start:",
    "    xor ebp, ebp",
    "    and rsp, -16",
    "    call nx_thread_main",
    "    ud2",
);
extern "C" { fn nx_thread_start(); }

#[no_mangle]
extern "C" fn nx_thread_main(arg: u64) -> ! {
    // SEGURANCA: `arg` e o `Box<Body>` que `spawn` vazou para esta thread (dono unico daqui em diante).
    let body: Box<Body> = unsafe { Box::from_raw(arg as *mut Body) };
    let code = body();
    sys::thread_exit(code)
}

/// Thread em execucao (ou terminada e ainda nao recolhida).
pub struct JoinHandle { tid: u32, stack: Option<Vec<u128>> }

impl JoinHandle {
    pub fn tid(&self) -> u32 { self.tid }
    /// Terminou? (nao recolhe; `join` recolhe)
    pub fn try_join(&mut self) -> Option<i64> {
        match sys::thread_join(self.tid) {
            Ok(c) => { self.stack = None; Some(c) }
            Err(-11) => None,
            Err(_) => { self.stack = None; Some(i64::MIN) }
        }
    }
    /// Espera a thread terminar e devolve o codigo que a closure retornou.
    pub fn join(mut self) -> i64 {
        loop {
            if let Some(c) = self.try_join() { return c; }
            sys::sleep_ms(1);
        }
    }
}

impl Drop for JoinHandle {
    fn drop(&mut self) {
        // Ainda rodando: a pilha nao pode voltar ao heap (seria memoria em uso por outra thread). Fica com ela.
        if let Some(s) = self.stack.take() { core::mem::forget(s); }
    }
}

/// Cria uma thread que roda `f` com uma pilha de `stack` bytes. `None` se o kernel recusou (tabela cheia).
pub fn spawn_with_stack<F: FnOnce() -> i64 + Send + 'static>(stack: usize, f: F) -> Option<JoinHandle> {
    let words = stack.max(16 * 1024).div_ceil(16);
    let mut mem: Vec<u128> = Vec::new();
    if mem.try_reserve_exact(words).is_err() { return None; }
    mem.resize(words, 0);
    let top = (mem.as_ptr() as u64 + (words * 16) as u64) & !15;
    let body: Box<Body> = Box::new(Box::new(f));
    let arg = Box::into_raw(body);
    // SEGURANCA: a pilha (`mem`) vive no `JoinHandle` ate a thread terminar; a closure foi entregue a ela por `arg`.
    let tid = unsafe { sys::thread_spawn(nx_thread_start as *const () as usize as u64, top, arg as u64) };
    if tid <= 0 {
        drop(unsafe { Box::from_raw(arg) });
        return None;
    }
    Some(JoinHandle { tid: tid as u32, stack: Some(mem) })
}

/// Cria uma thread com a pilha padrao.
pub fn spawn<F: FnOnce() -> i64 + Send + 'static>(f: F) -> Option<JoinHandle> { spawn_with_stack(DEFAULT_STACK, f) }

/// Auxiliares de um `Pool`: threads que ficam ajudando `Pool::run`. Enquanto ha trabalho saindo, giram (resposta em
/// microssegundos); ociosas, dormem 1 ms e, depois de ~100 ms paradas, 8 ms: quase nada de bateria. Como quem chama
/// `run` tambem trabalha, uma auxiliar dormindo so deixa o trabalho um pouco mais lento, nunca parado.
pub struct Workers { pub started: u32 }

static WORKERS_UP: AtomicU32 = AtomicU32::new(0);
static HELPER_PRIORITY: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(-1);
/// C3.176: prioridade BeOS das auxiliares que `Workers::start` subir daqui em diante (`None` = a de quem cria).
pub fn set_helper_priority(p: Option<i32>) { HELPER_PRIORITY.store(p.unwrap_or(-1), Ordering::Relaxed); }

impl Workers {
    /// Sobe ate `n` auxiliares para `pool` (que vive para sempre). Devolve quantas o kernel aceitou.
    pub fn start(pool: &'static Pool, n: u32) -> Workers {
        let p = HELPER_PRIORITY.load(Ordering::Relaxed);
        Self::start_with_priority(pool, n, (p >= 0).then_some(p))
    }
    /// C3.176: como `start`, com cada auxiliar na prioridade BeOS `priority` (a da interface: as faixas do plano de
    /// vídeo não podem ficar atrás de um decodificador).
    pub fn start_with_priority(pool: &'static Pool, n: u32, priority: Option<i32>) -> Workers {
        let mut started = 0;
        for _ in 0..n {
            let h = spawn_with_stack(32 * 1024, move || {
                if let Some(p) = priority { let _ = crate::kernel_kit::set_thread_priority(0, p); }
                helper_loop(pool)
            });
            match h { Some(h) => { core::mem::forget(h); started += 1; } None => break }
        }
        WORKERS_UP.fetch_add(started, Ordering::Relaxed);
        Workers { started }
    }
}

/// Quantas auxiliares de pool este processo subiu.
pub fn workers_up() -> u32 { WORKERS_UP.load(Ordering::Relaxed) }

fn helper_loop(pool: &'static Pool) -> i64 {
    let mut idle_ms = 0u64;
    loop {
        if pool.worker_step() { idle_ms = 0; continue; }
        // gira um pouco: no meio de um quadro o proximo trabalho chega logo
        let mut spun = 0;
        while spun < 2000 && !pool.busy() { core::hint::spin_loop(); spun += 1; }
        if pool.busy() { continue; }
        let nap = if idle_ms < 100 { 1 } else { 8 };
        sys::sleep_ms(nap);
        idle_ms = idle_ms.saturating_add(nap);
    }
}
