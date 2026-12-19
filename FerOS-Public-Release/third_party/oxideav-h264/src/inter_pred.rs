//! §8.4.2 — Inter-prediction sample generation.
//!
//! Fractional-sample interpolation (§8.4.2.2) and weighted-sample
//! prediction (§8.4.2.3) per ITU-T Rec. H.264 (08/2024). Pure pixel
//! transforms — reference samples in, predicted block out.
//!
//! Conventions:
//! - Samples are carried as `i32` so that the 6-tap FIR intermediate
//!   values (potentially negative, up to ~21 bits at 8-bit depth) do
//!   not overflow and the final `Clip1` step clamps to
//!   `[0, (1 << bit_depth) - 1]`.
//! - `src_stride` is in samples, row-major.
//! - `dst_stride` must be `>= w`.
//! - Reference-picture edge handling is done per §8.4.2.2.1 eq. 8-239 /
//!   8-240 — coordinates are clipped to `[0, width-1]` / `[0, height-1]`
//!   (edge replication), so the caller does NOT need to pad.

#[allow(unused_imports)]
use crate::prelude::*;
// Spec-driven APIs that mirror §8.4.2 signatures legitimately take
// many parameters (src + stride + width + height + int coords + frac
// coords + block size + bit_depth + dst + stride, per the spec's
// argument lists). Suppress clippy's too_many_arguments here.

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InterPredError {
    #[error("fractional luma component {0} out of range 0..=3")]
    LumaFracOutOfRange(u8),
    #[error("fractional chroma component {0} out of range 0..=7")]
    ChromaFracOutOfRange(u8),
    #[error("block dimensions must be multiples of 4, got {w}x{h}")]
    InvalidBlockSize { w: u32, h: u32 },
    /// §8.4.2 — reference samples are addressed by `Clip3(0, src_w-1, x)`
    /// / `Clip3(0, src_h-1, y)`. With `src_w` or `src_h` equal to zero
    /// the clip range becomes `[0, -1]` (lo > hi) which is undefined per
    /// §5.7 Clip3 and returns `hi == -1`. `-1 as usize == usize::MAX`
    /// then indexes a zero-length source slice. Reject these inputs at
    /// the function entry as a panic-free defence even though the call
    /// sites should already have screened the reference picture.
    #[error("zero-dim reference plane: src_width={src_width}, src_height={src_height}")]
    ZeroDimRef { src_width: usize, src_height: usize },
}

pub type InterPredResult<T> = Result<T, InterPredError>;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// §5 — `Clip3(x, y, z) = min(max(z, x), y)`.
#[inline]
fn clip3(x: i32, y: i32, z: i32) -> i32 {
    z.max(x).min(y)
}

/// §5 — `Clip1Y(x) = Clip3(0, (1 << BitDepthY) - 1, x)`; likewise Clip1C.
#[inline]
fn clip1(x: i32, bit_depth: u32) -> i32 {
    let max_v = (1i32 << bit_depth) - 1;
    clip3(0, max_v, x)
}

/// Fetch a single reference-plane sample with edge replication, per
/// §8.4.2.2.1 eq. 8-239 / 8-240.
#[inline]
fn ref_sample(src: &[i32], src_stride: usize, src_w: usize, src_h: usize, x: i32, y: i32) -> i32 {
    let cx = clip3(0, src_w as i32 - 1, x) as usize;
    let cy = clip3(0, src_h as i32 - 1, y) as usize;
    src[cy * src_stride + cx]
}

/// 6-tap FIR with taps `{1, -5, 20, 20, -5, 1}` applied to six samples
/// `s0..s5` (§8.4.2.2.1 eq. 8-241 / 8-242).
#[inline]
fn tap6(s0: i32, s1: i32, s2: i32, s3: i32, s4: i32, s5: i32) -> i32 {
    s0 - 5 * s1 + 20 * s2 + 20 * s3 - 5 * s4 + s5
}

// ---------------------------------------------------------------------------
// §8.4.2.2.1 — Luma sample interpolation process
// ---------------------------------------------------------------------------

