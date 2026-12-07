//! Diagnostics primitives suitable for no_std environments.

pub mod ring;
pub mod level;
pub mod lat;

pub use level::LogLevel;
pub use ring::{LogRecord, RingBuffer};

// Autotestes de boot e baseline de desempenho (legado `Ex/`).
#[cfg(target_os = "none")]
pub mod benchmark;
#[cfg(target_os = "none")]
pub mod selftest;
