//! §8.5 — Inverse transform and scaling.
//!
//! Pure integer math per ITU-T Rec. H.264 (08/2024). No bitstream, no
//! context. Takes parsed coefficient arrays and a quantiser parameter,
//! produces residual sample arrays for the reconstruction pipeline.
//!
//! Spec coverage:
//!   §8.5.6  — Inverse scanning process for 4x4 transform coefficients.
//!             Exposed separately as [`inverse_scan_4x4_zigzag`] /
//!             [`inverse_scan_4x4_field`].
//!   §8.5.8  — Derivation process for chroma quantization parameters
//!             (QPc via Table 8-15).
//!   §8.5.9  — Derivation process for scaling functions (LevelScale).
//!   §8.5.10 — Scaling + Hadamard for Intra_16x16 luma DC block.
//!   §8.5.11 — Scaling + Hadamard for chroma DC (2x2 for 4:2:0,
//!             2x4 for 4:2:2).
//!   §8.5.12 — Scaling + inverse transform for residual 4x4 blocks.
//!   §8.5.13 — Scaling + inverse transform for residual 8x8 blocks.
//!
//! All equation numbers below are from the 08/2024 edition.

#![allow(dead_code)]

#[allow(unused_imports)]
use crate::prelude::*;
use thiserror::Error;

use crate::pps::Pps;
use crate::sps::{ScalingListEntry, Sps};

// ---------------------------------------------------------------------------
// Errors.
// ---------------------------------------------------------------------------

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TransformError {
    /// qP outside the valid range for the given bit depth.
    /// §8.5.9 — the qP fed to the scaling formulas is qP'Y / qP'C, which
    /// equals (QPY + QpBdOffsetY) or (QPC + QpBdOffsetC), so its valid
    /// range is `0..=51 + QpBdOffset`. For 8-bit coding QpBdOffset is 0
    /// and the range is 0..=51; at 10-bit luma it is 0..=63; at 14-bit
    /// luma 0..=87. The error carries the offending qP for diagnostics.
    #[error("QP out of range (got {0}, must be 0..=51+QpBdOffset for the bit depth)")]
    QpOutOfRange(i32),
    /// bit_depth outside the supported 8..=14 range.
    #[error("bit_depth out of range (got {0}, must be 8..=14)")]
    BitDepthOutOfRange(u32),
}

/// §7.4.2.1.1 Eq. 7-4 / 7-6 — `QpBdOffsetY = 6 * bit_depth_luma_minus8`
/// (the same shape applies to `QpBdOffsetC`). Caller passes
/// `bit_depth_luma_minus8` (or `bit_depth_chroma_minus8`).
#[inline]
pub fn qp_bd_offset(bit_depth_minus8: u32) -> i32 {
    6 * bit_depth_minus8 as i32
}

// ---------------------------------------------------------------------------
// §7.4.5 / Table 8-15 — QPy -> QPc mapping.
// ---------------------------------------------------------------------------

/// §8.5.8 / Table 8-15 — maps qPI (any value) to QPc.
/// For qPI < 30, the mapping is identity; for qPI ∈ `[30,51]` a table
/// lookup is used. Negative qPI values are returned unchanged because
/// the encoder is allowed to take qPI below zero (QpBdOffset range).
/// The caller is expected to have performed any required clipping.
pub fn qp_c_table_lookup(qp_i: i32) -> i32 {
    // Table 8-15 — QPc as a function of qPI, qPI ∈ [30,51].
    // Row index = qPI - 30.
    const QP_C_FROM_QPI_30_51: [i32; 22] = [
        29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
    ];
    if qp_i < 30 {
        qp_i
    } else if qp_i <= 51 {
        QP_C_FROM_QPI_30_51[(qp_i - 30) as usize]
    } else {
        // Out of normal bitstream range — clamp to the 51 entry.
        QP_C_FROM_QPI_30_51[21]
    }
}

/// §8.5.8 — chroma QP derivation (eq. 8-311) for the 8-bit chroma path
/// (QpBdOffsetC = 0). For bit depths > 8 use
/// [`qp_y_to_qp_c_with_bd_offset`] instead, which clamps qPI to the
/// extended `−QpBdOffsetC..=51` range and propagates negative qPI values
/// through the table-lookup unchanged (eq. 8-312 selects QPC = qPI when
/// qPI < 30, including negatives).
///
/// `qp_y` is the luma QP (post-adjustment) and `chroma_qp_index_offset`
/// comes from the PPS (`chroma_qp_index_offset` for Cb,
/// `second_chroma_qp_index_offset` for Cr). Returns QPc ∈ 0..=51.
pub fn qp_y_to_qp_c(qp_y: i32, chroma_qp_index_offset: i32) -> i32 {
    qp_y_to_qp_c_with_bd_offset(qp_y, chroma_qp_index_offset, 0)
}

/// §8.5.8 — chroma QP derivation (eq. 8-311) for arbitrary bit depth.
///
/// Computes `QPC` from `QPY`, `chroma_qp_index_offset` and
/// `qp_bd_offset_c` (= `6 * bit_depth_chroma_minus8`). The intermediate
/// `qPI = Clip3(-QpBdOffsetC, 51, QPY + qPOffset)` ranges in
/// `-QpBdOffsetC..=51`, and qPI < 30 returns QPC = qPI verbatim — so
/// the caller should add `QpBdOffsetC` afterwards to get qP'C for the
/// transform/scaling helpers.
pub fn qp_y_to_qp_c_with_bd_offset(
    qp_y: i32,
    chroma_qp_index_offset: i32,
    qp_bd_offset_c: i32,
) -> i32 {
    // §8.5.8 eq. 8-311: qPI = Clip3(-QpBdOffsetC, 51, QPY + qPOffset).
    let lo = -qp_bd_offset_c;
    let qp_i = (qp_y + chroma_qp_index_offset).clamp(lo, 51);
    qp_c_table_lookup(qp_i)
}

// ---------------------------------------------------------------------------
// §8.5.9 — normAdjust matrices (Tables 8-4, 8-5 transcribed verbatim).
// ---------------------------------------------------------------------------

/// Table 8-4 / Eq. 8-315 — v-matrix for 4x4 normAdjust.
///
/// Rows are indexed by m ∈ 0..=5 (= qP % 6), columns are the three
/// equivalence-class values selected by (i, j) parity per Eq. 8-314.
const NORM_ADJUST_4X4_V: [[i32; 3]; 6] = [
    [10, 16, 13],
    [11, 18, 14],
    [13, 20, 16],
    [14, 23, 18],
    [16, 25, 20],
    [18, 29, 23],
];

/// Table 8-5 / Eq. 8-318 — v-matrix for 8x8 normAdjust.
const NORM_ADJUST_8X8_V: [[i32; 6]; 6] = [
    [20, 18, 32, 19, 25, 24],
    [22, 19, 35, 21, 28, 26],
    [26, 23, 42, 24, 33, 31],
    [28, 25, 45, 26, 35, 33],
    [32, 28, 51, 30, 40, 38],
    [36, 32, 58, 34, 46, 43],
];

/// §8.5.9 / Eq. 8-314 — normAdjust for 4x4 blocks.
///
/// Equivalence class selection:
///   (i%2, j%2) == (0, 0) -> v_{m,0}
///   (i%2, j%2) == (1, 1) -> v_{m,1}
///   otherwise            -> v_{m,2}
#[inline]
fn norm_adjust_4x4(m: usize, i: usize, j: usize) -> i32 {
    let row = &NORM_ADJUST_4X4_V[m];
    match (i & 1, j & 1) {
        (0, 0) => row[0],
        (1, 1) => row[1],
        _ => row[2],
    }
}

