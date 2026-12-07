//! C3.134: trabalho em paralelo dentro de um processo (threads do kernel), sem syscalls no caminho quente.
//!
//! `Pool::run(n, f)` executa `f(0) .. f(n-1)`, cada indice exatamente uma vez, e so volta quando todos terminaram. Quem
//! chama tambem trabalha: pega pedacos do mesmo contador atomico que as threads auxiliares. Se nenhuma auxiliar estiver
//! acordada (dormindo para poupar bateria, ou o processador ocupado), quem chama faz tudo sozinho, sem esperar ninguem.
//! As auxiliares chamam `worker_step` em laco (ver `thread::Workers`); aqui so mora o protocolo, testado no host.
//!
//! Protocolo: `gen` impar = ha um trabalho publicado. Uma auxiliar so toca o trabalho depois de se anunciar
//! (`inside += 1`) e conferir que `gen` nao mudou; quem publicou so volta depois de fechar (`gen` par) e ver `inside == 0`.
//! Assim a closure (emprestada da pilha de quem chamou) nunca e usada depois que `run` volta.
use core::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering::SeqCst};

struct Job<'a> { n: usize, f: &'a (dyn Fn(usize) + Sync) }

pub struct Pool {
    gen: AtomicU64,
    job: AtomicPtr<()>,
    next: AtomicUsize,
    inside: AtomicUsize,
    /// Indices executados pelas auxiliares (diagnostico: quanto do trabalho saiu da thread que chamou).
    pub helped: AtomicU64,
}

impl Default for Pool { fn default() -> Self { Self::new() } }

impl Pool {
    pub const fn new() -> Self {
        Self { gen: AtomicU64::new(0), job: AtomicPtr::new(core::ptr::null_mut()), next: AtomicUsize::new(0), inside: AtomicUsize::new(0), helped: AtomicU64::new(0) }
    }

    /// Executa `f(i)` para todo `i < n` (em qualquer ordem, em qualquer thread) e espera todos terminarem.
    /// Nao e reentrante: uma chamada por vez (a thread da interface).
    pub fn run(&self, n: usize, f: &(dyn Fn(usize) + Sync)) {
        if n == 0 { return; }
        if n == 1 { f(0); return; }
        let job = Job { n, f };
        self.next.store(0, SeqCst);
        self.job.store(&job as *const Job as *mut (), SeqCst);
        self.gen.fetch_add(1, SeqCst); // impar: publicado
        loop {
            let i = self.next.fetch_add(1, SeqCst);
            if i >= n { break; }
            f(i);
        }
        self.gen.fetch_add(1, SeqCst); // par: ninguem mais entra
        // quem ja entrou pode estar no meio de um indice: espera (curto: no maximo um pedaco por auxiliar)
        while self.inside.load(SeqCst) != 0 { core::hint::spin_loop(); }
        self.job.store(core::ptr::null_mut(), SeqCst);
    }

    /// Ha trabalho publicado agora (para a auxiliar decidir entre girar e dormir)?
    pub fn busy(&self) -> bool { self.gen.load(SeqCst) & 1 == 1 }

    /// Uma passada de auxiliar: se ha trabalho, ajuda ate os indices acabarem. `true` se executou algum.
    pub fn worker_step(&self) -> bool {
        let g = self.gen.load(SeqCst);
        if g & 1 == 0 { return false; }
        self.inside.fetch_add(1, SeqCst);
        if self.gen.load(SeqCst) != g { self.inside.fetch_sub(1, SeqCst); return false; }
        // SEGURANCA: `gen` ainda e `g` depois de nos anunciarmos: `run` nao pode voltar (espera `inside == 0`), entao o
        // `Job` na pilha dele continua vivo ate o `fetch_sub` abaixo.
        let job = unsafe { &*(self.job.load(SeqCst) as *const Job) };
        let mut did = 0u64;
        loop {
            let i = self.next.fetch_add(1, SeqCst);
            if i >= job.n { break; }
            (job.f)(i);
            did += 1;
        }
        if did > 0 { self.helped.fetch_add(did, SeqCst); }
        self.inside.fetch_sub(1, SeqCst);
        did > 0
    }

    /// `f(&mut items[i])` para cada item, em paralelo (cada item com uma thread so).
    pub fn for_each_mut<T: Send>(&self, items: &mut [T], f: &(dyn Fn(&mut T) + Sync)) {
        struct Base<T>(*mut T);
        unsafe impl<T: Send> Sync for Base<T> {}
        let base = Base(items.as_mut_ptr());
        let base = &base;
        // SEGURANCA: `run` entrega cada indice < len exatamente uma vez, entao nenhum item tem dois `&mut` ao mesmo tempo,
        // e todos terminam antes de `items` voltar a ser usado.
        self.run(items.len(), &move |i| f(unsafe { &mut *base.0.add(i) }));
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::vec::Vec;

    #[test]
    fn every_index_runs_exactly_once_with_and_without_helpers() {
        for helpers in [0usize, 1, 3] {
            let pool = Arc::new(Pool::new());
            let stop = Arc::new(AtomicBool::new(false));
            let hs: Vec<_> = (0..helpers).map(|_| { let (p, s) = (pool.clone(), stop.clone()); std::thread::spawn(move || while !s.load(SeqCst) { if !p.worker_step() { std::thread::yield_now(); } }) }).collect();
            for round in 0..300usize {
                let n = 1 + round % 37;
                let hits: Vec<AtomicUsize> = (0..n).map(|_| AtomicUsize::new(0)).collect();
                pool.run(n, &|i| { hits[i].fetch_add(1, SeqCst); if i % 5 == 0 { std::thread::yield_now(); } });
                assert!(hits.iter().all(|h| h.load(SeqCst) == 1), "helpers {helpers} round {round}");
            }
            stop.store(true, SeqCst);
            for h in hs { h.join().unwrap(); }
            if helpers == 0 { assert_eq!(pool.helped.load(SeqCst), 0); }
        }
    }

    #[test]
    fn for_each_mut_gives_each_item_to_one_thread() {
        let pool = Arc::new(Pool::new());
        let stop = Arc::new(AtomicBool::new(false));
        let hs: Vec<_> = (0..2).map(|_| { let (p, s) = (pool.clone(), stop.clone()); std::thread::spawn(move || while !s.load(SeqCst) { if !p.worker_step() { std::thread::yield_now(); } }) }).collect();
        let mut v: Vec<u64> = (0..1000).collect();
        for _ in 0..50 { pool.for_each_mut(&mut v, &|x| *x += 1); }
        assert!(v.iter().enumerate().all(|(i, &x)| x == i as u64 + 50));
        stop.store(true, SeqCst);
        for h in hs { h.join().unwrap(); }
    }

    #[test]
    fn idle_pool_has_no_work_and_helpers_do_nothing() {
        let p = Pool::new();
        assert!(!p.busy());
        assert!(!p.worker_step());
        p.run(0, &|_| panic!("nada a fazer"));
        let hit = AtomicUsize::new(0);
        p.run(1, &|_| { hit.fetch_add(1, SeqCst); });
        assert_eq!(hit.load(SeqCst), 1);
        assert!(!p.busy());
    }
}
