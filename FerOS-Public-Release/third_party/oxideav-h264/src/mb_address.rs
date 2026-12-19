//! §8.2.2 + §8.2.3 — FMO macroblock address derivation.
//!
//! Spec-driven implementation per ITU-T Rec. H.264 (08/2024). Covers:
//!
//! * §8.2.2 — `MapUnitToSliceGroupMap` derivation for all 7
//!   `slice_group_map_type` values (0..=6).
//! * §8.2.2.8 — conversion from the map-unit map to the macroblock
//!   map, handling frame-only / MBAFF / non-MBAFF-interlaced cases.
//! * §8.2.3 `NextMbAddress` — scan-order walk within a slice group.
//!
//! No external decoder source was consulted; only the ITU-T spec PDF.

#![allow(dead_code)]

#[allow(unused_imports)]
use crate::prelude::*;
use crate::pps::{Pps, SliceGroupMap};

/// §8.2.2 — errors surfaced while deriving the FMO maps.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FmoError {
    /// §7.3.3 — `slice_group_change_cycle` is required for map types
    /// 3/4/5 but was not supplied.
    #[error("slice_group_change_cycle not supplied but slice_group_map_type is {0}")]
    MissingChangeCycle(u32),
    /// §7.4.2.1.1 eq. (7-17) — `PicSizeInMapUnits == 0` would make the
    /// derivation ill-defined.
    #[error("PicSizeInMapUnits is 0 (degenerate stream)")]
    EmptyPicture,
    /// §7.4.2.2 — `slice_group_id[i]` array length mismatches
    /// `pic_size_in_map_units_minus1 + 1` vs. `PicSizeInMapUnits`
    /// derived from the SPS.
    #[error("explicit slice_group_id length {got} != PicSizeInMapUnits {expected}")]
    ExplicitMapSizeMismatch { got: usize, expected: u32 },
    /// §8.2.2.3 — a foreground rectangle index exceeds
    /// `PicSizeInMapUnits`.
    #[error("foreground rectangle corner {0} out of range for PicSizeInMapUnits {1}")]
    ForegroundOutOfRange(u32, u32),
    /// Eq. (8-17) — a zero-length run would loop forever.
    #[error("interleaved run_length_minus1 array is empty")]
    EmptyRunLengths,
}

