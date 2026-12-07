#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

//! FerOS kernel.
//!
//! Estrutura própria do FerOS (C14): os mecanismos arquiteturais das etapas
//! C1..C13 (arch, boot, mem, irq, sched, proc, sync, ipc, diag) convivem com
//! os subsistemas de execução migrados da árvore legada C3.201, agora
//! organizados por responsabilidade e não mais pelos prefixos NT/BeOS
//! (Ke/Mm/Ps/Ob/Ex/HAL/Io/Fs/nt/kkit/team). Veja `docs/ARCHITECTURE.md` e
//! `docs/MIGRATION.md`.

#[cfg(test)]
#[macro_use]
extern crate std;

// `platform` vem primeiro: define as macros `kprint!`/`kprintln!` (console serial).
#[macro_use]
pub mod platform;

pub mod arch;
pub mod boot;
pub mod diag;
pub mod fs;
pub mod io;
pub mod ipc;
pub mod irq;
#[cfg(any(target_os = "none", test))]
pub mod kobj;
pub mod mem;
pub mod proc;
pub mod sched;
pub mod sync;
#[cfg(any(target_os = "none", test))]
pub mod syscall;

#[cfg(target_os = "none")]
pub mod ring0;
#[cfg(target_os = "none")]
pub mod runtime;
#[cfg(target_os = "none")]
pub mod init;

pub const KERNEL_NAME: &str = "FerOS";
pub const FOUNDATION_VERSION: &str = "C22.7";
pub const KERNEL_VERSION: &str = "0.25.0";
