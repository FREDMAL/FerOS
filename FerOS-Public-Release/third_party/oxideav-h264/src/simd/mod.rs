//! SIMD fast paths for the H.264 decoder hot spots.
//!
//! The H.264 decoder spends the majority of its wall time in a small
//! number of pixel kernels:
//!
//! * [`interpolate_luma`] — 6-tap quarter-pel luma interpolation
//!   (§8.4.2.2.1). The classic H.264 hotspot — per-output-pixel cost
//!   of the diagonal "j" position is two 6-tap FIRs (one row, one
//!   column on intermediates).
//! * [`interpolate_chroma`] — bilinear chroma interpolation (§8.4.2.2.2).
//! * `inverse_transform_4x4` — 4×4 integer DCT + dequant (§8.5.12).
//! * `inverse_transform_8x8` — 8×8 integer DCT + dequant (§8.5.13).
//!
//! Layout (matches `oxideav-mpeg4video`):
//!
//! * [`scalar`] — reference implementations, always compiled, used as
//!   the oracle for the bit-exactness tests.
//! * [`chunked`] — stable-Rust "manual SIMD" built from fixed-size
//!   `[i32; 8]` chunks that LLVM lowers to AVX2 / NEON / SSE on
//!   release builds. This is the default path on stable.
//! * `portable` — `crate::padrao::simd` paths behind the `nightly` feature flag.
//!
//! Public entry points dispatch at compile time via `cfg`. The chunked
//! and portable implementations must agree with the scalar path
//! bit-exactly (validated by `tests::*_matches_scalar`).

#[allow(unused_imports)]
use crate::prelude::*;
pub mod chunked;
pub mod scalar;

#[cfg(feature = "nightly")]
pub mod portable;

use crate::inter_pred::InterPredResult;

/// §8.4.2.2.1 — luma fractional-sample interpolation. See
/// [`crate::inter_pred::interpolate_luma`] for the parameter contract.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn interpolate_luma(
    src: &[i32],
    src_stride: usize,
    src_width: usize,
    src_height: usize,
    int_x: i32,
    int_y: i32,
    x_frac: u8,
    y_frac: u8,
    w: u32,
    h: u32,
    bit_depth: u32,
    dst: &mut [i32],
    dst_stride: usize,
) -> InterPredResult<()> {
    #[cfg(feature = "nightly")]
    {
        portable::interpolate_luma(
            src, src_stride, src_width, src_height, int_x, int_y, x_frac, y_frac, w, h, bit_depth,
            dst, dst_stride,
        )
    }
    #[cfg(not(feature = "nightly"))]
    {
        chunked::interpolate_luma(
            src, src_stride, src_width, src_height, int_x, int_y, x_frac, y_frac, w, h, bit_depth,
            dst, dst_stride,
        )
    }
}

/// §8.4.2.2.2 — chroma bilinear sample interpolation. See
/// [`crate::inter_pred::interpolate_chroma`] for the parameter contract.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn interpolate_chroma(
    src: &[i32],
    src_stride: usize,
    src_width: usize,
    src_height: usize,
    int_x: i32,
    int_y: i32,
    x_frac: u8,
    y_frac: u8,
    w: u32,
    h: u32,
    bit_depth: u32,
    dst: &mut [i32],
    dst_stride: usize,
) -> InterPredResult<()> {
    #[cfg(feature = "nightly")]
    {
        portable::interpolate_chroma(
            src, src_stride, src_width, src_height, int_x, int_y, x_frac, y_frac, w, h, bit_depth,
            dst, dst_stride,
        )
    }
    #[cfg(not(feature = "nightly"))]
    {
        chunked::interpolate_chroma(
            src, src_stride, src_width, src_height, int_x, int_y, x_frac, y_frac, w, h, bit_depth,
            dst, dst_stride,
        )
    }
}