/// §8.2.2 — derive `MapUnitToSliceGroupMap[ 0..PicSizeInMapUnits-1 ]`.
///
/// `pic_size_in_map_units` is the §7.4.2.1.1 (7-17) product
/// `PicWidthInMbs * PicHeightInMapUnits`.
/// `slice_group_change_cycle` comes from the slice header (§7.3.3);
/// it is only consulted for map types 3/4/5. For the other types the
/// caller can pass 0.
///
/// `_mbaff_frame_flag` is not consulted here — §8.2.2 is purely a
/// map-unit derivation — but is accepted for symmetry with
/// [`mb_to_slice_group_map`].
pub fn map_unit_to_slice_group_map(
    pps: &Pps,
    pic_size_in_map_units: u32,
    pic_width_in_mbs: u32,
    slice_group_change_cycle: u32,
    _mbaff_frame_flag: bool,
) -> Result<Vec<u32>, FmoError> {
    if pic_size_in_map_units == 0 {
        return Err(FmoError::EmptyPicture);
    }
    let n = pic_size_in_map_units as usize;
    let num_slice_groups_minus1 = pps.num_slice_groups_minus1;

    // §8.2.2 eq. (8-15) — single slice group.
    if num_slice_groups_minus1 == 0 {
        return Ok(vec![0u32; n]);
    }
    let num_slice_groups = num_slice_groups_minus1 + 1;

    // The PPS must carry a SliceGroupMap in this branch; if missing,
    // fall back to all-zero (defensive).
    let Some(map) = pps.slice_group_map.as_ref() else {
        return Ok(vec![0u32; n]);
    };

    let mut out = vec![0u32; n];

    match map {
        // §8.2.2.1 — interleaved slice group map type (type 0).
        SliceGroupMap::Interleaved { run_length_minus1 } => {
            // eq. (8-17):
            //   i = 0
            //   do
            //     for( iGroup = 0; iGroup <= num_slice_groups_minus1 &&
            //                      i < PicSizeInMapUnits;
            //          i += run_length_minus1[iGroup++] + 1 )
            //       for( j = 0; j <= run_length_minus1[iGroup] &&
            //                   i + j < PicSizeInMapUnits; j++ )
            //         mapUnitToSliceGroupMap[i + j] = iGroup
            //   while( i < PicSizeInMapUnits )
            if run_length_minus1.is_empty() {
                return Err(FmoError::EmptyRunLengths);
            }
            let mut i: usize = 0;
            loop {
                let mut i_group: u32 = 0;
                while i_group <= num_slice_groups_minus1 && i < n {
                    let rl = run_length_minus1[i_group as usize] as usize;
                    let mut j: usize = 0;
                    while j <= rl && i + j < n {
                        out[i + j] = i_group;
                        j += 1;
                    }
                    i += rl + 1;
                    i_group += 1;
                }
                if i >= n {
                    break;
                }
            }
        }

        // §8.2.2.2 — dispersed slice group map type (type 1).
        SliceGroupMap::Dispersed => {
            // eq. (8-18):
            //   for( i = 0; i < PicSizeInMapUnits; i++ )
            //     mapUnitToSliceGroupMap[i] =
            //        ( ( i % PicWidthInMbs ) +
            //          ( ( ( i / PicWidthInMbs ) *
            //              ( num_slice_groups_minus1 + 1 ) ) / 2 ) )
            //        % ( num_slice_groups_minus1 + 1 )
            #[allow(clippy::needless_range_loop)] // spec §8.2.2.2 eq. (8-18)
            for i in 0..n {
                let i_u = i as u32;
                let x = i_u % pic_width_in_mbs;
                let y = i_u / pic_width_in_mbs;
                out[i] = (x + (y * num_slice_groups) / 2) % num_slice_groups;
            }
        }

        // §8.2.2.3 — foreground with left-over (type 2).
        SliceGroupMap::Foreground {
            top_left,
            bottom_right,
        } => {
            // eq. (8-19). Initialise every map unit to num_slice_groups_minus1,
            // then paint foreground rectangles in decreasing iGroup order.
            for slot in out.iter_mut().take(n) {
                *slot = num_slice_groups_minus1;
            }
            // iGroup goes from num_slice_groups_minus1 - 1 down to 0.
            // num_slice_groups_minus1 >= 1 here because we early-returned
            // when it was 0.
            for i_group in (0..num_slice_groups_minus1).rev() {
                let idx = i_group as usize;
                let tl = top_left[idx];
                let br = bottom_right[idx];
                if tl >= pic_size_in_map_units || br >= pic_size_in_map_units {
                    // Out-of-range corner — spec forbids it, but we surface
                    // rather than panic.
                    return Err(FmoError::ForegroundOutOfRange(
                        tl.max(br),
                        pic_size_in_map_units,
                    ));
                }
                let y_top_left = tl / pic_width_in_mbs;
                let x_top_left = tl % pic_width_in_mbs;
                let y_bottom_right = br / pic_width_in_mbs;
                let x_bottom_right = br % pic_width_in_mbs;
                let mut y = y_top_left;
                while y <= y_bottom_right {
                    let mut x = x_top_left;
                    while x <= x_bottom_right {
                        let idx = (y * pic_width_in_mbs + x) as usize;
                        if idx < n {
                            out[idx] = i_group;
                        }
                        x += 1;
                    }
                    y += 1;
                }
            }
        }

        // §8.2.2.4/5/6 — changing slice group map types (3/4/5).
        SliceGroupMap::Changing {
            slice_group_map_type,
            change_direction_flag,
            change_rate_minus1,
        } => {
            // MapUnitsInSliceGroup0 = Min( slice_group_change_rate *
            //   slice_group_change_cycle, PicSizeInMapUnits ) — per §7.4.3
            // (semantics of slice_group_change_cycle).
            let slice_group_change_rate = change_rate_minus1 + 1;
            let mapunits_in_slice_group0 = (slice_group_change_rate as u64)
                .saturating_mul(slice_group_change_cycle as u64)
                .min(pic_size_in_map_units as u64)
                as u32;

            match *slice_group_map_type {
                3 => {
                    // §8.2.2.4 box-out — eq. (8-20). num_slice_groups_minus1
                    // is required to be 1 for types 3/4/5.
                    let dir = *change_direction_flag as i32; // 0 or 1
                    // Initialise: mapUnitToSliceGroupMap[i] = 1 for all i.
                    for slot in out.iter_mut().take(n) {
                        *slot = 1;
                    }
                    let pic_width = pic_width_in_mbs as i32;
                    let pic_height = (pic_size_in_map_units / pic_width_in_mbs) as i32;
                    let mut x: i32 = (pic_width - dir) / 2;
                    let mut y: i32 = (pic_height - dir) / 2;
                    let mut left_bound: i32 = x;
                    let mut top_bound: i32 = y;
                    let mut right_bound: i32 = x;
                    let mut bottom_bound: i32 = y;
                    let mut x_dir: i32 = dir - 1;
                    let mut y_dir: i32 = dir;

                    let mapunits_in_g0 = mapunits_in_slice_group0 as usize;
                    let mut k: usize = 0;
                    while k < mapunits_in_g0 {
                        let lin = (y * pic_width + x) as usize;
                        let map_unit_vacant = if lin < n { out[lin] == 1 } else { false };
                        if map_unit_vacant && lin < n {
                            out[lin] = 0;
                        }
                        if x_dir == -1 && x == left_bound {
                            left_bound = (left_bound - 1).max(0);
                            x = left_bound;
                            x_dir = 0;
                            y_dir = 2 * dir - 1;
                        } else if x_dir == 1 && x == right_bound {
                            right_bound = (right_bound + 1).min(pic_width - 1);
                            x = right_bound;
                            x_dir = 0;
                            y_dir = 1 - 2 * dir;
                        } else if y_dir == -1 && y == top_bound {
                            top_bound = (top_bound - 1).max(0);
                            y = top_bound;
                            x_dir = 1 - 2 * dir;
                            y_dir = 0;
                        } else if y_dir == 1 && y == bottom_bound {
                            bottom_bound = (bottom_bound + 1).min(pic_height - 1);
                            y = bottom_bound;
                            x_dir = 2 * dir - 1;
                            y_dir = 0;
                        } else {
                            x += x_dir;
                            y += y_dir;
                        }
                        k += 1;
                    }
                }
                4 => {
                    // §8.2.2.5 raster scan — eq. (8-21).
                    // sizeOfUpperLeftGroup — eq. (8-14):
                    //   slice_group_change_direction_flag
                    //     ? PicSizeInMapUnits - MapUnitsInSliceGroup0
                    //     : MapUnitsInSliceGroup0
                    let size_of_upper_left = if *change_direction_flag {
                        pic_size_in_map_units - mapunits_in_slice_group0
                    } else {
                        mapunits_in_slice_group0
                    };
                    let dir = *change_direction_flag as u32;
                    for (i, slot) in out.iter_mut().enumerate().take(n) {
                        *slot = if (i as u32) < size_of_upper_left {
                            dir
                        } else {
                            1 - dir
                        };
                    }
                }
                5 => {
                    // §8.2.2.6 wipe — eq. (8-22).
                    let size_of_upper_left = if *change_direction_flag {
                        pic_size_in_map_units - mapunits_in_slice_group0
                    } else {
                        mapunits_in_slice_group0
                    };
                    let dir = *change_direction_flag as u32;
                    let pic_height = pic_size_in_map_units / pic_width_in_mbs;
                    let mut k: u32 = 0;
                    for j in 0..pic_width_in_mbs {
                        for i in 0..pic_height {
                            let lin = (i * pic_width_in_mbs + j) as usize;
                            if lin < n {
                                out[lin] = if k < size_of_upper_left { dir } else { 1 - dir };
                            }
                            k += 1;
                        }
                    }
                }
                other => {
                    // Shouldn't happen — PPS parse already rejects > 6
                    // and SliceGroupMap::Changing only carries 3/4/5.
                    return Err(FmoError::MissingChangeCycle(other));
                }
            }
        }

        // §8.2.2.7 — explicit map (type 6). Eq. (8-23).
        SliceGroupMap::Explicit {
            pic_size_in_map_units_minus1,
            slice_group_id,
        } => {
            let expected = *pic_size_in_map_units_minus1 + 1;
            if slice_group_id.len() != expected as usize {
                return Err(FmoError::ExplicitMapSizeMismatch {
                    got: slice_group_id.len(),
                    expected,
                });
            }
            // Honour the PPS-declared length: copy up to min(n, expected).
            // Note: the bitstream's pic_size_in_map_units_minus1 must
            // match the one derived from the SPS; if they differ we still
            // copy what we have and pad with 0 rather than panic.
            let take = n.min(slice_group_id.len());
            out[..take].copy_from_slice(&slice_group_id[..take]);
        }
    }

    Ok(out)
}