/// Compute the horizontal-half-pel intermediate (`b1`-style) at the
/// integer location (`x`, `y`) by applying the 6-tap FIR horizontally:
/// `E - 5F + 20G + 20H - 5I + J` with E=(x-2,y)..J=(x+3,y).
#[inline]
fn horiz_b1(src: &[i32], src_stride: usize, src_w: usize, src_h: usize, x: i32, y: i32) -> i32 {
    let s0 = ref_sample(src, src_stride, src_w, src_h, x - 2, y);
    let s1 = ref_sample(src, src_stride, src_w, src_h, x - 1, y);
    let s2 = ref_sample(src, src_stride, src_w, src_h, x, y);
    let s3 = ref_sample(src, src_stride, src_w, src_h, x + 1, y);
    let s4 = ref_sample(src, src_stride, src_w, src_h, x + 2, y);
    let s5 = ref_sample(src, src_stride, src_w, src_h, x + 3, y);
    tap6(s0, s1, s2, s3, s4, s5)
}

/// Compute the vertical-half-pel intermediate (`h1`-style) at (`x`,`y`)
/// by applying the 6-tap FIR vertically: `A - 5C + 20G + 20M - 5R + T`
/// with A=(x,y-2)..T=(x,y+3).
#[inline]
fn vert_h1(src: &[i32], src_stride: usize, src_w: usize, src_h: usize, x: i32, y: i32) -> i32 {
    let s0 = ref_sample(src, src_stride, src_w, src_h, x, y - 2);
    let s1 = ref_sample(src, src_stride, src_w, src_h, x, y - 1);
    let s2 = ref_sample(src, src_stride, src_w, src_h, x, y);
    let s3 = ref_sample(src, src_stride, src_w, src_h, x, y + 1);
    let s4 = ref_sample(src, src_stride, src_w, src_h, x, y + 2);
    let s5 = ref_sample(src, src_stride, src_w, src_h, x, y + 3);
    tap6(s0, s1, s2, s3, s4, s5)
}

/// Vertical 6-tap filter applied to a column of horizontally-filtered
/// intermediate values. Used for the "j" center position (§8.4.2.2.1
/// eq. 8-245): `j1 = cc - 5*dd + 20*h1 + 20*m1 - 5*ee + ff` where
/// cc, dd, h1, m1, ee, ff are all horizontal-FIR intermediates at
/// x = (target) and y = (-2..3 relative to target).
#[inline]
fn j1_at(src: &[i32], src_stride: usize, src_w: usize, src_h: usize, x: i32, y: i32) -> i32 {
    // Re-use horiz_b1 at six different y lines.
    let b_m2 = horiz_b1(src, src_stride, src_w, src_h, x, y - 2);
    let b_m1 = horiz_b1(src, src_stride, src_w, src_h, x, y - 1);
    let b_0 = horiz_b1(src, src_stride, src_w, src_h, x, y);
    let b_p1 = horiz_b1(src, src_stride, src_w, src_h, x, y + 1);
    let b_p2 = horiz_b1(src, src_stride, src_w, src_h, x, y + 2);
    let b_p3 = horiz_b1(src, src_stride, src_w, src_h, x, y + 3);
    tap6(b_m2, b_m1, b_0, b_p1, b_p2, b_p3)
}

