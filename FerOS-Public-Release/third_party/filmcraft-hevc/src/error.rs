#[allow(unused_imports)]
use crate::prelude::*;
use filmcraft_bitstream::BitError;

/// Errors produced by the decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The bitstream ended early or contained an invalid Exp-Golomb code.
    Bitstream(BitError),
    /// A syntax element had a value outside its legal range.
    Invalid(String),
    /// A valid feature this decoder does not implement (yet).
    Unsupported(String),
    /// A slice referenced a parameter set that has not been received.
    MissingParameterSet(String),
}

impl From<BitError> for Error {
    fn from(e: BitError) -> Error { Error::Bitstream(e) }
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Bitstream(e) => write!(f, "bitstream error: {e}"),
            Error::Invalid(s) => write!(f, "invalid bitstream: {s}"),
            Error::Unsupported(s) => write!(f, "unsupported: {s}"),
            Error::MissingParameterSet(s) => write!(f, "missing parameter set: {s}"),
        }
    }
}

pub type Result<T> = core::result::Result<T, Error>;

pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

pub(crate) fn unsupported<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Unsupported(msg.into()))
}

/// `ensure!(cond, "message")` returns `Error::Invalid` when `cond` is false.
macro_rules! ensure {
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err($crate::error::Error::Invalid(format!($($arg)+)));
        }
    };
}
pub(crate) use ensure;