/// §8.2.2.8 — derive `MbToSliceGroupMap` from the map-unit map.
///
/// Per the spec:
/// * If `frame_mbs_only_flag == 1` or `field_pic_flag == 1` → eq. (8-24):
///   passthrough, `MbToSliceGroupMap[i] = mapUnitToSliceGroupMap[i]`.
/// * Else if `MbaffFrameFlag == 1` → eq. (8-25):
///   `MbToSliceGroupMap[i] = mapUnitToSliceGroupMap[i / 2]`.
/// * Else (non-MBAFF interlaced frame, i.e. `frame_mbs_only_flag == 0
///   && mb_adaptive_frame_field_flag == 0 && field_pic_flag == 0`) → eq. (8-26):
///   `MbToSliceGroupMap[i] = mapUnitToSliceGroupMap[
///      (i / (2*PicWidthInMbs)) * PicWidthInMbs + (i % PicWidthInMbs) ]`.
///
/// Returned vector length is `PicSizeInMbs` — which equals
/// `PicWidthInMbs * FrameHeightInMbs` for frame-coded pictures, or
/// `PicWidthInMbs * PicHeightInMapUnits` for field-coded pictures.
/// Callers supply the MB count directly via the output-length inference:
/// the frame-only case yields `map_unit_map.len()` entries; the MBAFF
/// case doubles it; the non-MBAFF interlaced case doubles it as well.
pub fn mb_to_slice_group_map(
    map_unit_map: &[u32],
    frame_mbs_only_flag: bool,
    mbaff_frame_flag: bool,
    field_pic_flag: bool,
    pic_width_in_mbs: u32,
) -> Vec<u32> {
    // §8.2.2.8 passthrough case — eq. (8-24).
    if frame_mbs_only_flag || field_pic_flag {
        return map_unit_map.to_vec();
    }

    let n_map_units = map_unit_map.len();
    let pic_size_in_mbs = n_map_units * 2; // interlaced frame

    if mbaff_frame_flag {
        // §8.2.2.8 eq. (8-25): i / 2.
        let mut out = vec![0u32; pic_size_in_mbs];
        for (i, slot) in out.iter_mut().enumerate() {
            let mu = i / 2;
            if mu < n_map_units {
                *slot = map_unit_map[mu];
            }
        }
        out
    } else {
        // §8.2.2.8 eq. (8-26): non-MBAFF interlaced frame.
        // mapUnitToSliceGroupMap[ (i / (2 * PicWidthInMbs)) * PicWidthInMbs
        //                         + (i % PicWidthInMbs) ]
        let w = pic_width_in_mbs as usize;
        let two_w = 2 * w;
        let mut out = vec![0u32; pic_size_in_mbs];
        for (i, slot) in out.iter_mut().enumerate() {
            let mu = (i / two_w) * w + (i % w);
            if mu < n_map_units {
                *slot = map_unit_map[mu];
            }
        }
        out
    }
}