/// §8.5.9 / Eq. 8-317 — normAdjust for 8x8 blocks.
///
/// Equivalence class selection (in the order listed in the spec):
///   (i%4, j%4) == (0, 0)                      -> v_{m,0}
///   (i%2, j%2) == (1, 1)                      -> v_{m,1}
///   (i%4, j%4) == (2, 2)                      -> v_{m,2}
///   (i%4, j%2) == (0, 1) or (i%2, j%4) == (1, 0) -> v_{m,3}
///   (i%4, j%4) == (0, 2) or (i%4, j%4) == (2, 0) -> v_{m,4}
///   otherwise                                 -> v_{m,5}
#[inline]
fn norm_adjust_8x8(m: usize, i: usize, j: usize) -> i32 {
    let row = &NORM_ADJUST_8X8_V[m];
    let im4 = i & 3;
    let jm4 = j & 3;
    let im2 = i & 1;
    let jm2 = j & 1;
    if im4 == 0 && jm4 == 0 {
        row[0]
    } else if im2 == 1 && jm2 == 1 {
        row[1]
    } else if im4 == 2 && jm4 == 2 {
        row[2]
    } else if (im4 == 0 && jm2 == 1) || (im2 == 1 && jm4 == 0) {
        row[3]
    } else if (im4 == 0 && jm4 == 2) || (im4 == 2 && jm4 == 0) {
        row[4]
    } else {
        row[5]
    }
}

/// §8.5.9 Eq. 8-313 — LevelScale4x4(m, i, j) = weightScale4x4[i,j] *
/// normAdjust4x4(m, i, j).
#[inline]
fn level_scale_4x4(scaling_list: &[i32; 16], m: usize, i: usize, j: usize) -> i32 {
    scaling_list[i * 4 + j] * norm_adjust_4x4(m, i, j)
}

/// §8.5.9 Eq. 8-316 — LevelScale8x8(m, i, j) = weightScale8x8[i,j] *
/// normAdjust8x8(m, i, j).
#[inline]
fn level_scale_8x8(scaling_list: &[i32; 64], m: usize, i: usize, j: usize) -> i32 {
    scaling_list[i * 8 + j] * norm_adjust_8x8(m, i, j)
}

// ---------------------------------------------------------------------------
// §7.4.2.1.1 Eqs. 7-8 / 7-9 — flat scaling lists (all 16s).
// §7.4.2.1.1.1 Tables 7-3 / 7-4 — default scaling matrices.
// ---------------------------------------------------------------------------

/// §7.4.2.1.1 Eq. 7-8 — `Flat_4x4_16`. All 16s. Used as the inferred
/// sequence-level scaling list when `seq_scaling_matrix_present_flag == 0`
/// (every entry = 16 cancels out the normAdjust/16 factor implicit in
/// the LevelScale derivation → "no scaling").
pub fn default_scaling_list_4x4_flat() -> [i32; 16] {
    FLAT_4X4_16
}

/// §7.4.2.1.1 Eq. 7-9 — `Flat_8x8_16`. All 16s.
pub fn default_scaling_list_8x8_flat() -> [i32; 64] {
    FLAT_8X8_16
}

/// §7.4.2.1.1 Eq. 7-8 — `Flat_4x4_16`.
pub const FLAT_4X4_16: [i32; 16] = [16; 16];

/// §7.4.2.1.1 Eq. 7-9 — `Flat_8x8_16`.
pub const FLAT_8X8_16: [i32; 64] = [16; 64];

/// §7.4.2.1.1.1 Table 7-3 — default Intra 4x4 scaling matrix
/// (`Default_4x4_Intra`). Row-major, scan-order (same ordering as
/// Table 7-3 which lists idx 0..15).
pub const DEFAULT_4X4_INTRA: [i32; 16] = [
    6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42,
];

/// §7.4.2.1.1.1 Table 7-3 — default Inter 4x4 scaling matrix
/// (`Default_4x4_Inter`).
pub const DEFAULT_4X4_INTER: [i32; 16] = [
    10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34,
];

/// §7.4.2.1.1.1 Table 7-4 — default Intra 8x8 scaling matrix
/// (`Default_8x8_Intra`). 64 entries, scan-order as given in Table 7-4.
pub const DEFAULT_8X8_INTRA: [i32; 64] = [
    6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25, 25,
    25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31, 31, 31,
    31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
];

/// §7.4.2.1.1.1 Table 7-4 — default Inter 8x8 scaling matrix
/// (`Default_8x8_Inter`).
pub const DEFAULT_8X8_INTER: [i32; 64] = [
    9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22, 22,
    22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27, 27,
    27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
];

// ---------------------------------------------------------------------------
// §7.4.2.1.1.1 Table 7-2 / fall-back rules A and B — effective scaling
// list selection for a given list index.
// ---------------------------------------------------------------------------
//
// Table 7-2 (transcribed):
//
//   idx  mnemonic            block  pred   comp  rule A                  rule B                      default
//   ---  ------------------  -----  -----  ----  ----------------------  --------------------------  ------------------
//    0   Sl_4x4_Intra_Y       4x4    Intra   Y    default scaling list    sequence-level scaling list  Default_4x4_Intra
//    1   Sl_4x4_Intra_Cb      4x4    Intra   Cb   scaling list for i=0    scaling list for i=0         Default_4x4_Intra
//    2   Sl_4x4_Intra_Cr      4x4    Intra   Cr   scaling list for i=1    scaling list for i=1         Default_4x4_Intra
//    3   Sl_4x4_Inter_Y       4x4    Inter   Y    default scaling list    sequence-level scaling list  Default_4x4_Inter
//    4   Sl_4x4_Inter_Cb      4x4    Inter   Cb   scaling list for i=3    scaling list for i=3         Default_4x4_Inter
//    5   Sl_4x4_Inter_Cr      4x4    Inter   Cr   scaling list for i=4    scaling list for i=4         Default_4x4_Inter
//    6   Sl_8x8_Intra_Y       8x8    Intra   Y    default scaling list    sequence-level scaling list  Default_8x8_Intra
//    7   Sl_8x8_Inter_Y       8x8    Inter   Y    default scaling list    sequence-level scaling list  Default_8x8_Inter
//    8   Sl_8x8_Intra_Cb      8x8    Intra   Cb   scaling list for i=6    scaling list for i=6         Default_8x8_Intra
//    9   Sl_8x8_Inter_Cb      8x8    Inter   Cb   scaling list for i=7    scaling list for i=7         Default_8x8_Inter
//   10   Sl_8x8_Intra_Cr      8x8    Intra   Cr   scaling list for i=8    scaling list for i=8         Default_8x8_Intra
//   11   Sl_8x8_Inter_Cr      8x8    Inter   Cr   scaling list for i=9    scaling list for i=9         Default_8x8_Inter

/// §7.4.2.1.1.1 Table 7-2 — the class-initial default matrix for a
/// given 4x4 scaling-list index (0..=5 covers both 4:2:0/4:2:2 cases
/// `n=8` and 4:4:4 `n=12`).
fn default_4x4_for(idx: usize) -> [i32; 16] {
    // idx 0..=2 are Intra (Y/Cb/Cr), idx 3..=5 are Inter.
    if idx < 3 {
        DEFAULT_4X4_INTRA
    } else {
        DEFAULT_4X4_INTER
    }
}

