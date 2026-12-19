#![no_std]
//! Contratos binários básicos do FerOS.
//!
//! Regra: estruturas ABI usam larguras explícitas; nunca exponha `usize`,
//! ponteiros Rust, referências ou enums Rust sem representação definida.

/// Números de syscall e capabilities (fonte única para kernel, runtime e user.S).
pub mod syscall;
/// C25: bits da dica de energia (`SYS_POWER_HINT`).
pub mod energia;
/// C27: as duas rodovias do IPC (pistas de ida e de volta).
pub mod rodovia;

pub type FerStatus = u32;
pub type FerObjectId = u64;
pub type FerTaskId = u64;
pub type FerEndpointId = u64;

pub const FER_ABI_MAJOR: u16 = 1;
pub const FER_ABI_MINOR: u16 = 0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FerVersion {
    pub major: u16,
    pub minor: u16,
    pub patch: u32,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok = 0,
    InvalidArgument = 1,
    NotFound = 2,
    PermissionDenied = 3,
    NotSupported = 4,
    OutOfMemory = 5,
    Busy = 6,
    TimedOut = 7,
    BufferTooSmall = 8,
    BadState = 9,
    Io = 10,
}

impl Status {
    pub const fn code(self) -> FerStatus { self as FerStatus }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct Handle(pub u64);

impl Handle {
    pub const INVALID: Self = Self(0);
    pub const fn is_valid(self) -> bool { self.0 != 0 }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AbiInfo {
    pub major: u16,
    pub minor: u16,
    pub pointer_width_bits: u8,
    pub endian: u8,
    pub reserved: u16,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abi_records_have_fixed_layout() {
        assert_eq!(core::mem::size_of::<FerVersion>(), 8);
        assert_eq!(core::mem::size_of::<Handle>(), 8);
        assert_eq!(core::mem::size_of::<AbiInfo>(), 8);
    }
    #[test]
    fn invalid_handle_is_zero() {
        assert!(!Handle::INVALID.is_valid());
        assert!(Handle(7).is_valid());
    }
}