/// §8.4.2.2.1 — compute `predPartLX_L[xL, yL]` for one output pixel.
/// `ix`/`iy` is the integer sample location (Clip3-handled inside);
/// `(xFrac, yFrac)` selects one of the 16 sub-pel positions per
/// Table 8-12.
fn luma_pred_one(
    src: &[i32],
    src_stride: usize,
    src_w: usize,
    src_h: usize,
    ix: i32,
    iy: i32,
    x_frac: u8,
    y_frac: u8,
    bit_depth: u32,
) -> i32 {
    // Full-pel sample G = reference at (ix, iy).
    #[inline]
    fn g(s: &[i32], st: usize, w: usize, h: usize, x: i32, y: i32) -> i32 {
        ref_sample(s, st, w, h, x, y)
    }

    // Half-pel horizontal sample b at (ix, iy): Clip1Y((b1 + 16) >> 5).
    #[inline]
    fn b_at(s: &[i32], st: usize, w: usize, h: usize, x: i32, y: i32, bd: u32) -> i32 {
        let b1 = horiz_b1(s, st, w, h, x, y);
        clip1((b1 + 16) >> 5, bd)
    }

    // Half-pel vertical sample h at (ix, iy): Clip1Y((h1 + 16) >> 5).
    #[inline]
    fn h_at(s: &[i32], st: usize, w: usize, h: usize, x: i32, y: i32, bd: u32) -> i32 {
        let h1 = vert_h1(s, st, w, h, x, y);
        clip1((h1 + 16) >> 5, bd)
    }

    // Half-pel diagonal sample j at (ix, iy): Clip1Y((j1 + 512) >> 10).
    #[inline]
    fn j_at(s: &[i32], st: usize, w: usize, h: usize, x: i32, y: i32, bd: u32) -> i32 {
        let j1 = j1_at(s, st, w, h, x, y);
        clip1((j1 + 512) >> 10, bd)
    }

    match (x_frac, y_frac) {
        // (0,0) = G
        (0, 0) => g(src, src_stride, src_w, src_h, ix, iy),

        // Table 8-12 column x=0: d, h, n.
        // (0,1) = d = (G + h + 1) >> 1 — eq. 8-252
        (0, 1) => {
            let g = g(src, src_stride, src_w, src_h, ix, iy);
            let h_s = h_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (g + h_s + 1) >> 1
        }
        // (0,2) = h — eq. 8-244
        (0, 2) => h_at(src, src_stride, src_w, src_h, ix, iy, bit_depth),
        // (0,3) = n = (M + h + 1) >> 1 — eq. 8-253, where M=(ix,iy+1).
        (0, 3) => {
            let m = g(src, src_stride, src_w, src_h, ix, iy + 1);
            // h is the half-pel at the SAME integer row (between G above
            // and M below — i.e., centred between G and M). n averages
            // the lower integer with that same h.
            let h_s = h_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (m + h_s + 1) >> 1
        }

        // Column x=1: a, e, i, p.
        // (1,0) = a = (G + b + 1) >> 1 — eq. 8-250
        (1, 0) => {
            let g = g(src, src_stride, src_w, src_h, ix, iy);
            let b_s = b_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (g + b_s + 1) >> 1
        }
        // (1,1) = e = (b + h + 1) >> 1 — eq. 8-258
        (1, 1) => {
            let b_s = b_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            let h_s = h_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (b_s + h_s + 1) >> 1
        }
        // (1,2) = i = (h + j + 1) >> 1 — eq. 8-255
        (1, 2) => {
            let h_s = h_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            let j_s = j_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (h_s + j_s + 1) >> 1
        }
        // (1,3) = p = (h + s + 1) >> 1 — eq. 8-260, where s is the
        // horizontal half-pel at the row below (between M and N).
        (1, 3) => {
            let h_s = h_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            // s lives at (ix, iy+1) as a horizontal-half-pel.
            let s_b1 = horiz_b1(src, src_stride, src_w, src_h, ix, iy + 1);
            let s_s = clip1((s_b1 + 16) >> 5, bit_depth);
            (h_s + s_s + 1) >> 1
        }

        // Column x=2: b, f, j, q.
        // (2,0) = b — eq. 8-243
        (2, 0) => b_at(src, src_stride, src_w, src_h, ix, iy, bit_depth),
        // (2,1) = f = (b + j + 1) >> 1 — eq. 8-254
        (2, 1) => {
            let b_s = b_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            let j_s = j_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (b_s + j_s + 1) >> 1
        }
        // (2,2) = j — eq. 8-247
        (2, 2) => j_at(src, src_stride, src_w, src_h, ix, iy, bit_depth),
        // (2,3) = q = (j + s + 1) >> 1 — eq. 8-257
        (2, 3) => {
            let j_s = j_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            let s_b1 = horiz_b1(src, src_stride, src_w, src_h, ix, iy + 1);
            let s_s = clip1((s_b1 + 16) >> 5, bit_depth);
            (j_s + s_s + 1) >> 1
        }

        // Column x=3: c, g, k, r.
        // (3,0) = c = (H + b + 1) >> 1 — eq. 8-251, H=(ix+1, iy).
        (3, 0) => {
            let h_int = g(src, src_stride, src_w, src_h, ix + 1, iy);
            let b_s = b_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            (h_int + b_s + 1) >> 1
        }
        // (3,1) = g = (b + m + 1) >> 1 — eq. 8-259. m is vertical-half
        // pel at (ix+1, iy).
        (3, 1) => {
            let b_s = b_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            let m_h1 = vert_h1(src, src_stride, src_w, src_h, ix + 1, iy);
            let m_s = clip1((m_h1 + 16) >> 5, bit_depth);
            (b_s + m_s + 1) >> 1
        }
        // (3,2) = k = (j + m + 1) >> 1 — eq. 8-256
        (3, 2) => {
            let j_s = j_at(src, src_stride, src_w, src_h, ix, iy, bit_depth);
            let m_h1 = vert_h1(src, src_stride, src_w, src_h, ix + 1, iy);
            let m_s = clip1((m_h1 + 16) >> 5, bit_depth);
            (j_s + m_s + 1) >> 1
        }
        // (3,3) = r = (m + s + 1) >> 1 — eq. 8-261
        (3, 3) => {
            let m_h1 = vert_h1(src, src_stride, src_w, src_h, ix + 1, iy);
            let m_s = clip1((m_h1 + 16) >> 5, bit_depth);
            let s_b1 = horiz_b1(src, src_stride, src_w, src_h, ix, iy + 1);
            let s_s = clip1((s_b1 + 16) >> 5, bit_depth);
            (m_s + s_s + 1) >> 1
        }

        // Unreachable — validated up front.
        _ => unreachable!(),
    }
}

