//! Adaptador do escalonador Ring 0 para a arquitetura nova.
//!
//! O kernel antigo possui um escalonador round-robin de processos em `crate::sched::engine`
//! e o loop de despacho/context switch de usuario em `crate::runtime::run_group`.
//! Reexportamos a politica real sem introduzir um segundo scheduler concorrente.
//!
//! IMPORTANTE: o runtime atual e cooperativo entre entradas/saidas de syscall.
//! IRQ0 contabiliza ticks e aplica watchdog, mas ainda nao troca tarefas no meio
//! de uma instrucao de Ring 3. Preempcao temporal real exige stacks de kernel
//! independentes por processo e troca atomica do contexto salvo.

pub use crate::sched::engine::{
    Pick, Sched, TaskState, DEADLOCK_VECTOR, LIVELOCK_VECTOR, MAX_PROCS,
    MAX_SWITCHES, ORPHAN_VECTOR,
};

/// Modo efetivamente habilitado nesta versao; nao anuncia preempcao ainda inexistente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedulingMode {
    RoundRobinAtKernelBoundaries,
}

pub const MODE: SchedulingMode = SchedulingMode::RoundRobinAtKernelBoundaries;
