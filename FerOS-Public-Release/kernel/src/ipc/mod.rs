//! Kernel-side IPC integration boundary. Message wire format lives in sdk/fer-ipc.
//! C27: cada endpoint tem duas pistas (ida e volta) com reserva de lugar para as respostas: `messages.rs`.
pub use fer_ipc::{EndpointId, IpcResult, MessageHeader};

// Mensagens entre tarefas e memória compartilhada (legado `Ke/ipc.rs`, `Ke/shm.rs`).
pub mod messages;
#[cfg(any(target_os = "none", test))]
pub mod shm;
