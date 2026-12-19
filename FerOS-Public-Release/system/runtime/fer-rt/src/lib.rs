//! Runtime minimo do userland Fer (Ring 3): syscalls, alocador, `_start` e panic.
//! A logica pura (alocador, decodificacao de eventos, layout) e testada no host.
#![cfg_attr(not(test), no_std)]

pub mod alloc_pool;
/// C3.134: protocolo de trabalho em paralelo (puro, testado no host).
pub mod par;
#[cfg(any(feature = "rt", test))]
extern crate alloc;
/// C3.134: threads do kernel: `spawn`/`join` e as auxiliares de um `par::Pool`.
#[cfg(all(feature = "rt", not(test)))]
pub mod thread;
pub mod abi;
/// C22.8: caminhos das configurações (`/config`) e migração de `/downloads`.
pub mod paths;
/// C3.161: protocolo versionado de controle entre aplicativos `.fer` e o processo GUI.
#[cfg(any(feature = "rt", test))]
pub mod app_protocol;
/// C21: interface <-> acpi-svc (bateria e botões).
pub mod acpi_protocol;
/// C22: interface <-> drivers em processo próprio (USB, som, toque): pedidos pequenos + área compartilhada.
#[cfg(any(feature = "rt", test))]
pub mod svc_protocol;
/// C22: o lado do serviço e o lado da interface do `svc_protocol` (área, pedidos, prazos).
#[cfg(all(feature = "rt", not(test)))]
pub mod svc;
/// C3.157: handles e gerenciamento de processos de aplicativos.
#[cfg(all(feature = "rt", not(test)))]
pub mod app;
#[cfg(all(feature = "rt", not(test)))]
pub mod sys;
/// C3.174: Kernel Kit (semaforos, portas, areas, fontes de tempo, prioridades) no modelo BeOS/Haiku.
#[cfg(all(feature = "rt", not(test)))]
pub mod kernel_kit;
/// C27: as duas rodovias do IPC (ida: comandos e pedidos; volta: respostas e eventos).
#[cfg(any(feature = "rt", test))]
pub mod rodovia;
/// C25: acordar a interface pela porta "gui-acorda".
#[cfg(all(feature = "rt", not(test)))]
pub mod acorda;
#[cfg(all(feature = "rt", not(test)))]
pub mod rt;
