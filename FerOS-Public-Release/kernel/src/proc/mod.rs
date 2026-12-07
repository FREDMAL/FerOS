pub mod address_space;
pub mod context;
pub mod lifecycle;
pub mod process;
pub mod stack;
pub mod table;
pub mod thread;

pub use address_space::{AddressSpaceDescriptor, AddressSpaceId, AddressSpaceState};
pub use lifecycle::{ProcessState, StateTransitionError};
pub use process::{Process, ProcessId};
pub use thread::{Thread, ThreadId, ThreadState};

// Execução de processos migrada do legado (`Ps/`, `architecture/team`).
pub mod group;
#[cfg(any(target_os = "none", test))]
pub mod image;
#[cfg(any(target_os = "none", test))]
pub mod task;
#[cfg(any(target_os = "none", test))]
pub mod tree;