/// §7.4.2.1.1.1 Table 7-2 — the class-initial default matrix for a
/// given 8x8 scaling-list index. The spec's "12-entry" layout numbers
/// 8x8 lists as i ∈ 6..=11; the `idx` parameter here is 0..=5 where
/// 0 maps to i=6 (Intra_Y), 1 → i=7 (Inter_Y), 2 → i=8 (Intra_Cb),
/// 3 → i=9 (Inter_Cb), 4 → i=10 (Intra_Cr), 5 → i=11 (Inter_Cr).
fn default_8x8_for(idx: usize) -> [i32; 64] {
    // Even `idx` (0, 2, 4) = Intra; odd (1, 3, 5) = Inter.
    if idx & 1 == 0 {
        DEFAULT_8X8_INTRA
    } else {
        DEFAULT_8X8_INTER
    }
}

/// §7.4.2.1.1.1 Table 7-2 — Rule A/B "previous index" chain for 4x4
/// lists. Returns `Some(prev)` when this index inherits from another
/// 4x4 index (i=1→0, i=2→1, i=4→3, i=5→4), `None` for i=0 and i=3 (the
/// class heads).
fn chain_prev_4x4(idx: usize) -> Option<usize> {
    match idx {
        1 => Some(0),
        2 => Some(1),
        4 => Some(3),
        5 => Some(4),
        _ => None, // 0 and 3 are class heads
    }
}

/// §7.4.2.1.1.1 Table 7-2 — Rule A/B "previous index" chain for 8x8
/// lists. Argument `idx` is the 0..=5 position within the 8x8 sub-array
/// (same convention as [`default_8x8_for`]). Returns `Some(prev)` to
/// inherit from a previous 8x8 index, `None` for i=6 / i=7 (class
/// heads, corresponding to local idx 0 / 1).
fn chain_prev_8x8(idx: usize) -> Option<usize> {
    match idx {
        2 => Some(0), // i=8 → i=6
        3 => Some(1), // i=9 → i=7
        4 => Some(2), // i=10 → i=8
        5 => Some(3), // i=11 → i=9
        _ => None,    // 0 (i=6), 1 (i=7) are class heads
    }
}

/// §7.4.2.1.1.1 — derive the sequence-level 4x4 scaling list for index
/// `idx` ∈ 0..=5. The SPS's `seq_scaling_lists` must be `Some` when
/// `seq_scaling_matrix_present_flag == 1`; otherwise the flat list is
/// returned (Eq. 7-8).
fn derive_sps_4x4(idx: usize, sps: &Sps) -> [i32; 16] {
    if !sps.seq_scaling_matrix_present_flag {
        // §7.4.2.1.1 — inferred Flat_4x4_16.
        return FLAT_4X4_16;
    }
    let lists = match sps.seq_scaling_lists.as_ref() {
        Some(l) => l,
        None => return FLAT_4X4_16,
    };
    let entry = lists.entries.get(idx);
    match entry {
        Some(ScalingListEntry::Explicit(vals)) => vec_to_16(vals),
        Some(ScalingListEntry::UseDefault) => default_4x4_for(idx),
        Some(ScalingListEntry::NotPresent) => {
            // Fall-back rule A for the sequence-level list.
            match chain_prev_4x4(idx) {
                Some(prev) => derive_sps_4x4(prev, sps),
                None => default_4x4_for(idx),
            }
        }
        None => FLAT_4X4_16,
    }
}

/// §7.4.2.1.1.1 — derive the sequence-level 8x8 scaling list for 8x8
/// sub-index `idx` ∈ 0..=5 (where 0 maps to spec i=6, 1 → i=7, etc.).
fn derive_sps_8x8(idx: usize, sps: &Sps) -> [i32; 64] {
    if !sps.seq_scaling_matrix_present_flag {
        return FLAT_8X8_16;
    }
    let lists = match sps.seq_scaling_lists.as_ref() {
        Some(l) => l,
        None => return FLAT_8X8_16,
    };
    // The SPS entries vector layout: [0..6) = 4x4 lists; [6..n) = 8x8
    // lists where n ∈ {8, 12}. We want entries[6 + idx].
    let spec_idx = 6 + idx;
    let entry = lists.entries.get(spec_idx);
    match entry {
        Some(ScalingListEntry::Explicit(vals)) => vec_to_64(vals),
        Some(ScalingListEntry::UseDefault) => default_8x8_for(idx),
        Some(ScalingListEntry::NotPresent) => {
            // Fall-back rule A for the sequence-level list.
            match chain_prev_8x8(idx) {
                Some(prev) => derive_sps_8x8(prev, sps),
                None => default_8x8_for(idx),
            }
        }
        None => FLAT_8X8_16,
    }
}

/// §7.4.2.1.1.1 / §7.4.2.2 — effective 4x4 scaling list for a given
/// list index (§7.4.2.1.1.1 Table 7-2 indices 0..=5), following the
/// PPS-over-SPS override and fall-back rules A/B.
///
/// `list_idx`: 0=Intra_Y, 1=Intra_Cb, 2=Intra_Cr, 3=Inter_Y, 4=Inter_Cb,
/// 5=Inter_Cr. Out-of-range indices (≥6 in a non-4:4:4 stream) return
/// `FLAT_4X4_16`.
pub fn select_scaling_list_4x4(list_idx: usize, sps: &Sps, pps: &Pps) -> [i32; 16] {
    if list_idx >= 6 {
        return FLAT_4X4_16;
    }
    // PPS override: when pic_scaling_matrix_present_flag == 1 the
    // picture-level list is derived from the PPS per-index entries
    // with the appropriate fall-back rule set.
    let ext = pps.extension.as_ref();
    let pic_present = ext.is_some_and(|e| e.pic_scaling_matrix_present_flag);
    // §8.5.9 — the derived list is in bitstream scan order; weightScale
    // is its §8.5.6 inverse scan (row-major). Flat lists are invariant.
    let scan_list = if !pic_present {
        // §7.4.2.2: pic_scaling_matrix_present_flag == 0 → picture-level
        // lists equal the sequence-level lists.
        derive_sps_4x4(list_idx, sps)
    } else {
        match ext.and_then(|e| e.pic_scaling_lists.as_ref()) {
            Some(l) => derive_pps_4x4(list_idx, sps, l),
            None => derive_sps_4x4(list_idx, sps),
        }
    };
    weight_scale_4x4_from_scan(&scan_list)
}

/// §7.4.2.1.1.1 / §7.4.2.2 — effective 8x8 scaling list.
///
/// `list_idx` ∈ 0..=5 is the 8x8 sub-index (0=Intra_Y, 1=Inter_Y,
/// 2=Intra_Cb, 3=Inter_Cb, 4=Intra_Cr, 5=Inter_Cr — corresponding to
/// spec-wide indices 6..=11).
pub fn select_scaling_list_8x8(list_idx: usize, sps: &Sps, pps: &Pps) -> [i32; 64] {
    if list_idx >= 6 {
        return FLAT_8X8_16;
    }
    let ext = pps.extension.as_ref();
    let pic_present = ext.is_some_and(|e| e.pic_scaling_matrix_present_flag);
    // §8.5.9 — inverse-scan the derived scan-order list into the
    // row-major weightScale8x8 every consumer indexes.
    let scan_list = if !pic_present {
        derive_sps_8x8(list_idx, sps)
    } else {
        match ext.and_then(|e| e.pic_scaling_lists.as_ref()) {
            Some(l) => derive_pps_8x8(list_idx, sps, l),
            None => derive_sps_8x8(list_idx, sps),
        }
    };
    weight_scale_8x8_from_scan(&scan_list)
}