/// §8.2.3 eq. (8-16) — `NextMbAddress( n )`.
///
/// Walk MB addresses in scan order starting at `current_mb_addr + 1`
/// and return the first address whose slice group matches `slice_group`.
/// Returns `pic_size_in_mbs` as a "no more MBs in this slice group"
/// sentinel.
///
/// The canonical spec form compares against
/// `MbToSliceGroupMap[ n ]` directly; we accept the slice group
/// explicitly so callers already know which group they're walking.
pub fn next_mb_address(
    current_mb_addr: u32,
    mb_to_slice_group_map: &[u32],
    slice_group: u32,
    pic_size_in_mbs: u32,
) -> u32 {
    // eq. (8-16):
    //   i = n + 1
    //   while( i < PicSizeInMbs && MbToSliceGroupMap[i] != MbToSliceGroupMap[n] )
    //     i++
    //   nextMbAddress = i
    let mut i = current_mb_addr.saturating_add(1);
    let len = mb_to_slice_group_map.len() as u32;
    let end = pic_size_in_mbs.min(len);
    while i < end && mb_to_slice_group_map[i as usize] != slice_group {
        i += 1;
    }
    i
}

// =========================================================================
// §6.4.1 / §6.4.10 / §6.4.11.1 — MBAFF addressing helpers
// =========================================================================
//
// When MbaffFrameFlag == 1 (§7.4.2.1.1 — i.e. `mb_adaptive_frame_field_flag`
// in the SPS is 1 and the slice header's `field_pic_flag` is 0) macroblocks
// are arranged in vertical pairs. Given CurrMbAddr:
//   * currMbFrameFlag   = !mb_field_decoding_flag  (frame-coded MB when true)
//   * mbIsTopMbFlag     = (CurrMbAddr % 2 == 0)    (top MB of its pair)
//   * pairIdx           = CurrMbAddr / 2           (pair raster index)
// The pair origin in the frame is `(xO, yO)` from §6.4.1 eqs. (6-5)/(6-6):
//   xO = (pairIdx % PicWidthInMbs) * 16
//   yO = (pairIdx / PicWidthInMbs) * 32
// Within the pair (§6.4.1 eqs. 6-7..6-10):
//   * Frame MB: x = xO, y = yO + (CurrMbAddr % 2) * 16.
//   * Field MB: x = xO, y = yO + (CurrMbAddr % 2). (Field MB samples are
//     then placed every 2 rows starting from this y — i.e. interleaved
//     with the pair partner.)
//
// §6.4.10 specifies the neighbour pair addresses (A/B/C/D) relative to
// the top MB of the current pair; these are used downstream by §6.4.11.1
// to derive the per-MB neighbour addresses accounting for the
// current+neighbour `mb_field_decoding_flag` combination.

/// Round-453 — the §8.2.2 `MbToSliceGroupMap` for one slice, or
/// `None` when the PPS has a single slice group (raster order).
/// `slice_group_change_cycle` comes from the slice header (map types
/// 3..=5).
pub fn slice_mb_to_slice_group_map(
    sps: &crate::sps::Sps,
    pps: &Pps,
    slice_header: &crate::slice_header::SliceHeader,
) -> Option<Vec<u32>> {
    if pps.num_slice_groups_minus1 == 0 {
        return None;
    }
    let pic_width_in_mbs = sps.pic_width_in_mbs();
    let pic_size_in_map_units = pic_width_in_mbs * sps.pic_height_in_map_units();
    let mbaff_frame_flag = sps.mb_adaptive_frame_field_flag && !slice_header.field_pic_flag;
    let units = map_unit_to_slice_group_map(
        pps,
        pic_size_in_map_units,
        pic_width_in_mbs,
        slice_header.slice_group_change_cycle,
        mbaff_frame_flag,
    )
    .ok()?;
    Some(mb_to_slice_group_map(
        &units,
        sps.frame_mbs_only_flag,
        mbaff_frame_flag,
        slice_header.field_pic_flag,
        pic_width_in_mbs,
    ))
}

/// Round-453 — §7.3.4 `NextMbAddress(CurrMbAddr)`: raster successor
/// without FMO, else the next macroblock of the same slice group
/// (eq. 8-16).
#[inline]
pub fn advance_mb_addr(curr: u32, map: Option<&[u32]>) -> u32 {
    match map {
        None => curr.saturating_add(1),
        Some(m) => {
            let group = m.get(curr as usize).copied().unwrap_or(0);
            next_mb_address(curr, m, group, m.len() as u32)
        }
    }
}

/// §6.4.10 — derive `(currMbFrameFlag, mbIsTopMbFlag)` for the MB at
/// `curr_mb_addr` in an MBAFF frame picture.
///
/// * `currMbFrameFlag` == `true` when the MB is frame-coded
///   (`mb_field_decoding_flag` is 0).
/// * `mbIsTopMbFlag` == `true` when the MB is the top of its pair
///   (`CurrMbAddr % 2 == 0`).
pub fn mb_pair_flags(curr_mb_addr: u32, mb_field_decoding_flag: bool) -> (bool, bool) {
    let mb_is_top = curr_mb_addr.is_multiple_of(2);
    let curr_frame = !mb_field_decoding_flag;
    (curr_frame, mb_is_top)
}

