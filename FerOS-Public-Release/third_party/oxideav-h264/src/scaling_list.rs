//! §7.3.2.1.1.1 — scaling_list parsing.
//!
//! The `scaling_list(scalingList, sizeOfScalingList, useDefaultScalingMatrixFlag)`
//! syntax structure from §7.3.2.1.1.1 derives entries of a 4×4 (size 16) or
//! 8×8 (size 64) scaling matrix from a series of signed-Exp-Golomb
//! `delta_scale` values, and may signal that the caller should substitute
//! the default matrix from Tables 7-3 / 7-4 instead (semantics in
//! §7.4.2.1.1.1).
//!
//! The algorithm from the spec:
//!
//! ```text
//! lastScale = 8
//! nextScale = 8
//! for( j = 0; j < sizeOfScalingList; j++ ) {
//!     if( nextScale != 0 ) {
//!         delta_scale                                        // se(v)
//!         nextScale = ( lastScale + delta_scale + 256 ) % 256
//!         useDefaultScalingMatrixFlag = ( j == 0 && nextScale == 0 )
//!     }
//!     scalingList[ j ] = ( nextScale == 0 ) ? lastScale : nextScale
//!     lastScale = scalingList[ j ]
//! }
//! ```

#[allow(unused_imports)]
use crate::prelude::*;
use crate::bitstream::{BitError, BitReader};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ScalingListError {
    #[error("bitstream read failed: {0}")]
    Bitstream(#[from] BitError),
    #[error("scaling_list size must be 16 or 64 (got {0})")]
    InvalidSize(u32),
    /// §7.4.2.1.1.1: "The value of `delta_scale` shall be in the range
    /// of −128 to +127, inclusive."
    #[error("delta_scale out of range (got {0}, must be in -128..=127)")]
    DeltaScaleOutOfRange(i32),
}

/// Result of parsing a single `scaling_list()` syntax structure
/// (§7.3.2.1.1.1). When `use_default` is `true` the caller should
/// substitute the default scaling matrix for this list per §7.4.2.1.1.1
/// (Tables 7-3 / 7-4) — the raw `scaling_list` field then holds the
/// values as derived by the pseudo-code, but they should be discarded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalingListResult {
    /// One value per scaling-list entry (length = sizeOfScalingList).
    pub scaling_list: Vec<i32>,
    /// `useDefaultScalingMatrixFlag` — when true, caller substitutes the
    /// default scaling matrix per Tables 7-3 / 7-4.
    pub use_default: bool,
}

/// §7.3.2.1.1.1 — parse one `scaling_list()` structure.
///
/// `size_of_scaling_list` must be 16 (4×4 list) or 64 (8×8 list); any
/// other size is rejected as malformed, per the constraints in
/// §7.4.2.1.1.1.
pub fn parse_scaling_list(
    r: &mut BitReader<'_>,
    size_of_scaling_list: u32,
) -> Result<ScalingListResult, ScalingListError> {
    if size_of_scaling_list != 16 && size_of_scaling_list != 64 {
        return Err(ScalingListError::InvalidSize(size_of_scaling_list));
    }

    // §7.3.2.1.1.1 — direct transcription of the spec pseudo-code.
    let n = size_of_scaling_list as usize;
    let mut scaling_list: Vec<i32> = Vec::with_capacity(n);
    let mut use_default = false;
    let mut last_scale: i32 = 8;
    let mut next_scale: i32 = 8;

    for j in 0..n {
        if next_scale != 0 {
            // §7.4.2.1.1.1: "The value of delta_scale shall be in the
            // range of −128 to +127, inclusive." Enforce the range
            // explicitly — out-of-range values from a malformed stream
            // would overflow the `last_scale + delta_scale + 256`
            // arithmetic below (both operands are i32 and an attacker-
            // controlled `delta_scale` could be near i32::MAX after
            // se(v) decode of an oversized codeNum).
            let delta_scale = r.se()?;
            if !(-128..=127).contains(&delta_scale) {
                return Err(ScalingListError::DeltaScaleOutOfRange(delta_scale));
            }
            next_scale = (last_scale + delta_scale + 256).rem_euclid(256);
            if j == 0 && next_scale == 0 {
                use_default = true;
            }
        }
        let entry = if next_scale == 0 {
            last_scale
        } else {
            next_scale
        };
        scaling_list.push(entry);
        last_scale = entry;
    }

    Ok(ScalingListResult {
        scaling_list,
        use_default,
    })
}