/// §7.4.2.1.1.1 Table 7-2 — PPS-level derivation for 4x4 list `idx`.
///
/// The PPS entries vector is indexed by i ∈ 0..=5 (the 4x4 slice of
/// the PPS scaling_list loop; the 8x8 slice follows at index 6..).
fn derive_pps_4x4(idx: usize, sps: &Sps, pic: &crate::pps::PicScalingLists) -> [i32; 16] {
    let entry = pic.entries.get(idx);
    match entry {
        Some(ScalingListEntry::Explicit(vals)) => vec_to_16(vals),
        Some(ScalingListEntry::UseDefault) => default_4x4_for(idx),
        Some(ScalingListEntry::NotPresent) => {
            // §7.4.2.2 semantics on pic_scaling_list_present_flag[i]:
            //   seq_scaling_matrix_present_flag == 0 → rule A
            //   otherwise                            → rule B
            if !sps.seq_scaling_matrix_present_flag {
                // Rule A
                match chain_prev_4x4(idx) {
                    Some(prev) => derive_pps_4x4(prev, sps, pic),
                    None => default_4x4_for(idx),
                }
            } else {
                // Rule B — for class heads (i=0, 3) use the
                // sequence-level list; for i=1/2/4/5 inherit from the
                // previous PPS index (same PPS context).
                match chain_prev_4x4(idx) {
                    Some(prev) => derive_pps_4x4(prev, sps, pic),
                    None => derive_sps_4x4(idx, sps),
                }
            }
        }
        None => derive_sps_4x4(idx, sps),
    }
}

/// §7.4.2.1.1.1 Table 7-2 — PPS-level derivation for 8x8 list (sub-idx
/// 0..=5 = spec i=6..=11).
fn derive_pps_8x8(idx: usize, sps: &Sps, pic: &crate::pps::PicScalingLists) -> [i32; 64] {
    let spec_idx = 6 + idx;
    let entry = pic.entries.get(spec_idx);
    match entry {
        Some(ScalingListEntry::Explicit(vals)) => vec_to_64(vals),
        Some(ScalingListEntry::UseDefault) => default_8x8_for(idx),
        Some(ScalingListEntry::NotPresent) => {
            if !sps.seq_scaling_matrix_present_flag {
                // Rule A
                match chain_prev_8x8(idx) {
                    Some(prev) => derive_pps_8x8(prev, sps, pic),
                    None => default_8x8_for(idx),
                }
            } else {
                // Rule B
                match chain_prev_8x8(idx) {
                    Some(prev) => derive_pps_8x8(prev, sps, pic),
                    None => derive_sps_8x8(idx, sps),
                }
            }
        }
        None => derive_sps_8x8(idx, sps),
    }
}

#[inline]
fn vec_to_16(v: &[i32]) -> [i32; 16] {
    let mut out = [0i32; 16];
    let n = v.len().min(16);
    out[..n].copy_from_slice(&v[..n]);
    if n < 16 {
        // Defensive: pad with the last value (shouldn't happen with a
        // valid parse, since scaling_list() always fills exactly n
        // entries). Fall back to flat.
        for slot in out.iter_mut().skip(n) {
            *slot = 16;
        }
    }
    out
}