/// §6.4.1 — inverse macroblock-to-sample mapping for MBAFF frame
/// pictures. Returns `(x, y)` — the upper-left luma-sample coordinate
/// of `curr_mb_addr` within the frame.
///
/// For field-coded MBs, the returned `y` is the starting row; the MB's
/// samples occupy rows `y, y+2, y+4, ...` (every 2 rows) per eqs.
/// (6-9)/(6-10) — the caller is responsible for applying the
/// `y_step = 2` stride.
///
/// For frame-coded MBs, `y` is the MB origin and the samples are
/// contiguous (`y_step = 1`).
pub fn mbaff_mb_to_sample_xy(
    curr_mb_addr: u32,
    pic_width_in_mbs: u32,
    mb_field_decoding_flag: bool,
) -> (u32, u32) {
    if pic_width_in_mbs == 0 {
        return (0, 0);
    }
    let pair_idx = curr_mb_addr / 2;
    // §6.4.1 eqs. (6-5)/(6-6) via `InverseRasterScan(a, 16, 32, PicW, e)`
    // which expands to x = (a % (PicW/16)) * 16, y = (a / (PicW/16)) * 32.
    // Here `pic_width_in_mbs = PicW / 16`.
    let x_o = (pair_idx % pic_width_in_mbs) * 16;
    let y_o = (pair_idx / pic_width_in_mbs) * 32;
    let bot = curr_mb_addr % 2; // 0 for top, 1 for bottom.
    if mb_field_decoding_flag {
        // §6.4.1 eqs. (6-9)/(6-10) — field MB starting row offset by 0 or 1.
        (x_o, y_o + bot)
    } else {
        // §6.4.1 eqs. (6-7)/(6-8) — frame MB stacked at 0 or 16.
        (x_o, y_o + bot * 16)
    }
}

/// §6.4.1 — y-stride used to step between rows within an MBAFF MB.
/// * Frame-coded MB → stride of 1 (samples at y, y+1, y+2, ...).
/// * Field-coded MB → stride of 2 (samples at y, y+2, y+4, ..., i.e.
///   interleaved with the pair partner — §6.4.1 note under eq. 6-10).
#[inline]
pub fn mbaff_y_step(mb_field_decoding_flag: bool) -> u32 {
    if mb_field_decoding_flag { 2 } else { 1 }
}

/// §6.4.10 — neighbour macroblock pair addresses for the pair
/// containing `curr_mb_addr` in an MBAFF frame picture.
///
/// Returns `[A, B, C, D]` where each entry is the `mbAddr` of the
/// **top macroblock** of the neighbouring pair (to the left, above,
/// above-right, above-left respectively), or `None` when the neighbour
/// is outside the picture.
///
/// The spec formulas (for the pair-level addresses) are:
/// * `mbAddrA = 2 * ( CurrMbAddr / 2 - 1 )`
///   — invalid when `( CurrMbAddr / 2 ) % PicWidthInMbs == 0`.
/// * `mbAddrB = 2 * ( CurrMbAddr / 2 - PicWidthInMbs )`
/// * `mbAddrC = 2 * ( CurrMbAddr / 2 - PicWidthInMbs + 1 )`
///   — invalid when `( CurrMbAddr / 2 + 1 ) % PicWidthInMbs == 0`.
/// * `mbAddrD = 2 * ( CurrMbAddr / 2 - PicWidthInMbs - 1 )`
///   — invalid when `( CurrMbAddr / 2 ) % PicWidthInMbs == 0`.
///
/// Each addition is also guarded against "address > CurrMbAddr" per
/// §6.4.8 ("the macroblock is marked as not available" when mbAddr is
/// less than 0 or greater than CurrMbAddr). We enforce that by using
/// integer underflow guards.
///
/// This function does NOT further disambiguate the per-MB neighbour
/// within the pair — that is a §6.4.11.1 (MBAFF case) follow-up using
/// Tables 6-4/6-5 depending on current+neighbour mb_field_decoding_flag
/// and mbIsTopMbFlag. The pair-level base addresses are all a Phase-2
/// consumer needs to build a best-effort lookup.
pub fn mbaff_pair_neighbour_addrs(curr_mb_addr: u32, pic_width_in_mbs: u32) -> [Option<u32>; 4] {
    if pic_width_in_mbs == 0 {
        return [None; 4];
    }
    let pair_idx = curr_mb_addr / 2;
    let pair_col = pair_idx % pic_width_in_mbs;
    let pair_row = pair_idx / pic_width_in_mbs;

    // A: left pair. Not available when pair_col == 0.
    let a = if pair_col > 0 {
        Some(2 * (pair_idx - 1))
    } else {
        None
    };
    // B: above pair. Not available when pair_row == 0.
    let b = if pair_row > 0 {
        Some(2 * (pair_idx - pic_width_in_mbs))
    } else {
        None
    };
    // C: above-right pair. Not available when pair_row == 0 or
    // (pair_idx / 2 + 1) % PicWidthInMbs == 0 (i.e. at right edge).
    let c = if pair_row > 0 && pair_col + 1 < pic_width_in_mbs {
        Some(2 * (pair_idx - pic_width_in_mbs + 1))
    } else {
        None
    };
    // D: above-left pair.
    let d = if pair_row > 0 && pair_col > 0 {
        Some(2 * (pair_idx - pic_width_in_mbs - 1))
    } else {
        None
    };
    [a, b, c, d]
}

