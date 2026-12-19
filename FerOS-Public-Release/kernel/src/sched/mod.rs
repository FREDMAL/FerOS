//! Architecture-neutral scheduler model. Dispatch and actual CPU context
//! switching are intentionally not implemented in C3.
pub mod thread;
pub mod policy;

pub use thread::{ThreadId, ThreadState, ThreadInfo};

pub mod ready_queue;
pub mod scheduler;
pub mod timer;
pub mod dispatch;
pub mod preemption;

// Escalonador de execução e regras SMP migrados do legado (`Ke/sched.rs`, `Ke/smp.rs`).
#[cfg(any(target_os = "none", test))]
pub mod engine;
pub mod smp;
/// C22.9: dica do MWAIT para o repouso fundo dos processadores.
pub mod cstate;
/// C25: regras de economia de energia (dica da interface, EPP, acordadas alinhadas).
pub mod energia;