#[inline]
fn vec_to_64(v: &[i32]) -> [i32; 64] {
    let mut out = [0i32; 64];
    let n = v.len().min(64);
    out[..n].copy_from_slice(&v[..n]);
    if n < 64 {
        for slot in out.iter_mut().skip(n) {
            *slot = 16;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// §8.5.6 — inverse zig-zag scanning for 4x4 transform coefficients.
//
// Table 8-13 row "zig-zag": idx -> c_ij. This utility helps callers that
// receive coefficients already in scan order.
// ---------------------------------------------------------------------------

/// Table 8-13, zig-zag row. `scan[k] = (i, j)` where k is the scan
/// index and (i, j) is the 2-D position in the 4x4 coefficient block.
const ZIGZAG_4X4: [(usize, usize); 16] = [
    (0, 0),
    (0, 1),
    (1, 0),
    (2, 0),
    (1, 1),
    (0, 2),
    (0, 3),
    (1, 2),
    (2, 1),
    (3, 0),
    (3, 1),
    (2, 2),
    (1, 3),
    (2, 3),
    (3, 2),
    (3, 3),
];

/// Table 8-13, field scan row.
const FIELD_4X4: [(usize, usize); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (2, 0),
    (3, 0),
    (1, 1),
    (2, 1),
    (3, 1),
    (0, 2),
    (1, 2),
    (2, 2),
    (3, 2),
    (0, 3),
    (1, 3),
    (2, 3),
    (3, 3),
];

/// §8.5.9 / §8.5.6 — derive `weightScale4x4(i, j)` (row-major) from a
/// scaling list in bitstream scan order (Table 8-13 zig-zag row). The
/// §7.3.2.1.1.1 scaling_list() payload — and the Table 7-3 default
/// matrices — are specified in scan order; every LevelScale consumer
/// indexes `w[i * 4 + j]`, so the inverse scan must run exactly once
/// at effective-list derivation.
pub fn weight_scale_4x4_from_scan(list: &[i32; 16]) -> [i32; 16] {
    inverse_scan_4x4_zigzag(list)
}

/// §8.5.9 — `weightScale8x8(i, j)` (row-major) from a scan-order 8x8
/// scaling list (Table 8-14 zig-zag order, frame coding).
pub fn weight_scale_8x8_from_scan(list: &[i32; 64]) -> [i32; 64] {
    let mut out = [0i32; 64];
    for (k, &raster) in ZIGZAG_8X8_SCAN_TO_RASTER.iter().enumerate() {
        out[raster] = list[k];
    }
    out
}

/// Table 8-14 (8x8 zig-zag, frame): scan position k → row-major index
/// `i * 8 + j`. Same table as the encoder's forward scan.
const ZIGZAG_8X8_SCAN_TO_RASTER: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// §8.5.6 — invert zig-zag scan; transforms a 16-entry scan-order list
/// into a 4x4 row-major coefficient matrix.
pub fn inverse_scan_4x4_zigzag(levels: &[i32; 16]) -> [i32; 16] {
    let mut out = [0i32; 16];
    for (k, &(i, j)) in ZIGZAG_4X4.iter().enumerate() {
        out[i * 4 + j] = levels[k];
    }
    out
}

/// §8.5.6 / §7.3.5.3.3 — invert the zig-zag scan for an AC-only block
/// (Intra_16x16 AC, Chroma AC). Input `levels[0..=14]` holds the
/// coefficient at spec scan positions 1..=15 respectively (startIdx=1).
/// Slot `levels[15]` is ignored. Position (0, 0) of the output matrix
/// (spec scan 0, the DC slot) is set to 0; the caller must overwrite it
/// with the pre-scaled DC value per §8.5.10 / §8.5.11.2.
pub fn inverse_scan_4x4_zigzag_ac(levels: &[i32; 16]) -> [i32; 16] {
    let mut out = [0i32; 16];
    // Spec scan k (k=1..=15) -> ZIGZAG_4X4[k]; input slot k-1 holds level.
    for k in 1..16 {
        let (i, j) = ZIGZAG_4X4[k];
        out[i * 4 + j] = levels[k - 1];
    }
    out
}

/// §8.5.6 — invert the informative field scan for 4x4 blocks.
pub fn inverse_scan_4x4_field(levels: &[i32; 16]) -> [i32; 16] {
    let mut out = [0i32; 16];
    for (k, &(i, j)) in FIELD_4X4.iter().enumerate() {
        out[i * 4 + j] = levels[k];
    }
    out
}

/// §8.5.6 / §7.3.5.3.3 — invert the informative field scan for an AC-only
/// block (Intra_16x16 AC, Chroma AC). Input `levels[0..=14]` holds the
/// coefficient at spec scan positions 1..=15 respectively (startIdx=1).
/// Slot `levels[15]` is ignored. Position (0, 0) of the output matrix
/// (spec scan 0, the DC slot) is set to 0; the caller must overwrite it
/// with the pre-scaled DC value per §8.5.10 / §8.5.11.2.
pub fn inverse_scan_4x4_field_ac(levels: &[i32; 16]) -> [i32; 16] {
    let mut out = [0i32; 16];
    for k in 1..16 {
        let (i, j) = FIELD_4X4[k];
        out[i * 4 + j] = levels[k - 1];
    }
    out
}

// ---------------------------------------------------------------------------
// §8.5.12.1 — scaling for 4x4 residual blocks.
//
// Used internally by [`inverse_transform_4x4`]; exposed for callers that
// need to run scaling and transform as separate steps.
// ---------------------------------------------------------------------------

/// §8.5.12.1 — apply the LevelScale4x4 scaling to a 4x4 coefficient
/// block, producing the `d_ij` array ready for the inverse transform.
///
/// Equations 8-335..8-337. Does not touch c[0,0] for Intra_16x16 or
/// chroma residual blocks (the caller provides the already-scaled DC
/// value via the `is_dc_preserved` flag — true = leave d[0,0] as-is,
/// false = normal scaling).
fn scale_4x4(
    coeffs: &[i32; 16],
    qp: i32,
    scaling_list: &[i32; 16],
    is_dc_preserved: bool,
) -> [i32; 16] {
    // §8.5.9 — qP/6 and qP%6 control the log2 and modular parts of
    // the scaling factor.
    let qp_div = qp / 6;
    let qp_mod = (qp % 6) as usize;

    let mut d = [0i32; 16];
    for i in 0..4 {
        for j in 0..4 {
            let idx = i * 4 + j;
            if is_dc_preserved && i == 0 && j == 0 {
                // Eq. 8-335 — DC path: copy c_00 through unchanged.
                d[0] = coeffs[0];
                continue;
            }
            let ls = level_scale_4x4(scaling_list, qp_mod, i, j);
            let c = coeffs[idx];
            // Use wrapping arithmetic for the §8.5.12 inverse-quant
            // formulas. Spec-conformant streams keep `c` and `ls`
            // small enough that the i32 product is well-defined; only
            // malformed input (which the parsers above try to reject
            // up front) can drive `c * ls` past i32::MAX, and even
            // there the wrap-around just produces nonsense pixels —
            // not a panic. The downstream `Clip3(-2^15, 2^15-1, ...)`
            // in §8.5.13 stages clamps everything back into range
            // before display.
            d[idx] = if qp >= 24 {
                // Eq. 8-336 — no rounding, left shift by (qP/6 - 4).
                let shift = (qp_div - 4) as u32 & 31;
                c.wrapping_mul(ls).wrapping_shl(shift)
            } else {
                // Eq. 8-337 — right shift with rounding.
                let shift = (4 - qp_div) as u32;
                let round = 1i32.wrapping_shl(3 - qp_div as u32);
                (c.wrapping_mul(ls).wrapping_add(round)) >> shift
            };
        }
    }
    d
}

// ---------------------------------------------------------------------------
// §8.5.12.2 — inverse 4x4 integer DCT (the core "bit-exact" transform).
//
// Equations 8-338..8-354.
// ---------------------------------------------------------------------------

/// §8.5.12.2 — 4x4 inverse transform (eq. 8-338..8-354). Takes the
/// scaled coefficient block `d` and returns the residual block `r`.
fn inverse_core_4x4(d: &[i32; 16]) -> [i32; 16] {
    // Row transform (eqs. 8-338..8-345).
    // f[i][j] = row-transformed value at position (i,j).
    let mut f = [0i32; 16];
    for i in 0..4 {
        let d_i0 = d[i * 4];
        let d_i1 = d[i * 4 + 1];
        let d_i2 = d[i * 4 + 2];
        let d_i3 = d[i * 4 + 3];

        // Intermediate e (eqs. 8-338..8-341).
        let e_i0 = d_i0 + d_i2;
        let e_i1 = d_i0 - d_i2;
        let e_i2 = (d_i1 >> 1) - d_i3;
        let e_i3 = d_i1 + (d_i3 >> 1);

        // Butterfly to f (eqs. 8-342..8-345).
        f[i * 4] = e_i0 + e_i3;
        f[i * 4 + 1] = e_i1 + e_i2;
        f[i * 4 + 2] = e_i1 - e_i2;
        f[i * 4 + 3] = e_i0 - e_i3;
    }

    // Column transform (eqs. 8-346..8-353). Produces h_ij.
    let mut h = [0i32; 16];
    for j in 0..4 {
        let f_0j = f[j];
        let f_1j = f[4 + j];
        let f_2j = f[8 + j];
        let f_3j = f[12 + j];

        // Intermediate g (eqs. 8-346..8-349).
        let g_0j = f_0j + f_2j;
        let g_1j = f_0j - f_2j;
        let g_2j = (f_1j >> 1) - f_3j;
        let g_3j = f_1j + (f_3j >> 1);

        // Butterfly to h (eqs. 8-350..8-353).
        h[j] = g_0j + g_3j;
        h[4 + j] = g_1j + g_2j;
        h[8 + j] = g_1j - g_2j;
        h[12 + j] = g_0j - g_3j;
    }

    // §8.5.12.2 eq. 8-354 — final right shift with rounding by 2^5 / 6.
    let mut r = [0i32; 16];
    for k in 0..16 {
        r[k] = (h[k] + 32) >> 6;
    }
    r
}

/// [`inverse_core_4x4`] with the two common sparse cases short-cut: an
/// all-zero block (most blocks of an inter picture) transforms to zero,
/// and a DC-only block to the constant `(d00 + 32) >> 6` — both exactly
/// what eqs. 8-338..8-354 give for such input.
#[inline]
fn inverse_core_4x4_sparse(d: &[i32; 16]) -> [i32; 16] {
    if d[1..].iter().all(|&v| v == 0) {
        return [(d[0] + 32) >> 6; 16];
    }
    inverse_core_4x4(d)
}

// ---------------------------------------------------------------------------
// §8.5.12 — public entry points for 4x4 residual blocks.
// ---------------------------------------------------------------------------

/// §8.5.9 / §8.5.12.1 / §8.5.13.1 — verify that the qP entering the
/// scaling formulas is in `0..=51 + QpBdOffset`. The qP fed in here is
/// qP'Y / qP'C (= QPY + QpBdOffsetY or QPC + QpBdOffsetC, see eq. 7-40
/// and eq. 8-312), so the lower bound is always 0 and the upper bound
/// grows with bit depth (from 51 at 8-bit to 87 at 14-bit). For
/// out-of-spec bit depths (which `check_bit_depth` would reject) the
/// upper bound is computed conservatively by clamping `bit_depth - 8`
/// at 0 so the call still produces a meaningful QP-range check; the
/// caller is expected to invoke `check_bit_depth` separately.
#[inline]
fn check_qp(qp: i32, bit_depth: u32) -> Result<(), TransformError> {
    let bd_minus8 = bit_depth.saturating_sub(8) as i32;
    let qp_bd_offset = 6 * bd_minus8;
    if !(0..=51 + qp_bd_offset).contains(&qp) {
        Err(TransformError::QpOutOfRange(qp))
    } else {
        Ok(())
    }
}

/// The parameter checks every §8.5.12 / §8.5.13 entry point applies
/// before scaling (qP range for the bit depth, supported bit depth).
#[inline]
pub(crate) fn check_transform_params(qp: i32, bit_depth: u32) -> Result<(), TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)
}

#[inline]
fn check_bit_depth(bit_depth: u32) -> Result<(), TransformError> {
    if !(8..=14).contains(&bit_depth) {
        Err(TransformError::BitDepthOutOfRange(bit_depth))
    } else {
        Ok(())
    }
}

/// §8.5.12 — scaling + inverse transform for a single 4x4 residual
/// block. `coeffs` is row-major (`c[i,j]` = `coeffs[i*4+j]`). `scaling_list`
/// is row-major weight_scale values (typically all 16s when scaling
/// matrices are not signalled).
pub fn inverse_transform_4x4(
    coeffs: &[i32; 16],
    qp: i32,
    scaling_list: &[i32; 16],
    bit_depth: u32,
) -> Result<[i32; 16], TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)?;
    // Standard path: c[0,0] participates in scaling (not an Intra_16x16
    // luma DC block / not a chroma DC block).
    let d = scale_4x4(coeffs, qp, scaling_list, false);
    Ok(inverse_core_4x4_sparse(&d))
}