/// §6.4.12.2 Table 6-4 — exact neighbouring-location derivation for
/// MBAFF frames.
///
/// Given a luma location `(xN, yN)` relative to the upper-left corner of
/// the **current** macroblock (`xN`/`yN` may be negative or ≥ `max_w` /
/// `max_h`), this returns the address `mbAddrN` of the macroblock that
/// contains the neighbouring location together with the location
/// `(xW, yW)` relative to that macroblock's upper-left corner (eqs.
/// 6-36 / 6-37), or `None` when the neighbour is unavailable.
///
/// Inputs:
/// * `xn`, `yn`: the neighbour offset (signed).
/// * `max_w`, `max_h`: macroblock dimensions in the queried plane
///   (16/16 for luma, `MbWidthC`/`MbHeightC` for chroma).
/// * `curr_mb_frame_flag`: §6.4.12.2 `currMbFrameFlag` — `true` when the
///   current MB is frame-coded.
/// * `mb_is_top`: §6.4.12.2 `mbIsTopMbFlag` — `true` when
///   `CurrMbAddr % 2 == 0`.
/// * `curr_mb_addr`: the current MB address (used directly for the
///   "current macroblock" rows of Table 6-4).
/// * `pair`: `[mbAddrA, mbAddrB, mbAddrC, mbAddrD]` from
///   [`mbaff_pair_neighbour_addrs`] — the **top** MB of each neighbouring
///   pair, or `None` when that pair is outside the picture.
/// * `frame_flag_of`: a closure returning the `mbAddrXFrameFlag` of a
///   given (available) macroblock address — `true` for frame-coded.
///
/// The function implements Table 6-4 verbatim. It is the shared backbone
/// for §6.4.11.1 (neighbouring macroblocks), §6.4.11.4 (4x4 luma blocks),
/// §6.4.11.5 (4x4 chroma blocks) etc., each of which supplies its own
/// `(xN, yN)` per Table 6-2 and the inverse block-scan.
#[allow(clippy::too_many_arguments)]
pub fn mbaff_neigh_location(
    xn: i32,
    yn: i32,
    max_w: i32,
    max_h: i32,
    curr_mb_frame_flag: bool,
    mb_is_top: bool,
    curr_mb_addr: u32,
    pair: [Option<u32>; 4],
    frame_flag_of: impl Fn(u32) -> bool,
) -> Option<(u32, i32, i32)> {
    let [mb_a, mb_b, mb_c, mb_d] = pair;

    // Step 1: pick mbAddrX (the pair-level neighbour) from the 3x3
    // spatial region of (xN, yN). Table 6-4 column 3.
    //   xN < 0          → left column (A or D)
    //   0..maxW-1       → centre column (Curr or B)
    //   > maxW-1        → right column (C)
    //   yN < 0          → top row (B/C/D)
    //   0..maxH-1       → centre row (A/Curr)
    //   > maxH-1        → bottom row (always unavailable)
    if yn > max_h - 1 {
        return None;
    }
    // Determine the spatial cell.
    // We branch exactly as the rows of Table 6-4 are grouped.
    // `mb_x` is the chosen mbAddrX (top MB of the relevant pair, or the
    // current MB address for the centre-centre cell).
    enum Cell {
        // (xN<0, yN<0): A/D region — uses mbAddrA, mbAddrD.
        TopLeft,
        // (xN in 0..maxW-1, yN<0): B region.
        TopCentre,
        // (xN>maxW-1, yN<0): C region.
        TopRight,
        // (xN<0, yN in 0..maxH-1): A region.
        MidLeft,
        // (xN in 0..maxW-1, yN in 0..maxH-1): current MB.
        MidCentre,
        // (xN>maxW-1, yN in 0..maxH-1): unavailable.
        MidRight,
    }
    let cell = if yn < 0 {
        if xn < 0 {
            Cell::TopLeft
        } else if xn > max_w - 1 {
            Cell::TopRight
        } else {
            Cell::TopCentre
        }
    } else if xn < 0 {
        Cell::MidLeft
    } else if xn > max_w - 1 {
        Cell::MidRight
    } else {
        Cell::MidCentre
    };

    // Resolve (mbAddrN, yM) per Table 6-4. The table is grouped by
    // (cell, currMbFrameFlag, mbIsTopMbFlag, mbAddrXFrameFlag,
    // additional yN condition). `mb_addr_n`/`y_m` are computed; `None`
    // means unavailable.
    let frame = curr_mb_frame_flag;
    let top = mb_is_top;

    let (mb_addr_n, y_m): (Option<u32>, i32) = match cell {
        Cell::MidCentre => {
            // (xN,yN) inside current MB → mbAddrN = CurrMbAddr, yM = yN.
            (Some(curr_mb_addr), yn)
        }
        Cell::MidRight => (None, 0),
        Cell::TopLeft => {
            // xN<0, yN<0 — neighbour is the above-left pair (D) for the
            // top-row part, but Table 6-4 selects A or D depending on
            // currMbFrameFlag/mbIsTopMbFlag.
            if frame {
                if top {
                    // mbAddrX = mbAddrD; mbAddrN = mbAddrD + 1; yM = yN.
                    match mb_d {
                        Some(d) => (Some(d + 1), yn),
                        None => (None, 0),
                    }
                } else {
                    // mbAddrX = mbAddrA.
                    match mb_a {
                        Some(a) => {
                            if frame_flag_of(a) {
                                (Some(a), yn)
                            } else {
                                (Some(a + 1), (yn + max_h) >> 1)
                            }
                        }
                        None => (None, 0),
                    }
                }
            } else {
                // currMbFrameFlag == 0.
                if top {
                    // mbAddrX = mbAddrD.
                    match mb_d {
                        Some(d) => {
                            if frame_flag_of(d) {
                                (Some(d + 1), 2 * yn)
                            } else {
                                (Some(d), yn)
                            }
                        }
                        None => (None, 0),
                    }
                } else {
                    // mbAddrX = mbAddrD; mbAddrN = mbAddrD + 1; yM = yN.
                    match mb_d {
                        Some(d) => (Some(d + 1), yn),
                        None => (None, 0),
                    }
                }
            }
        }
        Cell::MidLeft => {
            // xN<0, yN in 0..maxH-1 — neighbour is the left pair (A).
            match mb_a {
                None => (None, 0),
                Some(a) => {
                    let a_frame = frame_flag_of(a);
                    if frame {
                        if top {
                            if a_frame {
                                (Some(a), yn)
                            } else if yn % 2 == 0 {
                                (Some(a), yn >> 1)
                            } else {
                                (Some(a + 1), yn >> 1)
                            }
                        } else {
                            // current bottom MB of frame pair.
                            if a_frame {
                                (Some(a + 1), yn)
                            } else if yn % 2 == 0 {
                                (Some(a), (yn + max_h) >> 1)
                            } else {
                                (Some(a + 1), (yn + max_h) >> 1)
                            }
                        }
                    } else {
                        // currMbFrameFlag == 0.
                        if top {
                            if a_frame {
                                if yn < max_h / 2 {
                                    (Some(a), yn << 1)
                                } else {
                                    (Some(a + 1), (yn << 1) - max_h)
                                }
                            } else {
                                (Some(a), yn)
                            }
                        } else {
                            // current bottom field MB.
                            if a_frame {
                                if yn < max_h / 2 {
                                    (Some(a), (yn << 1) + 1)
                                } else {
                                    (Some(a + 1), (yn << 1) + 1 - max_h)
                                }
                            } else {
                                (Some(a + 1), yn)
                            }
                        }
                    }
                }
            }
        }
        Cell::TopCentre => {
            // xN in 0..maxW-1, yN<0 — neighbour is the above pair (B) or,
            // for the frame/bottom case, the current pair's top MB.
            if frame {
                if top {
                    // mbAddrX = mbAddrB; mbAddrN = mbAddrB + 1; yM = yN.
                    match mb_b {
                        Some(b) => (Some(b + 1), yn),
                        None => (None, 0),
                    }
                } else {
                    // mbAddrX = CurrMbAddr; mbAddrN = CurrMbAddr - 1; yM = yN.
                    (Some(curr_mb_addr - 1), yn)
                }
            } else if top {
                // currMbFrameFlag == 0, mbIsTopMbFlag == 1; mbAddrX = mbAddrB.
                match mb_b {
                    Some(b) => {
                        if frame_flag_of(b) {
                            (Some(b + 1), 2 * yn)
                        } else {
                            (Some(b), yn)
                        }
                    }
                    None => (None, 0),
                }
            } else {
                // currMbFrameFlag == 0, mbIsTopMbFlag == 0 (bottom
                // field MB): Table 6-4 row — mbAddrN = mbAddrB + 1,
                // yM = yN, REGARDLESS of mbAddrBFrameFlag.
                match mb_b {
                    Some(b) => (Some(b + 1), yn),
                    None => (None, 0),
                }
            }
        }
        Cell::TopRight => {
            // xN>maxW-1, yN<0 — neighbour is the above-right pair (C).
            if frame {
                if top {
                    match mb_c {
                        Some(c) => (Some(c + 1), yn),
                        None => (None, 0),
                    }
                } else {
                    // currMbFrameFlag==1, bottom → not available.
                    (None, 0)
                }
            } else if top {
                // currMbFrameFlag == 0, mbIsTopMbFlag == 1; mbAddrX = mbAddrC.
                match mb_c {
                    Some(c) => {
                        if frame_flag_of(c) {
                            (Some(c + 1), 2 * yn)
                        } else {
                            (Some(c), yn)
                        }
                    }
                    None => (None, 0),
                }
            } else {
                // currMbFrameFlag == 0, mbIsTopMbFlag == 0 (bottom
                // field MB): Table 6-4 row — mbAddrN = mbAddrC + 1,
                // yM = yN, REGARDLESS of mbAddrCFrameFlag.
                match mb_c {
                    Some(c) => (Some(c + 1), yn),
                    None => (None, 0),
                }
            }
        }
    };

    let mb_addr_n = mb_addr_n?;
    // §6.4.8 — a macroblock with address > CurrMbAddr is not yet decoded
    // and so is not available. (mbAddrN + 1 forms can transiently exceed
    // CurrMbAddr for the current pair's own bottom MB; those are handled
    // by the explicit CurrMbAddr rows above and never reach here as a
    // forward reference.)
    if mb_addr_n > curr_mb_addr {
        return None;
    }
    // eqs. (6-36)/(6-37): xW = (xN + maxW) % maxW, yW = (yM + maxH) % maxH.
    let xw = (xn + max_w).rem_euclid(max_w);
    let yw = (y_m + max_h).rem_euclid(max_h);
    Some((mb_addr_n, xw, yw))
}

