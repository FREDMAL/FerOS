//! C3.175 — **Media Kit** do FerOS, no modelo do BeOS: a mídia é um grafo de nós independentes (cada um na sua
//! thread, com a sua prioridade) que trocam **buffers** por conexões explícitas; cada buffer carrega o **tempo de
//! apresentação** num **relógio de mídia** comum; cada nó acorda a tempo de entregar o buffer considerando a
//! **latência** dele e a de todos depois dele, e descarta o que já chegaria atrasado em vez de travar o resto.
//!
//! | BeOS                         | aqui                                   |
//! |------------------------------|----------------------------------------|
//! | `BMediaNode`/`BMediaEventLooper` | [`node::MediaNode`] + [`node::EventLooper`] |
//! | `BTimedEventQueue`           | [`event::TimedEventQueue`]             |
//! | `BBufferGroup`/`BBuffer`     | [`buffer::BufferGroup`]/[`buffer::BufferHeader`] (dados numa Área do kernel) |
//! | `BTimeSource`                | [`time::MediaClock`] + [`time::DriftEstimator`] (publicado na fonte de tempo do kernel) |
//! | `BMediaRoster`               | [`graph::Roster`] (formato, latência, mestre do relógio, start/stop/seek) |
//! | `media_format`               | [`format::MediaFormat`]                |
//! | `suggest_thread_priority`    | [`priority::suggest_thread_priority`]  |
//!
//! Tudo é puro (sem syscalls) e testado no host contra um barramento simulado; com a feature `rt`, [`rt`] liga isto às
//! portas, áreas e fontes de tempo do kernel (`fer_rt::kernel_kit`, C3.174).
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod buffer;
pub mod event;
pub mod format;
pub mod graph;
pub mod node;
pub mod priority;
pub mod time;
pub mod wire;
#[cfg(all(feature = "rt", not(test)))]
pub mod rt;

#[cfg(test)]
mod sim;