/// §8.5.12 with Intra_16x16 luma AC / chroma AC semantics: `c[0,0]` is a
/// pre-scaled DC value supplied by the caller (from §8.5.10 / §8.5.11)
/// and must not be rescaled here.
pub fn inverse_transform_4x4_dc_preserved(
    coeffs: &[i32; 16],
    qp: i32,
    scaling_list: &[i32; 16],
    bit_depth: u32,
) -> Result<[i32; 16], TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)?;
    let d = scale_4x4(coeffs, qp, scaling_list, true);
    Ok(inverse_core_4x4_sparse(&d))
}

// ---------------------------------------------------------------------------
// §8.5.13 — 8x8 residual blocks: scaling + inverse transform.
// ---------------------------------------------------------------------------

/// §8.5.13.1 — scaling for 8x8 residual blocks (eqs. 8-356, 8-357).
fn scale_8x8(coeffs: &[i32; 64], qp: i32, scaling_list: &[i32; 64]) -> [i32; 64] {
    let qp_div = qp / 6;
    let qp_mod = (qp % 6) as usize;
    let mut d = [0i32; 64];
    for i in 0..8 {
        for j in 0..8 {
            let idx = i * 8 + j;
            let ls = level_scale_8x8(scaling_list, qp_mod, i, j);
            let c = coeffs[idx];
            // Wrapping arithmetic — see §8.5.12 4×4 path for rationale.
            d[idx] = if qp >= 36 {
                // Eq. 8-356.
                let shift = (qp_div - 6) as u32 & 31;
                c.wrapping_mul(ls).wrapping_shl(shift)
            } else {
                // Eq. 8-357.
                let shift = (6 - qp_div) as u32;
                let round = 1i32.wrapping_shl(5 - qp_div as u32);
                (c.wrapping_mul(ls).wrapping_add(round)) >> shift
            };
        }
    }
    d
}

/// §8.5.13.2 — 8x8 inverse transform core (eqs. 8-358..8-406).
fn inverse_core_8x8(d: &[i32; 64]) -> [i32; 64] {
    // Row (horizontal) transform.
    //
    // For each row i: produce g_i[0..8] by sequentially computing
    // e_i[0..8] (eqs. 8-358..8-365), f_i[0..8] (eqs. 8-366..8-373),
    // and g_i[0..8] (eqs. 8-374..8-381).
    let mut g = [0i32; 64];
    for i in 0..8 {
        let base = i * 8;
        let d0 = d[base];
        let d1 = d[base + 1];
        let d2 = d[base + 2];
        let d3 = d[base + 3];
        let d4 = d[base + 4];
        let d5 = d[base + 5];
        let d6 = d[base + 6];
        let d7 = d[base + 7];

        // eqs. 8-358..8-365.
        let e0 = d0 + d4;
        let e1 = -d3 + d5 - d7 - (d7 >> 1);
        let e2 = d0 - d4;
        let e3 = d1 + d7 - d3 - (d3 >> 1);
        let e4 = (d2 >> 1) - d6;
        let e5 = -d1 + d7 + d5 + (d5 >> 1);
        let e6 = d2 + (d6 >> 1);
        let e7 = d3 + d5 + d1 + (d1 >> 1);

        // eqs. 8-366..8-373.
        let f0 = e0 + e6;
        let f1 = e1 + (e7 >> 2);
        let f2 = e2 + e4;
        let f3 = e3 + (e5 >> 2);
        let f4 = e2 - e4;
        let f5 = (e3 >> 2) - e5;
        let f6 = e0 - e6;
        let f7 = e7 - (e1 >> 2);

        // eqs. 8-374..8-381.
        g[base] = f0 + f7;
        g[base + 1] = f2 + f5;
        g[base + 2] = f4 + f3;
        g[base + 3] = f6 + f1;
        g[base + 4] = f6 - f1;
        g[base + 5] = f4 - f3;
        g[base + 6] = f2 - f5;
        g[base + 7] = f0 - f7;
    }

    // Column (vertical) transform.
    //
    // Same 1-D inverse applied to each column. Produces m_ij, eqs.
    // 8-382..8-405.
    let mut m = [0i32; 64];
    for j in 0..8 {
        let g0 = g[j];
        let g1 = g[8 + j];
        let g2 = g[16 + j];
        let g3 = g[24 + j];
        let g4 = g[32 + j];
        let g5 = g[40 + j];
        let g6 = g[48 + j];
        let g7 = g[56 + j];

        // eqs. 8-382..8-389.
        let h0 = g0 + g4;
        let h1 = -g3 + g5 - g7 - (g7 >> 1);
        let h2 = g0 - g4;
        let h3 = g1 + g7 - g3 - (g3 >> 1);
        let h4 = (g2 >> 1) - g6;
        let h5 = -g1 + g7 + g5 + (g5 >> 1);
        let h6 = g2 + (g6 >> 1);
        let h7 = g3 + g5 + g1 + (g1 >> 1);

        // eqs. 8-390..8-397.
        let k0 = h0 + h6;
        let k1 = h1 + (h7 >> 2);
        let k2 = h2 + h4;
        let k3 = h3 + (h5 >> 2);
        let k4 = h2 - h4;
        let k5 = (h3 >> 2) - h5;
        let k6 = h0 - h6;
        let k7 = h7 - (h1 >> 2);

        // eqs. 8-398..8-405.
        m[j] = k0 + k7;
        m[8 + j] = k2 + k5;
        m[16 + j] = k4 + k3;
        m[24 + j] = k6 + k1;
        m[32 + j] = k6 - k1;
        m[40 + j] = k4 - k3;
        m[48 + j] = k2 - k5;
        m[56 + j] = k0 - k7;
    }

    // §8.5.13.2 eq. 8-406 — final right shift with rounding by 2^5 / 6.
    let mut r = [0i32; 64];
    for k in 0..64 {
        r[k] = (m[k] + 32) >> 6;
    }
    r
}

/// §8.5.13 — scaling + inverse transform for a single 8x8 block.
pub fn inverse_transform_8x8(
    coeffs: &[i32; 64],
    qp: i32,
    scaling_list: &[i32; 64],
    bit_depth: u32,
) -> Result<[i32; 64], TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)?;
    let d = scale_8x8(coeffs, qp, scaling_list);
    // An all-zero block transforms to zero (eqs. 8-358..8-406 are linear
    // and the final rounding of zero is zero).
    if d.iter().all(|&v| v == 0) {
        return Ok([0; 64]);
    }
    Ok(inverse_core_8x8(&d))
}

// ---------------------------------------------------------------------------
// §8.5.15 — Intra residual transform-bypass decoding process.
// ---------------------------------------------------------------------------

