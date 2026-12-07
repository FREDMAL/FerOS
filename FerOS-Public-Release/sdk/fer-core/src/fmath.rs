//! Matematica de `f32` sem `std`: os metodos que o `core` ainda nao oferece, via `libm`.
//! Os nomes sao os mesmos de `std`, entao o codigo portado do Fer nao muda.
pub trait F32Ext: Sized {
    fn sqrt(self) -> f32;
    fn floor(self) -> f32;
    fn ceil(self) -> f32;
    fn round(self) -> f32;
    fn trunc(self) -> f32;
    fn fract(self) -> f32;
    fn powi(self, n: i32) -> f32;
    fn powf(self, e: f32) -> f32;
    fn sin(self) -> f32;
    fn cos(self) -> f32;
    fn atan2(self, x: f32) -> f32;
    fn exp(self) -> f32;
    fn ln(self) -> f32;
}

impl F32Ext for f32 {
    #[inline] fn sqrt(self) -> f32 { libm::sqrtf(self) }
    #[inline] fn floor(self) -> f32 { libm::floorf(self) }
    #[inline] fn ceil(self) -> f32 { libm::ceilf(self) }
    #[inline] fn round(self) -> f32 { libm::roundf(self) }
    #[inline] fn trunc(self) -> f32 { libm::truncf(self) }
    #[inline] fn fract(self) -> f32 { self - libm::truncf(self) }
    #[inline] fn powi(self, n: i32) -> f32 {
        // multiplicacao repetida (exata para os expoentes pequenos usados no shell)
        let (mut base, mut e, mut acc) = (self, n.unsigned_abs(), 1.0f32);
        while e > 0 { if e & 1 == 1 { acc *= base; } base *= base; e >>= 1; }
        if n < 0 { 1.0 / acc } else { acc }
    }
    #[inline] fn powf(self, e: f32) -> f32 { libm::powf(self, e) }
    #[inline] fn sin(self) -> f32 { libm::sinf(self) }
    #[inline] fn cos(self) -> f32 { libm::cosf(self) }
    #[inline] fn atan2(self, x: f32) -> f32 { libm::atan2f(self, x) }
    #[inline] fn exp(self) -> f32 { libm::expf(self) }
    #[inline] fn ln(self) -> f32 { libm::logf(self) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_std_on_typical_values() {
        for x in [-3.7f32, -0.5, 0.0, 0.49, 0.5, 1.5, 2.5, 100.25] {
            assert_eq!(F32Ext::floor(x), x.floor());
            assert_eq!(F32Ext::ceil(x), x.ceil());
            assert_eq!(F32Ext::round(x), x.round(), "round({x}) deve arredondar metade para longe de zero como std");
            assert_eq!(F32Ext::trunc(x), x.trunc());
            assert!((F32Ext::fract(x) - x.fract()).abs() < 1e-6);
            assert!((F32Ext::sin(x) - x.sin()).abs() < 1e-5 && (F32Ext::cos(x) - x.cos()).abs() < 1e-5);
            assert_eq!(F32Ext::powi(x, 3), x * x * x);
            assert_eq!(F32Ext::powi(x, 2), x * x);
        }
        assert_eq!(F32Ext::sqrt(2.25), 1.5);
        assert!((F32Ext::atan2(1.0, -1.0) - 1.0f32.atan2(-1.0)).abs() < 1e-6);
        assert!((F32Ext::powf(2.0, 0.5) - 2f32.sqrt()).abs() < 1e-6);
        assert!((F32Ext::exp(1.0) - core::f32::consts::E).abs() < 1e-6);
        assert!((F32Ext::ln(core::f32::consts::E) - 1.0).abs() < 1e-6);
        assert_eq!(F32Ext::powi(2.0, -2), 0.25);
    }
}