/// §6.4.11.1 (MBAFF case) — best-effort neighbour MB address derivation
/// for the current MB in an MBAFF frame picture. Consumers use this
/// for intra-pred neighbour lookup (§8.3.1.1 / §8.3.2.1).
///
/// The spec's full Table 6-4 disambiguates the per-MB neighbour (top or
/// bottom of the neighbour pair) based on the 4-way combination of
/// (current frame-or-field, current top-or-bottom, neighbour frame-or-
/// field, neighbour top-or-bottom). For this phase we use a common-case
/// approximation:
///
/// * **Left neighbour A**: same-pair role of the left pair's MB —
///   take mb_addr mapped across pair boundary at the same within-pair
///   index (top<->top, bottom<->bottom). For frame/frame and field/field
///   pairings this matches Table 6-4; for mixed pairings the result
///   falls back to the pair's top MB (mb_addr even), which is the Table
///   6-4 fallback for the common cases.
/// * **Above neighbour B**: the bottom MB of the above pair
///   (mb_addr + 1) when current is the top of its pair; otherwise
///   (current is bottom) the current MB's own top. This matches the
///   common case in Table 6-4 where the above-pair's bottom MB is the
///   row immediately above the current pair.
///
/// Cases where this approximation is wrong (e.g. frame<->field mixed
/// pairs near the top of the picture) should be treated as "neighbour
/// unavailable" by the caller if correctness matters — this is
/// documented as a Phase-3 refinement.
///
/// `mb_field_decoding_flag_grid` — per-MB flag, length
/// `pic_size_in_mbs`. Pass the grid from the parsed SliceData.
pub fn mbaff_neighbour_addrs(
    curr_mb_addr: u32,
    pic_width_in_mbs: u32,
    mb_field_decoding_flag_grid: &[bool],
) -> [Option<u32>; 4] {
    let pair_neighbours = mbaff_pair_neighbour_addrs(curr_mb_addr, pic_width_in_mbs);
    let mb_is_top = curr_mb_addr.is_multiple_of(2);
    let curr_field = mb_field_decoding_flag_grid
        .get(curr_mb_addr as usize)
        .copied()
        .unwrap_or(false);

    // Return Some(addr) only when within grid bounds. Helper closure.
    let in_bounds = |addr: u32| -> Option<u32> {
        if (addr as usize) < mb_field_decoding_flag_grid.len() {
            Some(addr)
        } else {
            None
        }
    };

    // §6.4.11.1 (MBAFF) approximation, per doc-comment:
    //
    //   A (left): map to the neighbour pair's top MB when current is
    //   top, or the bottom MB when current is bottom. For mixed-mode
    //   pairs this is a Phase-2 approximation.
    //   B (above): bottom MB of above pair when current is top;
    //   else current-pair top MB when current is bottom.
    //   C (above-right): top MB of the above-right pair — conservative.
    //   D (above-left): top MB of the above-left pair — conservative.
    let pair_a = pair_neighbours[0];
    let pair_b = pair_neighbours[1];
    let pair_c = pair_neighbours[2];
    let pair_d = pair_neighbours[3];

    let a = pair_a.and_then(|base| {
        let neigh_field = mb_field_decoding_flag_grid
            .get(base as usize)
            .copied()
            .unwrap_or(false);
        // Same-pair-role mapping when the two pairs share
        // mb_field_decoding_flag; otherwise fall back to the pair's top
        // MB (the Table 6-4 common-case fallback).
        if neigh_field == curr_field {
            let off = if mb_is_top { 0 } else { 1 };
            in_bounds(base + off)
        } else {
            in_bounds(base)
        }
    });

    let b = if mb_is_top {
        // Current top → B is bottom of above pair (base + 1).
        pair_b.and_then(|base| in_bounds(base + 1))
    } else {
        // Current bottom → B is current-pair top = curr_mb_addr - 1.
        if curr_mb_addr > 0 {
            in_bounds(curr_mb_addr - 1)
        } else {
            None
        }
    };

    let c = if mb_is_top {
        // Current top → C is bottom of above-right pair.
        pair_c.and_then(|base| in_bounds(base + 1))
    } else {
        // Current bottom → C is top of current-right pair (if present).
        // This differs from §6.4.11.1 but is conservative: unavailable
        // C lets the caller fall back to D per Table 6-3.
        None
    };

    let d = if mb_is_top {
        // Current top → D is bottom of above-left pair.
        pair_d.and_then(|base| in_bounds(base + 1))
    } else {
        // Current bottom → D is top of left pair (same pair column).
        pair_a
    };

    [a, b, c, d]
}