/// §8.5.15 — intra residual transform-bypass decoding (eqs.
/// 8-411..8-413). Invoked only when TransformBypassModeFlag is 1
/// (§7.4.2.1.1: `qpprime_y_zero_transform_bypass_flag` == 1 and
/// QP′Y == 0), the macroblock prediction mode is Intra_4x4 / Intra_8x8
/// / Intra_16x16, and the applicable prediction mode is vertical or
/// horizontal.
///
/// `r` is the (nW)x(nH) residual array in row-major order
/// (`r[i * n_w + j]` = r_ij); it is modified in place:
/// * `hor_pred_flag == false` (vertical prediction): eq. 8-412 —
///   r_ij = Σ_{k=0..i} f_kj (running sums down each column).
/// * `hor_pred_flag == true` (horizontal prediction): eq. 8-413 —
///   r_ij = Σ_{k=0..j} f_ik (running sums along each row).
///
/// Wrapping adds keep malformed-bitstream coefficient extremes from
/// panicking in debug builds — conformant lossless streams stay well
/// within i32 (each r_ij reconstructs a sample delta), and the caller
/// clips to bit-depth range per eq. 8-299/8-302/8-303/8-308.
pub fn intra_bypass_dpcm(r: &mut [i32], n_w: usize, n_h: usize, hor_pred_flag: bool) {
    debug_assert_eq!(r.len(), n_w * n_h);
    if hor_pred_flag {
        for i in 0..n_h {
            for j in 1..n_w {
                r[i * n_w + j] = r[i * n_w + j].wrapping_add(r[i * n_w + j - 1]);
            }
        }
    } else {
        for i in 1..n_h {
            for j in 0..n_w {
                r[i * n_w + j] = r[i * n_w + j].wrapping_add(r[(i - 1) * n_w + j]);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// §8.5.10 — Intra_16x16 luma DC block: 4x4 Hadamard + scaling.
// ---------------------------------------------------------------------------

/// §8.5.10 — apply the 4x4 Hadamard-like transform (Eq. 8-320) to the
/// 16 DC coefficients of an Intra_16x16 luma macroblock, then scale
/// each output per Eq. 8-321 / 8-322. The returned `dcY` array is
/// arranged row-major and is meant to be plugged back into each 4x4
/// sub-block as its `c[0,0]` entry (see §8.5.2 step 2a).
pub fn inverse_hadamard_luma_dc_16x16(
    dc_coeffs: &[i32; 16],
    qp: i32,
    scaling_list: &[i32; 16],
    bit_depth: u32,
) -> Result<[i32; 16], TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)?;

    // §8.5.10 Eq. 8-320 — f = H * c * H, with
    //     H = [[1, 1, 1, 1],
    //          [1, 1,-1,-1],
    //          [1,-1,-1, 1],
    //          [1,-1, 1,-1]].
    // Being a Hadamard this is self-inverse up to a factor of 4; the
    // factor is absorbed into the scaling step below.
    let c = dc_coeffs;
    let mut t = [0i32; 16]; // t = H * c
    for j in 0..4 {
        // Row 0 of H: [ 1,  1,  1,  1]
        t[j] = c[j] + c[4 + j] + c[8 + j] + c[12 + j];
        // Row 1: [ 1,  1, -1, -1]
        t[4 + j] = c[j] + c[4 + j] - c[8 + j] - c[12 + j];
        // Row 2: [ 1, -1, -1,  1]
        t[8 + j] = c[j] - c[4 + j] - c[8 + j] + c[12 + j];
        // Row 3: [ 1, -1,  1, -1]
        t[12 + j] = c[j] - c[4 + j] + c[8 + j] - c[12 + j];
    }
    let mut f = [0i32; 16]; // f = t * H
    for i in 0..4 {
        let base = i * 4;
        let t0 = t[base];
        let t1 = t[base + 1];
        let t2 = t[base + 2];
        let t3 = t[base + 3];
        // Right-multiplying by H above yields:
        //   f[i][0] = t[i][0]+t[i][1]+t[i][2]+t[i][3]
        //   f[i][1] = t[i][0]+t[i][1]-t[i][2]-t[i][3]
        //   f[i][2] = t[i][0]-t[i][1]-t[i][2]+t[i][3]
        //   f[i][3] = t[i][0]-t[i][1]+t[i][2]-t[i][3]
        f[base] = t0 + t1 + t2 + t3;
        f[base + 1] = t0 + t1 - t2 - t3;
        f[base + 2] = t0 - t1 - t2 + t3;
        f[base + 3] = t0 - t1 + t2 - t3;
    }

    // §8.5.10 — Scale per Eq. 8-321 / 8-322 using LevelScale4x4(qP%6, 0, 0).
    let qp_mod = (qp % 6) as usize;
    let qp_div = qp / 6;
    let ls = level_scale_4x4(scaling_list, qp_mod, 0, 0);

    let mut dc_y = [0i32; 16];
    if qp >= 36 {
        // Eq. 8-321.
        let shift = qp_div - 6;
        for k in 0..16 {
            dc_y[k] = (f[k] * ls) << shift;
        }
    } else {
        // Eq. 8-322.
        let shift = 6 - qp_div;
        let round = 1 << (5 - qp_div);
        for k in 0..16 {
            dc_y[k] = (f[k] * ls + round) >> shift;
        }
    }
    Ok(dc_y)
}

// ---------------------------------------------------------------------------
// §8.5.11 — chroma DC Hadamard + scaling.
// ---------------------------------------------------------------------------

/// §8.5.11.1 + §8.5.11.2 (4:2:0 sub-path) — 2x2 Hadamard on chroma DC,
/// followed by §8.5.11.2 Eq. 8-326 scaling.
///
/// `dc_coeffs` is the 2x2 coefficient array laid out row-major:
///   [c00, c01,
///    c10, c11].
///
/// `scaling_list_dc_entry` is LevelScale4x4(qp_c%6, 0, 0) worth of
/// state — callers must pass `scaling_list[0] * normAdjust4x4(qp%6,0,0)`;
/// the helper below recomputes it from a flat scaling list entry if
/// desired via `level_scale_4x4`.
pub fn inverse_hadamard_chroma_dc_420(
    dc_coeffs: &[i32; 4],
    qp: i32,
    scaling_list: &[i32; 16],
    bit_depth: u32,
) -> Result<[i32; 4], TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)?;

    // §8.5.11.1 Eq. 8-324 — f = H2 * c * H2 with
    //   H2 = [[1, 1],
    //         [1,-1]].
    //
    // Unrolled:
    //   t00 = c00 + c10,  t01 = c01 + c11
    //   t10 = c00 - c10,  t11 = c01 - c11
    //   f00 = t00 + t01,  f01 = t00 - t01
    //   f10 = t10 + t11,  f11 = t10 - t11
    let c00 = dc_coeffs[0];
    let c01 = dc_coeffs[1];
    let c10 = dc_coeffs[2];
    let c11 = dc_coeffs[3];
    // Wrapping adds: malformed CAVLC/CABAC streams can produce
    // residual coefficients near i32::MAX even after the §9.2.2
    // level_prefix cap; the Hadamard combine sums up to four of
    // those before scaling. Wrapping keeps the arithmetic in i32.
    let t00 = c00.wrapping_add(c10);
    let t01 = c01.wrapping_add(c11);
    let t10 = c00.wrapping_sub(c10);
    let t11 = c01.wrapping_sub(c11);
    let f = [
        t00.wrapping_add(t01),
        t00.wrapping_sub(t01),
        t10.wrapping_add(t11),
        t10.wrapping_sub(t11),
    ];

    // §8.5.11.2 Eq. 8-326 — scaling for 4:2:0:
    //   dcC_ij = ( (f_ij * LevelScale4x4(qP%6, 0, 0)) << (qP/6) ) >> 5
    //
    // Note: LevelScale4x4 here uses the 2012+ definition that already
    // includes the weight_scale factor (typically 16). The `>> 5`
    // absorbs the extra 2^4 factor plus one more to recover the
    // equivalent of the 2003 spec's `>> 1`.
    //
    // Wrapping arithmetic mirrors the §8.5.12 fix in commit dc09485:
    // spec-conformant streams keep `f * ls` well within i32, but
    // pathological residual coefficients in malformed input can drive
    // `f` to ~±2^18 (4-Hadamard amplifies ±2^15 by 4× per axis) and
    // then `f * ls` past i32::MAX. Wrap-around produces nonsense
    // pixels that the §8.5.13 Clip3 stage clamps back into bit-depth
    // range — a quiet wrong frame is preferable to a panic.
    let qp_mod = (qp % 6) as usize;
    let qp_div = qp / 6;
    let ls = level_scale_4x4(scaling_list, qp_mod, 0, 0);
    let mut out = [0i32; 4];
    for k in 0..4 {
        out[k] = (f[k].wrapping_mul(ls).wrapping_shl((qp_div as u32) & 31)) >> 5;
    }
    Ok(out)
}

