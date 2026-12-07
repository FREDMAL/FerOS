//! CPU backend selection and architecture-neutral interfaces.

pub mod traits;

#[cfg(target_arch = "x86_64")]
pub mod x86_64;

#[cfg(target_arch = "aarch64")]
pub mod aarch64;

#[cfg(target_arch = "arm")]
pub mod arm32;
pub mod context_switch;
pub mod interrupts;