/// Luma fractional-sample interpolation. Output `dst` is row-major with
/// stride `dst_stride` (must be >= `w`). `src` is the reference plane
/// with stride `src_stride`. `int_x`/`int_y` point at the integer-
/// position sample corresponding to fractional position (0, 0) in the
/// output block. `x_frac`, `y_frac` ∈ 0..=3.
///
/// Samples outside the picture are replicated from the edge per §8.4.2.2.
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
    if x_frac > 3 {
        return Err(InterPredError::LumaFracOutOfRange(x_frac));
    }
    if y_frac > 3 {
        return Err(InterPredError::LumaFracOutOfRange(y_frac));
    }
    if w == 0 || h == 0 || !w.is_multiple_of(4) || !h.is_multiple_of(4) {
        return Err(InterPredError::InvalidBlockSize { w, h });
    }
    if src_width == 0 || src_height == 0 {
        return Err(InterPredError::ZeroDimRef {
            src_width,
            src_height,
        });
    }
    for yl in 0..h as i32 {
        for xl in 0..w as i32 {
            let v = luma_pred_one(
                src,
                src_stride,
                src_width,
                src_height,
                int_x + xl,
                int_y + yl,
                x_frac,
                y_frac,
                bit_depth,
            );
            dst[(yl as usize) * dst_stride + xl as usize] = v;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// §8.4.2.2.2 — Chroma sample interpolation process
// ---------------------------------------------------------------------------

/// §8.4.2.2.3 — chroma fractional-sample interpolation.
/// `x_frac`/`y_frac` ∈ 0..=7 (1/8-pel for ChromaArrayType==1; caller is
/// responsible for deriving the fractional components per §8.4.2.2
/// eq. 8-227 / 8-229 etc.).
///
/// Formula (eq. 8-270):
/// `((8 - xF) * (8 - yF) * A + xF * (8 - yF) * B
///   + (8 - xF) * yF * C + xF * yF * D + 32) >> 6`
///
/// where A,B,C,D are the four surrounding integer chroma samples
/// after edge replication per eq. 8-262 .. 8-269.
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
    _bit_depth: u32,
    dst: &mut [i32],
    dst_stride: usize,
) -> InterPredResult<()> {
    if x_frac > 7 {
        return Err(InterPredError::ChromaFracOutOfRange(x_frac));
    }
    if y_frac > 7 {
        return Err(InterPredError::ChromaFracOutOfRange(y_frac));
    }
    // Chroma bilinear (eq. 8-270) has no inherent size constraint — each
    // output pixel depends on 4 integer neighbours, so any w >= 1 and
    // h >= 1 is legitimate. For 4:2:0 luma partitions down to 4x4, the
    // corresponding chroma block is 2x2; for 4x8 luma we get 2x4; etc.
    if w == 0 || h == 0 {
        return Err(InterPredError::InvalidBlockSize { w, h });
    }
    if src_width == 0 || src_height == 0 {
        return Err(InterPredError::ZeroDimRef {
            src_width,
            src_height,
        });
    }

    let xf = x_frac as i32;
    let yf = y_frac as i32;
    let w8mxf = 8 - xf;
    let w8myf = 8 - yf;

    for yl in 0..h as i32 {
        for xl in 0..w as i32 {
            // Eq. 8-262 .. 8-269 — four integer neighbours.
            let ix = int_x + xl;
            let iy = int_y + yl;
            let sa = ref_sample(src, src_stride, src_width, src_height, ix, iy);
            let sb = ref_sample(src, src_stride, src_width, src_height, ix + 1, iy);
            let sc = ref_sample(src, src_stride, src_width, src_height, ix, iy + 1);
            let sd = ref_sample(src, src_stride, src_width, src_height, ix + 1, iy + 1);

            // Eq. 8-270.
            let v =
                (w8mxf * w8myf * sa + xf * w8myf * sb + w8mxf * yf * sc + xf * yf * sd + 32) >> 6;
            dst[(yl as usize) * dst_stride + xl as usize] = v;
            // Note: chroma bilinear result is already in [0, (1<<BitDepthC)-1]
            // when A..D are — no separate Clip1C is specified.
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// §8.4.2.3 — Weighted sample prediction
// ---------------------------------------------------------------------------

/// Weighted-pred parameters for a single list entry.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub struct WeightedEntry {
    pub weight: i32,
    pub offset: i32,
}

/// Which lists contribute to this prediction.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BiPredMode {
    L0Only,
    L1Only,
    Bipred,
}

/// §8.4.2.3.1 — default weighted prediction.
///
/// - If only one list is available (L0 or L1), passthrough.
/// - If both lists contribute, `(predL0 + predL1 + 1) >> 1`.
///
/// This entry point always takes both buffers and averages them
/// (eq. 8-273). For single-list default behaviour callers can simply
/// copy the list buffer through themselves, or pass the same buffer
/// twice — the caller is typically `weighted_pred_explicit` when the
/// weighted_pred_flag is off.
pub fn weighted_pred_default(
    pred_l0: &[i32],
    pred_l1: &[i32],
    stride: usize,
    w: u32,
    h: u32,
    _bit_depth: u32,
    dst: &mut [i32],
    dst_stride: usize,
) {
    for y in 0..h as usize {
        for x in 0..w as usize {
            let a = pred_l0[y * stride + x];
            let b = pred_l1[y * stride + x];
            // Eq. 8-273.
            dst[y * dst_stride + x] = (a + b + 1) >> 1;
        }
    }
}

/// §8.4.2.3.2 — explicit weighted sample prediction.
///
/// Formulas (eq. 8-274 / 8-275 / 8-276):
///
/// * L0 only, `logWD >= 1`:
///   `Clip1(((predL0 * w0 + 2^(logWD-1)) >> logWD) + o0)`
///   `logWD == 0`:
///   `Clip1(predL0 * w0 + o0)`
/// * L1 only — symmetric.
/// * Bipred:
///   `Clip1(((predL0*w0 + predL1*w1 + 2^logWD) >> (logWD+1))
///           + ((o0 + o1 + 1) >> 1))`
pub fn weighted_pred_explicit(
    pred_l0: Option<&[i32]>,
    pred_l1: Option<&[i32]>,
    stride: usize,
    w: u32,
    h: u32,
    mode: BiPredMode,
    weight_l0: WeightedEntry,
    weight_l1: WeightedEntry,
    log2_wd: u32,
    bit_depth: u32,
    dst: &mut [i32],
    dst_stride: usize,
) {
    match mode {
        BiPredMode::L0Only => {
            let l0 = pred_l0.expect("L0 buffer required in L0Only mode");
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = l0[y * stride + x];
                    let v = if log2_wd >= 1 {
                        // Eq. 8-274, branch logWD>=1.
                        ((p * weight_l0.weight + (1i32 << (log2_wd - 1))) >> log2_wd)
                            + weight_l0.offset
                    } else {
                        // Eq. 8-274, branch logWD==0.
                        p * weight_l0.weight + weight_l0.offset
                    };
                    dst[y * dst_stride + x] = clip1(v, bit_depth);
                }
            }
        }
        BiPredMode::L1Only => {
            let l1 = pred_l1.expect("L1 buffer required in L1Only mode");
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = l1[y * stride + x];
                    // Eq. 8-275.
                    let v = if log2_wd >= 1 {
                        ((p * weight_l1.weight + (1i32 << (log2_wd - 1))) >> log2_wd)
                            + weight_l1.offset
                    } else {
                        p * weight_l1.weight + weight_l1.offset
                    };
                    dst[y * dst_stride + x] = clip1(v, bit_depth);
                }
            }
        }
        BiPredMode::Bipred => {
            let l0 = pred_l0.expect("L0 buffer required in Bipred mode");
            let l1 = pred_l1.expect("L1 buffer required in Bipred mode");
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p0 = l0[y * stride + x];
                    let p1 = l1[y * stride + x];
                    // Eq. 8-276.
                    let sum = p0 * weight_l0.weight + p1 * weight_l1.weight + (1i32 << log2_wd);
                    let v =
                        (sum >> (log2_wd + 1)) + ((weight_l0.offset + weight_l1.offset + 1) >> 1);
                    dst[y * dst_stride + x] = clip1(v, bit_depth);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