/// §8.5.11.1 + §8.5.11.2 (4:2:2 sub-path) — 2x4 Hadamard (Eq. 8-325)
/// followed by Eq. 8-327..8-329 scaling (qPDC = qP + 3).
///
/// The input `dc_coeffs` is the raw `ChromaDCLevel[iCbCr][0..=7]` as
/// parsed from the bitstream (scan-order). This function applies the
/// §8.5.4 Eq. 8-305 inverse-raster scan internally to build the 4x2
/// coefficient matrix `c` (rows 0..=3, cols 0..=1), so callers should
/// pass the coefficient list verbatim — NOT a pre-scanned matrix.
///
/// The returned array is laid out as row-major (4 rows × 2 cols):
///   [`dcC[0,0]`, `dcC[0,1]`,
///    `dcC[1,0]`, `dcC[1,1]`,
///    `dcC[2,0]`, `dcC[2,1]`,
///    `dcC[3,0]`, `dcC[3,1]`].
pub fn inverse_hadamard_chroma_dc_422(
    dc_coeffs: &[i32; 8],
    qp: i32,
    scaling_list: &[i32; 16],
    bit_depth: u32,
) -> Result<[i32; 8], TransformError> {
    check_qp(qp, bit_depth)?;
    check_bit_depth(bit_depth)?;

    // §8.5.4 Eq. 8-305 — inverse raster scan of ChromaDCLevel into the
    // 4x2 array c. Note the non-trivial mapping:
    //   c[0,0]=L[0], c[0,1]=L[2]
    //   c[1,0]=L[1], c[1,1]=L[5]
    //   c[2,0]=L[3], c[2,1]=L[6]
    //   c[3,0]=L[4], c[3,1]=L[7]
    let c00 = dc_coeffs[0];
    let c01 = dc_coeffs[2];
    let c10 = dc_coeffs[1];
    let c11 = dc_coeffs[5];
    let c20 = dc_coeffs[3];
    let c21 = dc_coeffs[6];
    let c30 = dc_coeffs[4];
    let c31 = dc_coeffs[7];

    // §8.5.11.1 Eq. 8-325: f = Hv * c * Hh, where
    //   Hv = [[1,  1,  1,  1],
    //         [1,  1, -1, -1],
    //         [1, -1, -1,  1],
    //         [1, -1,  1, -1]]  (4x4 Hadamard, acts on the 4-row side)
    //   Hh = [[1,  1],
    //         [1, -1]]           (2x2 on the 2-column side)
    //
    // Apply Hv to the left (combines rows). Wrapping arithmetic per
    // the same rationale as inverse_hadamard_chroma_dc_420 above:
    // malformed bitstreams can carry residual coefficients near
    // i32::MAX, and the 4-element Hadamard combine sums could
    // otherwise overflow before reaching the wrapping multiply.
    let t00 = c00.wrapping_add(c10).wrapping_add(c20).wrapping_add(c30);
    let t01 = c01.wrapping_add(c11).wrapping_add(c21).wrapping_add(c31);
    let t10 = c00.wrapping_add(c10).wrapping_sub(c20).wrapping_sub(c30);
    let t11 = c01.wrapping_add(c11).wrapping_sub(c21).wrapping_sub(c31);
    let t20 = c00.wrapping_sub(c10).wrapping_sub(c20).wrapping_add(c30);
    let t21 = c01.wrapping_sub(c11).wrapping_sub(c21).wrapping_add(c31);
    let t30 = c00.wrapping_sub(c10).wrapping_add(c20).wrapping_sub(c30);
    let t31 = c01.wrapping_sub(c11).wrapping_add(c21).wrapping_sub(c31);
    // Apply Hh to the right (combines columns).
    let f = [
        t00.wrapping_add(t01),
        t00.wrapping_sub(t01),
        t10.wrapping_add(t11),
        t10.wrapping_sub(t11),
        t20.wrapping_add(t21),
        t20.wrapping_sub(t21),
        t30.wrapping_add(t31),
        t30.wrapping_sub(t31),
    ];

    // §8.5.11.2 — scaling path with qPDC = qP + 3 (Eq. 8-327).
    //
    // Wrapping arithmetic mirrors the §8.5.12 fix in commit dc09485:
    // spec-conformant streams keep `f * ls` well within i32, but
    // malformed input can drive `f` (8-element 4×2 Hadamard
    // amplification of ±2^15 residuals) past 2^18 and the product
    // past i32::MAX. Wrap-around lets §8.5.13's downstream Clip3
    // clamp the bogus values back into bit-depth range instead of
    // panicking. The shift amount is masked to fit in u32 (qp/6 - 6
    // stays in 0..=8 for qp ≤ 87 — the 14-bit max — but the mask
    // documents the bound and silences shl-overflow worries).
    let qp_dc = qp + 3;
    let mut out = [0i32; 8];
    if qp_dc >= 36 {
        // Eq. 8-328 — both the LevelScale row and the shift use qPDC:
        //   dcCij = ( fij * LevelScale4x4(qPDC % 6, 0, 0) ) << (qPDC/6 - 6)
        // (the qPDC >= 36 gate guarantees qPDC/6 - 6 >= 0). Round-410
        // fix: this was mis-transcribed as qP%6 / qP/6-6, which is
        // non-monotone across the 8-329→8-328 boundary and yields a
        // NEGATIVE shift for qP in 33..=35 — and every >8-bit 4:2:2
        // stream (QpBdOffsetC pushes qP past 36) dequantised its
        // chroma DC at the wrong scale. Verified against the ISO/IEC
        // 14496-10:2012 rendering of eq. 8-328, where the qPDC
        // subscripts are unambiguous.
        let qp_dc_mod = (qp_dc % 6) as usize;
        let ls = level_scale_4x4(scaling_list, qp_dc_mod, 0, 0);
        let shift = ((qp_dc / 6) - 6) as u32 & 31;
        for k in 0..8 {
            out[k] = f[k].wrapping_mul(ls).wrapping_shl(shift);
        }
    } else {
        // Eq. 8-329 — shift and mod both use qPDC.
        //   dcCij = ( fij * LevelScale4x4(qPDC % 6, 0, 0)
        //              + 2^(5 - qPDC/6) ) >> (6 - qPDC/6)
        let qp_dc_mod = (qp_dc % 6) as usize;
        let qp_dc_div = qp_dc / 6;
        let ls = level_scale_4x4(scaling_list, qp_dc_mod, 0, 0);
        let shift = 6 - qp_dc_div;
        let round = 1i32.wrapping_shl((5 - qp_dc_div) as u32);
        for k in 0..8 {
            out[k] = f[k].wrapping_mul(ls).wrapping_add(round) >> shift;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

