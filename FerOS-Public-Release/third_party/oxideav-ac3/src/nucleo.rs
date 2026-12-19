//! Fer: os tipos do `oxideav-core` que o decodificador usa.
use crate::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Error { Invalid(String), Unsupported(String), NeedMore, Eof }
impl Error {
    pub fn invalid(s: impl Into<String>) -> Error { Error::Invalid(s.into()) }
    pub fn unsupported(s: impl Into<String>) -> Error { Error::Unsupported(s.into()) }
    pub fn other(s: impl Into<String>) -> Error { Error::Invalid(s.into()) }
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self { Error::Invalid(s) | Error::Unsupported(s) => f.write_str(s), Error::NeedMore => f.write_str("need more data"), Error::Eof => f.write_str("end of stream") }
    }
}
pub type Result<T> = core::result::Result<T, Error>;

pub mod bits {
    use super::{Error, Result};
    /// Leitor de bits, o mais significativo primeiro.
    #[derive(Clone)]
    pub struct BitReader<'a> { d: &'a [u8], at: u64 }
    impl<'a> BitReader<'a> {
        pub fn new(d: &'a [u8]) -> BitReader<'a> { BitReader { d, at: 0 } }
        pub fn bit_position(&self) -> u64 { self.at }
        pub fn read_u32(&mut self, n: u32) -> Result<u32> {
            if n > 32 || self.at + n as u64 > self.d.len() as u64 * 8 { return Err(Error::Invalid(crate::prelude::String::new())); }
            let (mut v, mut falta) = (0u64, n);
            while falta > 0 {
                let b = self.d[(self.at / 8) as usize];
                let livre = 8 - (self.at % 8) as u32;
                let k = livre.min(falta);
                v = (v << k) | ((b >> (livre - k)) as u64 & ((1 << k) - 1));
                self.at += k as u64;
                falta -= k;
            }
            Ok(v as u32)
        }
        pub fn skip(&mut self, n: u32) -> Result<()> {
            if self.at + n as u64 > self.d.len() as u64 * 8 { return Err(Error::Invalid(crate::prelude::String::new())); }
            self.at += n as u64;
            Ok(())
        }
    }
}

/// As funções de `f32`/`f64` que no `std` são métodos (aqui pela `libm`).
#[cfg(not(feature = "std"))]
#[allow(dead_code)]
pub trait Mat: Sized { fn sqrt(self) -> Self; fn sin(self) -> Self; fn cos(self) -> Self; fn powf(self, e: Self) -> Self; fn powi(self, e: i32) -> Self; fn exp(self) -> Self; fn ln(self) -> Self; fn log2(self) -> Self; fn log10(self) -> Self; fn floor(self) -> Self; fn ceil(self) -> Self; fn round(self) -> Self; fn atan2(self, x: Self) -> Self; fn sin_cos(self) -> (Self, Self); fn mul_add(self, a: Self, b: Self) -> Self; }
#[cfg(not(feature = "std"))]
macro_rules! mat { ($t:ty, $sqrt:ident $sin:ident $cos:ident $pow:ident $exp:ident $ln:ident $log2:ident $log10:ident $floor:ident $ceil:ident $round:ident $atan2:ident) => {
    impl Mat for $t {
        fn sqrt(self) -> Self { libm::$sqrt(self) } fn sin(self) -> Self { libm::$sin(self) } fn cos(self) -> Self { libm::$cos(self) }
        fn powf(self, e: Self) -> Self { libm::$pow(self, e) } fn powi(self, e: i32) -> Self {
            // por quadrados: a `pow` da libm custaria mil vezes mais, e isto roda por amostra
            let (mut b, mut n, mut r) = (self, e.unsigned_abs(), 1.0);
            while n > 0 { if n & 1 == 1 { r *= b; } b *= b; n >>= 1; }
            if e < 0 { 1.0 / r } else { r }
        }
        fn exp(self) -> Self { libm::$exp(self) } fn ln(self) -> Self { libm::$ln(self) } fn log2(self) -> Self { libm::$log2(self) } fn log10(self) -> Self { libm::$log10(self) }
        fn floor(self) -> Self { libm::$floor(self) } fn ceil(self) -> Self { libm::$ceil(self) } fn round(self) -> Self { libm::$round(self) }
        fn atan2(self, x: Self) -> Self { libm::$atan2(self, x) } fn sin_cos(self) -> (Self, Self) { (libm::$sin(self), libm::$cos(self)) }
        fn mul_add(self, a: Self, b: Self) -> Self { self * a + b }
    }
} }
#[cfg(not(feature = "std"))]
mat!(f32, sqrtf sinf cosf powf expf logf log2f log10f floorf ceilf roundf atan2f);
#[cfg(not(feature = "std"))]
mat!(f64, sqrt sin cos pow exp log log2 log10 floor ceil round atan2);
