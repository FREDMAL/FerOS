//! §7.3.3 / §7.4.3 — Slice header parsing.
//!
//! Spec-driven implementation of `slice_header()` per ITU-T Rec. H.264
//! (08/2024). Stops at the end of the slice header — `slice_data()` is
//! decoded separately.
//!
//! Sub-structures covered:
//! * §7.3.3.1 — `ref_pic_list_modification()`
//! * §7.3.3.2 — `pred_weight_table()`
//! * §7.3.3.3 — `dec_ref_pic_marking()`
//!
//! The parser takes an already-de-emulated RBSP body (emulation
//! prevention bytes stripped by [`crate::nal::parse_nal_unit`]), plus
//! references to the active SPS, active PPS, and the NAL header. The
//! PPS is referenced by `pic_parameter_set_id` inside the slice header;
//! callers resolve the PPS from their parameter-set table before the
//! call.
//!
//! Annex F/G/J MVC/SVC/3D-AVC extensions are *not* parsed here. Callers
//! are expected to route those NAL types elsewhere; if we see
//! `nal_unit_type == 20 || 21` the spec calls
//! `ref_pic_list_mvc_modification()` instead of the plain
//! `ref_pic_list_modification()` — we reject those NAL types.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::bitstream::{BitError, BitReader};
use crate::nal::{NalHeader, NalUnitType};
use crate::pps::Pps;
use crate::sps::Sps;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SliceHeaderError {
    #[error("bitstream read failed: {0}")]
    Bitstream(#[from] BitError),
    /// §7.4.3 Table 7-6 — `slice_type` is in the range 0..=9.
    #[error("slice_type out of range (got {0}, max 9)")]
    SliceTypeOutOfRange(u32),
    /// §7.4.3 — `pic_parameter_set_id` range 0..=255.
    #[error("pic_parameter_set_id out of range (got {0}, max 255)")]
    PpsIdOutOfRange(u32),
    /// §7.4.3 — slice_type shall be 2,4,7,9 (I/SI) when nal_unit_type==5 (IDR).
    #[error("IDR slice must have slice_type I or SI (got raw {0})")]
    IdrSliceTypeNotI(u32),
    /// §7.4.3 — `colour_plane_id` in range 0..=2.
    #[error("colour_plane_id out of range (got {0}, max 2)")]
    ColourPlaneIdOutOfRange(u32),
    /// §7.4.3 — `idr_pic_id` in range 0..=65535.
    #[error("idr_pic_id out of range (got {0}, max 65535)")]
    IdrPicIdOutOfRange(u32),
    /// §7.4.3 — `redundant_pic_cnt` in range 0..=127.
    #[error("redundant_pic_cnt out of range (got {0}, max 127)")]
    RedundantPicCntOutOfRange(u32),
    /// §7.4.3 — `cabac_init_idc` in range 0..=2.
    #[error("cabac_init_idc out of range (got {0}, max 2)")]
    CabacInitIdcOutOfRange(u32),
    /// §7.4.3 — `disable_deblocking_filter_idc` in range 0..=2.
    #[error("disable_deblocking_filter_idc out of range (got {0}, max 2)")]
    DisableDeblockingFilterIdcOutOfRange(u32),
    /// §7.4.3 — `slice_alpha_c0_offset_div2` in range -6..=6.
    #[error("slice_alpha_c0_offset_div2 out of range (got {0}, must be -6..=6)")]
    SliceAlphaC0OffsetDiv2OutOfRange(i32),
    /// §7.4.3 — `slice_beta_offset_div2` in range -6..=6.
    #[error("slice_beta_offset_div2 out of range (got {0}, must be -6..=6)")]
    SliceBetaOffsetDiv2OutOfRange(i32),
    /// §7.4.3.2 — `luma_log2_weight_denom` in range 0..=7.
    #[error("luma_log2_weight_denom out of range (got {0}, max 7)")]
    LumaLog2WeightDenomOutOfRange(u32),
    /// §7.4.3.2 — `chroma_log2_weight_denom` in range 0..=7.
    #[error("chroma_log2_weight_denom out of range (got {0}, max 7)")]
    ChromaLog2WeightDenomOutOfRange(u32),
    /// §7.4.3.3 — `memory_management_control_operation` in range 0..=6.
    #[error("memory_management_control_operation out of range (got {0}, max 6)")]
    MmcoOutOfRange(u32),
    /// §7.3.3.1 — `modification_of_pic_nums_idc` in range 0..=3 in the
    /// base spec (4/5 are MVC-only, Annex G); we reject those values
    /// because this module doesn't target Annex G.
    #[error("modification_of_pic_nums_idc out of range (got {0}, max 3)")]
    ModOfPicNumsIdcOutOfRange(u32),
    /// §7.3.3 — PPS lookup failed. The slice named a PPS id the caller
    /// does not have stored.
    #[error("referenced PPS id {0} not available")]
    PpsLookupFailed(u32),
    /// §7.3.3 — MVC/SVC/3D-AVC slice extension NAL types are not
    /// handled by this parser.
    #[error("slice layer extension (nal_unit_type {0}) not supported")]
    SliceExtensionNotSupported(u8),
    /// §7.4.3 — `num_ref_idx_lX_active_minus1` shall be in 0..=31 for
    /// frame slices and 0..=63 for field slices. We accept up to 63 to
    /// cover both, anything past that is malformed and would let an
    /// attacker drive a multi-gigabyte allocation in
    /// `parse_pred_weight_table` / `parse_ref_pic_list_modification`.
    #[error("num_ref_idx_lX_active_minus1 out of range (got {0}, max 63)")]
    NumRefIdxActiveMinus1OutOfRange(u32),
    /// §7.4.3 — `first_mb_in_slice` shall be in the range
    /// `0 .. PicSizeInMbs - 1` (non-MBAFF) or `0 .. PicSizeInMbs/2 - 1`
    /// (MBAFF, where the value is in pair units and the underlying raw
    /// MB address is `first_mb_in_slice * 2`). Values outside this
    /// range turn the per-MB `(addr % width, addr / width) * 16`
    /// origin maths into an i32 multiply overflow inside the
    /// reconstructor (`reconstruct::mb_sample_origin`).
    #[error(
        "first_mb_in_slice out of range (got {got}, max {max} for PicSizeInMbs={pic_size_in_mbs}, mbaff={mbaff})"
    )]
    FirstMbInSliceOutOfRange {
        got: u32,
        max: u32,
        pic_size_in_mbs: u32,
        mbaff: bool,
    },
}

/// §7.4.3 Table 7-6 — decoded slice type. `slice_type` values 5..=9
/// indicate "all slices of the picture have this type"; we track that
/// as a separate flag and collapse them to the underlying P/B/I/SP/SI.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum SliceType {
    P,
    B,
    I,
    SP,
    SI,
}

impl SliceType {
    /// §7.4.3 — `slice_type` values 5..=9 set "all slices in the picture
    /// have this type". Otherwise the type is picture-wise independent.
    pub fn all_in_picture(slice_type_raw: u32) -> bool {
        slice_type_raw >= 5
    }

    /// §7.4.3 Table 7-6 — decode a raw 0..=9 slice_type value.
    pub fn from_raw(slice_type_raw: u32) -> Result<Self, SliceHeaderError> {
        Ok(match slice_type_raw % 5 {
            0 => SliceType::P,
            1 => SliceType::B,
            2 => SliceType::I,
            3 => SliceType::SP,
            4 => SliceType::SI,
            _ => return Err(SliceHeaderError::SliceTypeOutOfRange(slice_type_raw)),
        })
    }

    /// True if the slice type has a list 0 (P, SP, B).
    pub fn has_list_0(self) -> bool {
        matches!(self, SliceType::P | SliceType::SP | SliceType::B)
    }

    /// True if the slice type has a list 1 (B only).
    pub fn has_list_1(self) -> bool {
        matches!(self, SliceType::B)
    }

    /// True for I/SI slices (no inter prediction).
    pub fn is_intra(self) -> bool {
        matches!(self, SliceType::I | SliceType::SI)
    }
}

/// §7.3.3.1 / §7.4.3.1 — one modification op within the
/// `ref_pic_list_modification()` loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefPicListModificationOp {
    /// `modification_of_pic_nums_idc == 0` — `abs_diff_pic_num_minus1`
    /// subtracts from the running picNum prediction value.
    Subtract(u32),
    /// `modification_of_pic_nums_idc == 1` — `abs_diff_pic_num_minus1`
    /// adds to the running picNum prediction value.
    Add(u32),
    /// `modification_of_pic_nums_idc == 2` — `long_term_pic_num`.
    LongTerm(u32),
}

/// §7.3.3.1 — reference picture list modification for the slice.
/// Empty vectors mean the flag was 0 (no modification loop).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefPicListModification {
    pub modifications_l0: Vec<RefPicListModificationOp>,
    pub modifications_l1: Vec<RefPicListModificationOp>,
}

/// §7.3.3.2 — prediction weight table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredWeightTable {
    pub luma_log2_weight_denom: u32,
    /// `chroma_log2_weight_denom` — only present when
    /// `ChromaArrayType != 0`; stored as 0 otherwise.
    pub chroma_log2_weight_denom: u32,
    /// Per-entry luma weighting for list 0: `Some((weight, offset))`
    /// when `luma_weight_l0_flag == 1`, else `None` (inferred to
    /// `2^luma_log2_weight_denom` per §7.4.3.2).
    pub luma_weights_l0: Vec<Option<(i32, i32)>>,
    /// Per-entry chroma weighting for list 0: `[(weight_cb, offset_cb),
    /// (weight_cr, offset_cr)]`. Empty if `ChromaArrayType == 0`.
    pub chroma_weights_l0: Vec<Option<[(i32, i32); 2]>>,
    /// List 1 equivalents (B slices only).
    pub luma_weights_l1: Vec<Option<(i32, i32)>>,
    pub chroma_weights_l1: Vec<Option<[(i32, i32); 2]>>,
}

/// §7.3.3.3 Table 7-9 — `memory_management_control_operation` (MMCO).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MmcoOp {
    /// MMCO 1 — mark a short-term reference as unused:
    /// `difference_of_pic_nums_minus1`.
    MarkShortTermUnused(u32),
    /// MMCO 2 — mark a long-term reference as unused: `long_term_pic_num`.
    MarkLongTermUnused(u32),
    /// MMCO 3 — mark a short-term reference as used for long-term and
    /// assign a long-term frame index: `(difference_of_pic_nums_minus1,
    /// long_term_frame_idx)`.
    AssignLongTerm(u32, u32),
    /// MMCO 4 — `max_long_term_frame_idx_plus1`.
    SetMaxLongTermIdx(u32),
    /// MMCO 5 — mark all reference pictures as unused.
    MarkAllUnused,
    /// MMCO 6 — mark the current picture as used for long-term:
    /// `long_term_frame_idx`.
    AssignCurrentLongTerm(u32),
}

/// §7.3.3.3 — decoded reference picture marking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecRefPicMarking {
    /// §7.3.3.3 — present only on IDR slices.
    pub no_output_of_prior_pics_flag: bool,
    /// §7.3.3.3 — present only on IDR slices.
    pub long_term_reference_flag: bool,
    /// `None` on IDR slices. On non-IDR slices: `None` when
    /// `adaptive_ref_pic_marking_mode_flag == 0` (sliding window),
    /// `Some(ops)` otherwise (the MMCO loop, without the terminator).
    pub adaptive_marking: Option<Vec<MmcoOp>>,
}

/// §7.3.3 — parsed `slice_header()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
    pub first_mb_in_slice: u32,
    /// Raw `slice_type` value as signalled in the bitstream (0..=9).
    pub slice_type_raw: u32,
    pub slice_type: SliceType,
    /// True when `slice_type_raw >= 5` — every slice of the picture
    /// shall carry this same slice_type.
    pub all_slices_same_type: bool,
    pub pic_parameter_set_id: u32,
    /// §7.3.3 — only present when `separate_colour_plane_flag == 1`,
    /// 0 otherwise.
    pub colour_plane_id: u8,
    pub frame_num: u32,
    pub field_pic_flag: bool,
    /// §7.3.3 — only present when `field_pic_flag == 1`, inferred to 0
    /// otherwise (§7.4.3).
    pub bottom_field_flag: bool,
    /// §7.3.3 — only present on IDR slices; 0 otherwise.
    pub idr_pic_id: u32,
    /// `pic_order_cnt_type == 0` branch.
    pub pic_order_cnt_lsb: u32,
    /// `pic_order_cnt_type == 0` branch, optional — 0 if absent.
    pub delta_pic_order_cnt_bottom: i32,
    /// `pic_order_cnt_type == 1 && !delta_pic_order_always_zero_flag`
    /// branch. `[0]` is always present when branch taken. `[1]` is only
    /// present under `bottom_field_pic_order_in_frame_present_flag &&
    /// !field_pic_flag`; otherwise 0.
    pub delta_pic_order_cnt: [i32; 2],
    pub redundant_pic_cnt: u32,
    /// B-slice only.
    pub direct_spatial_mv_pred_flag: bool,
    pub num_ref_idx_active_override_flag: bool,
    /// After applying override / PPS defaults per §7.4.3.
    pub num_ref_idx_l0_active_minus1: u32,
    pub num_ref_idx_l1_active_minus1: u32,
    pub ref_pic_list_modification: RefPicListModification,
    pub pred_weight_table: Option<PredWeightTable>,
    /// §7.3.3 — only present when `nal_ref_idc != 0`; `None` otherwise.
    pub dec_ref_pic_marking: Option<DecRefPicMarking>,
    /// §7.3.3 — present when `entropy_coding_mode_flag == 1` and slice
    /// is not I/SI; 0 otherwise.
    pub cabac_init_idc: u32,
    pub slice_qp_delta: i32,
    /// SP slice only.
    pub sp_for_switch_flag: bool,
    /// SP / SI slice only; 0 otherwise.
    pub slice_qs_delta: i32,
    /// §7.3.3 — present under `deblocking_filter_control_present_flag`;
    /// inferred to 0 otherwise (§7.4.3).
    pub disable_deblocking_filter_idc: u32,
    /// §7.3.3 — present when the previous flag is present *and*
    /// `disable_deblocking_filter_idc != 1`; 0 otherwise.
    pub slice_alpha_c0_offset_div2: i32,
    pub slice_beta_offset_div2: i32,
    /// §7.3.3 — present when `num_slice_groups_minus1 > 0` and FMO map
    /// type is 3..=5; 0 otherwise. Bit width per §7.4.3 eq. (7-37):
    /// `Ceil(Log2(PicSizeInMapUnits / SliceGroupChangeRate + 1))`.
    pub slice_group_change_cycle: u32,
}

impl SliceHeader {
    /// §7.3.3 — parse a `slice_header()` from the de-emulated RBSP body
    /// starting just after the NAL header byte.
    ///
    /// Stops parsing at the end of the slice_header — the remainder of
    /// the RBSP is the slice_data() payload which is handled separately.
    ///
    /// Discards the bit-cursor position. Use [`Self::parse_and_tell`]
    /// when you need the byte + bit offset where slice_data begins.
    pub fn parse(
        rbsp: &[u8],
        sps: &Sps,
        pps: &Pps,
        nal_header: &NalHeader,
    ) -> Result<Self, SliceHeaderError> {
        Self::parse_and_tell(rbsp, sps, pps, nal_header).map(|(h, _)| h)
    }

    /// §7.3.3 — parse a `slice_header()` and also return the bit cursor
    /// at which the slice_data() payload begins. The cursor is
    /// `(byte_index, bit_index)` where `bit_index ∈ 0..=7` is the
    /// offset of the next bit to consume within `rbsp[byte_index]`
    /// (0 = MSB, same convention as [`crate::bitstream::BitReader`]).
    pub fn parse_and_tell(
        rbsp: &[u8],
        sps: &Sps,
        pps: &Pps,
        nal_header: &NalHeader,
    ) -> Result<(Self, (usize, u8)), SliceHeaderError> {
        // Annex F/G/J — MVC/SVC/3D-AVC slice extensions use a
        // different sub-header prefix and derive IdrPicFlag from the
        // NAL-unit-header extension's `idr_flag` / `non_idr_flag`
        // rather than from the NAL unit type. Those are routed through
        // [`Self::parse_mvc_extension_and_tell`]; the base entry point
        // rejects them so a caller can't accidentally parse a NAL 20/21
        // body as a §7.3.3 `slice_header()`.
        let nut = nal_header.nal_unit_type;
        if matches!(
            nut,
            NalUnitType::SliceExtension | NalUnitType::SliceExtensionDepth
        ) {
            return Err(SliceHeaderError::SliceExtensionNotSupported(nut.as_u8()));
        }
        // §7.4.3 — for NAL unit types 1..=5, IdrPicFlag = (type == 5).
        Self::parse_and_tell_inner(rbsp, sps, pps, nal_header, nut.is_idr())
    }

    /// §G.7.3.2.13 / §7.3.3 — parse the `slice_header()` of a coded
    /// slice MVC extension NAL unit (`nal_unit_type == 20`,
    /// `svc_extension_flag == 0`).
    ///
    /// Per §G.7.3.2.13 `slice_layer_extension_rbsp()`, when neither
    /// `svc_extension_flag` nor `avc_3d_extension_flag` is set the body
    /// is the *same* §7.3.3 `slice_header()` followed by §7.3.4
    /// `slice_data()` used for base-view (`nal_unit_type ∈ {1, 5}`)
    /// slices. The one semantic difference is that `IdrPicFlag` is not
    /// derived from the NAL unit type (which is fixed at 20) but from
    /// the §G.7.3.1.1 NAL-unit-header MVC extension's `non_idr_flag`:
    /// `IdrPicFlag = !non_idr_flag` (§G.7.4.1.1). The caller supplies
    /// that derived flag; `sps` must be the base SPS embedded in the
    /// subset SPS (§7.3.2.1.3) that the activated PPS references, per
    /// the §G.7.4.1.2.1 activation rule.
    pub fn parse_mvc_extension_and_tell(
        rbsp: &[u8],
        sps: &Sps,
        pps: &Pps,
        nal_header: &NalHeader,
        idr_pic_flag: bool,
    ) -> Result<(Self, (usize, u8)), SliceHeaderError> {
        Self::parse_and_tell_inner(rbsp, sps, pps, nal_header, idr_pic_flag)
    }

    /// Shared body of [`Self::parse_and_tell`] and
    /// [`Self::parse_mvc_extension_and_tell`]. `idr_pic_flag` is the
    /// caller-resolved IdrPicFlag (NAL-type-derived for base slices,
    /// `non_idr_flag`-derived for MVC extension slices).
    fn parse_and_tell_inner(
        rbsp: &[u8],
        sps: &Sps,
        pps: &Pps,
        nal_header: &NalHeader,
        idr_pic_flag: bool,
    ) -> Result<(Self, (usize, u8)), SliceHeaderError> {
        let mut r = BitReader::new(rbsp);

        // §7.3.3 — first_mb_in_slice ue(v), slice_type ue(v), pic_parameter_set_id ue(v).
        let first_mb_in_slice = r.ue()?;
        let slice_type_raw = r.ue()?;
        if slice_type_raw > 9 {
            return Err(SliceHeaderError::SliceTypeOutOfRange(slice_type_raw));
        }
        let slice_type = SliceType::from_raw(slice_type_raw)?;
        let all_slices_same_type = SliceType::all_in_picture(slice_type_raw);

        // §7.4.3 — on IDR (nal_unit_type == 5) slice_type must be in
        // {2,4,7,9} (I / SI).
        if idr_pic_flag && !slice_type.is_intra() {
            return Err(SliceHeaderError::IdrSliceTypeNotI(slice_type_raw));
        }

        let pic_parameter_set_id = r.ue()?;
        if pic_parameter_set_id > 255 {
            return Err(SliceHeaderError::PpsIdOutOfRange(pic_parameter_set_id));
        }

        // §7.3.3 — colour_plane_id u(2) when separate_colour_plane_flag == 1.
        let colour_plane_id = if sps.separate_colour_plane_flag {
            let v = r.u(2)?;
            if v > 2 {
                return Err(SliceHeaderError::ColourPlaneIdOutOfRange(v));
            }
            v as u8
        } else {
            0
        };

        // §7.4.3 — frame_num u(v), v = log2_max_frame_num_minus4 + 4.
        let frame_num = r.u(sps.log2_max_frame_num_minus4 + 4)?;

        // §7.3.3 — field_pic_flag / bottom_field_flag only when
        // !frame_mbs_only_flag.
        let (field_pic_flag, bottom_field_flag) = if !sps.frame_mbs_only_flag {
            let fpf = r.u(1)? == 1;
            let bff = if fpf { r.u(1)? == 1 } else { false };
            (fpf, bff)
        } else {
            (false, false)
        };

        // §7.4.3 — `first_mb_in_slice` shall be in:
        //   * `0 .. PicSizeInMbs - 1`        when MbaffFrameFlag == 0
        //   * `0 .. PicSizeInMbs/2 - 1`      when MbaffFrameFlag == 1
        // (MBAFF: the parsed value is in macroblock-pair units; the
        // underlying raw MB address is `first_mb_in_slice * 2`.)
        // Without this check, downstream `mb_sample_origin` in §6.4.1
        // computes `(mb_addr / PicWidthInMbs) * 16` as i32 and an
        // attacker-supplied multi-million MB address overflows the
        // multiply. PicSizeInMbs derived per eq. (7-31) = PicWidthInMbs
        // * PicHeightInMbs, with PicHeightInMbs = FrameHeightInMbs /
        // (1 + field_pic_flag) per eq. (7-28).
        let mbaff_frame_flag = sps.mb_adaptive_frame_field_flag && !field_pic_flag;
        let pic_height_in_mbs = sps.frame_height_in_mbs() / (1 + u32::from(field_pic_flag));
        let pic_size_in_mbs = sps.pic_width_in_mbs() * pic_height_in_mbs;
        let max_first_mb = if mbaff_frame_flag {
            pic_size_in_mbs / 2
        } else {
            pic_size_in_mbs
        }
        .saturating_sub(1);
        if first_mb_in_slice > max_first_mb {
            return Err(SliceHeaderError::FirstMbInSliceOutOfRange {
                got: first_mb_in_slice,
                max: max_first_mb,
                pic_size_in_mbs,
                mbaff: mbaff_frame_flag,
            });
        }

        // §7.3.3 — idr_pic_id ue(v) when IdrPicFlag.
        let idr_pic_id = if idr_pic_flag {
            let v = r.ue()?;
            if v > 65535 {
                return Err(SliceHeaderError::IdrPicIdOutOfRange(v));
            }
            v
        } else {
            0
        };

        // §7.3.3 — POC type 0 fields.
        let mut pic_order_cnt_lsb: u32 = 0;
        let mut delta_pic_order_cnt_bottom: i32 = 0;
        // §7.3.3 — POC type 1 fields (present only when !delta_pic_order_always_zero_flag).
        let mut delta_pic_order_cnt = [0i32; 2];

        if sps.pic_order_cnt_type == 0 {
            // u(v), v = log2_max_pic_order_cnt_lsb_minus4 + 4.
            pic_order_cnt_lsb = r.u(sps.log2_max_pic_order_cnt_lsb_minus4 + 4)?;
            if pps.bottom_field_pic_order_in_frame_present_flag && !field_pic_flag {
                delta_pic_order_cnt_bottom = r.se()?;
            }
        } else if sps.pic_order_cnt_type == 1 && !sps.delta_pic_order_always_zero_flag {
            delta_pic_order_cnt[0] = r.se()?;
            if pps.bottom_field_pic_order_in_frame_present_flag && !field_pic_flag {
                delta_pic_order_cnt[1] = r.se()?;
            }
        }
        // §7.3.3 — POC type 2 has no per-slice POC fields.

        // §7.3.3 — redundant_pic_cnt under redundant_pic_cnt_present_flag.
        let redundant_pic_cnt = if pps.redundant_pic_cnt_present_flag {
            let v = r.ue()?;
            if v > 127 {
                return Err(SliceHeaderError::RedundantPicCntOutOfRange(v));
            }
            v
        } else {
            0
        };

        // §7.3.3 — direct_spatial_mv_pred_flag for B slices.
        let direct_spatial_mv_pred_flag = if matches!(slice_type, SliceType::B) {
            r.u(1)? == 1
        } else {
            false
        };

        // §7.3.3 — num_ref_idx_active_override_flag group for P/SP/B slices.
        let mut num_ref_idx_active_override_flag = false;
        let mut num_ref_idx_l0_active_minus1 = pps.num_ref_idx_l0_default_active_minus1;
        let mut num_ref_idx_l1_active_minus1 = pps.num_ref_idx_l1_default_active_minus1;
        if matches!(slice_type, SliceType::P | SliceType::SP | SliceType::B) {
            num_ref_idx_active_override_flag = r.u(1)? == 1;
            if num_ref_idx_active_override_flag {
                num_ref_idx_l0_active_minus1 = r.ue()?;
                if num_ref_idx_l0_active_minus1 > 63 {
                    return Err(SliceHeaderError::NumRefIdxActiveMinus1OutOfRange(
                        num_ref_idx_l0_active_minus1,
                    ));
                }
                if matches!(slice_type, SliceType::B) {
                    num_ref_idx_l1_active_minus1 = r.ue()?;
                    if num_ref_idx_l1_active_minus1 > 63 {
                        return Err(SliceHeaderError::NumRefIdxActiveMinus1OutOfRange(
                            num_ref_idx_l1_active_minus1,
                        ));
                    }
                }
            }
        }
        // Defensive: if the override flag wasn't set, the values come
        // from the active PPS — but the PPS parser doesn't bound them
        // either (§7.4.2.2 only requires 0..=31). A malformed PPS
        // followed by a slice that inherits its defaults could feed
        // huge values into the same allocation paths. Re-check here so
        // every slice header that reaches the weight-table / ref-list
        // code is provably bounded.
        if num_ref_idx_l0_active_minus1 > 63 {
            return Err(SliceHeaderError::NumRefIdxActiveMinus1OutOfRange(
                num_ref_idx_l0_active_minus1,
            ));
        }
        if num_ref_idx_l1_active_minus1 > 63 {
            return Err(SliceHeaderError::NumRefIdxActiveMinus1OutOfRange(
                num_ref_idx_l1_active_minus1,
            ));
        }

        // §7.3.3 — ref_pic_list_modification() (or ref_pic_list_mvc_modification()
        // for nal_unit_type 20/21, which we rejected above).
        let ref_pic_list_modification = parse_ref_pic_list_modification(&mut r, &slice_type)?;

        // §7.3.3 — pred_weight_table() when explicit weighted pred is active.
        let use_pred_weight = (pps.weighted_pred_flag
            && matches!(slice_type, SliceType::P | SliceType::SP))
            || (pps.weighted_bipred_idc == 1 && matches!(slice_type, SliceType::B));
        let pred_weight_table = if use_pred_weight {
            Some(parse_pred_weight_table(
                &mut r,
                &slice_type,
                num_ref_idx_l0_active_minus1,
                num_ref_idx_l1_active_minus1,
                sps.chroma_array_type(),
            )?)
        } else {
            None
        };

        // §7.3.3 — dec_ref_pic_marking() when nal_ref_idc != 0.
        let dec_ref_pic_marking = if nal_header.nal_ref_idc != 0 {
            Some(parse_dec_ref_pic_marking(&mut r, idr_pic_flag)?)
        } else {
            None
        };

        // §7.3.3 — cabac_init_idc when CABAC and slice is not I/SI.
        let cabac_init_idc = if pps.entropy_coding_mode_flag && !slice_type.is_intra() {
            let v = r.ue()?;
            if v > 2 {
                return Err(SliceHeaderError::CabacInitIdcOutOfRange(v));
            }
            v
        } else {
            0
        };

        // §7.3.3 — slice_qp_delta se(v).
        let slice_qp_delta = r.se()?;

        // §7.3.3 — SP / SI fields.
        let mut sp_for_switch_flag = false;
        let mut slice_qs_delta = 0i32;
        if matches!(slice_type, SliceType::SP | SliceType::SI) {
            if matches!(slice_type, SliceType::SP) {
                sp_for_switch_flag = r.u(1)? == 1;
            }
            slice_qs_delta = r.se()?;
        }

        // §7.3.3 — deblocking filter group under
        // deblocking_filter_control_present_flag.
        let mut disable_deblocking_filter_idc: u32 = 0;
        let mut slice_alpha_c0_offset_div2: i32 = 0;
        let mut slice_beta_offset_div2: i32 = 0;
        if pps.deblocking_filter_control_present_flag {
            disable_deblocking_filter_idc = r.ue()?;
            if disable_deblocking_filter_idc > 2 {
                return Err(SliceHeaderError::DisableDeblockingFilterIdcOutOfRange(
                    disable_deblocking_filter_idc,
                ));
            }
            if disable_deblocking_filter_idc != 1 {
                slice_alpha_c0_offset_div2 = r.se()?;
                if !(-6..=6).contains(&slice_alpha_c0_offset_div2) {
                    return Err(SliceHeaderError::SliceAlphaC0OffsetDiv2OutOfRange(
                        slice_alpha_c0_offset_div2,
                    ));
                }
                slice_beta_offset_div2 = r.se()?;
                if !(-6..=6).contains(&slice_beta_offset_div2) {
                    return Err(SliceHeaderError::SliceBetaOffsetDiv2OutOfRange(
                        slice_beta_offset_div2,
                    ));
                }
            }
        }

        // §7.3.3 — slice_group_change_cycle u(v) when FMO map types 3..=5.
        let mut slice_group_change_cycle: u32 = 0;
        if pps.num_slice_groups_minus1 > 0 && is_changing_map_type(pps) {
            // §7.4.3 eq. (7-37): bits = Ceil(Log2(PicSizeInMapUnits /
            // SliceGroupChangeRate + 1)).
            let pic_size_in_map_units = sps.pic_width_in_mbs() * sps.pic_height_in_map_units();
            let change_rate = slice_group_change_rate(pps).max(1);
            // Division is integer division, matching the spec's "/".
            let bits = ceil_log2(pic_size_in_map_units / change_rate + 1);
            slice_group_change_cycle = if bits == 0 { 0 } else { r.u(bits)? };
        }

        let cursor = r.position();
        Ok((
            SliceHeader {
                first_mb_in_slice,
                slice_type_raw,
                slice_type,
                all_slices_same_type,
                pic_parameter_set_id,
                colour_plane_id,
                frame_num,
                field_pic_flag,
                bottom_field_flag,
                idr_pic_id,
                pic_order_cnt_lsb,
                delta_pic_order_cnt_bottom,
                delta_pic_order_cnt,
                redundant_pic_cnt,
                direct_spatial_mv_pred_flag,
                num_ref_idx_active_override_flag,
                num_ref_idx_l0_active_minus1,
                num_ref_idx_l1_active_minus1,
                ref_pic_list_modification,
                pred_weight_table,
                dec_ref_pic_marking,
                cabac_init_idc,
                slice_qp_delta,
                sp_for_switch_flag,
                slice_qs_delta,
                disable_deblocking_filter_idc,
                slice_alpha_c0_offset_div2,
                slice_beta_offset_div2,
                slice_group_change_cycle,
            },
            cursor,
        ))
    }

    /// §7.4.3 — `MbaffFrameFlag = mb_adaptive_frame_field_flag && !field_pic_flag`.
    pub fn mbaff_frame_flag(&self, sps: &Sps) -> bool {
        sps.mb_adaptive_frame_field_flag && !self.field_pic_flag
    }
}

/// §7.3.3.1 — parse the `ref_pic_list_modification()` sub-structure.
fn parse_ref_pic_list_modification(
    r: &mut BitReader<'_>,
    slice_type: &SliceType,
) -> Result<RefPicListModification, SliceHeaderError> {
    let mut result = RefPicListModification::default();
    // §7.3.3.1 — list 0 loop when slice_type % 5 != 2 && != 4
    // (i.e. slice has list 0 prediction: P, SP, B).
    if slice_type.has_list_0() {
        let flag_l0 = r.u(1)? == 1;
        if flag_l0 {
            result.modifications_l0 = parse_mod_loop(r)?;
        }
    }
    // §7.3.3.1 — list 1 loop for B slices (slice_type % 5 == 1).
    if slice_type.has_list_1() {
        let flag_l1 = r.u(1)? == 1;
        if flag_l1 {
            result.modifications_l1 = parse_mod_loop(r)?;
        }
    }
    Ok(result)
}

/// §7.3.3.1 — the inner `do { modification_of_pic_nums_idc ... } while
/// (idc != 3)` loop. Returns the decoded ops, *not* including the
/// terminator (idc == 3).
fn parse_mod_loop(
    r: &mut BitReader<'_>,
) -> Result<Vec<RefPicListModificationOp>, SliceHeaderError> {
    let mut ops = Vec::new();
    loop {
        let idc = r.ue()?;
        match idc {
            0 => {
                let abs_diff = r.ue()?;
                ops.push(RefPicListModificationOp::Subtract(abs_diff));
            }
            1 => {
                let abs_diff = r.ue()?;
                ops.push(RefPicListModificationOp::Add(abs_diff));
            }
            2 => {
                let long_term_pic_num = r.ue()?;
                ops.push(RefPicListModificationOp::LongTerm(long_term_pic_num));
            }
            3 => break,
            _ => return Err(SliceHeaderError::ModOfPicNumsIdcOutOfRange(idc)),
        }
    }
    Ok(ops)
}

/// §7.3.3.2 — parse the `pred_weight_table()` sub-structure.
fn parse_pred_weight_table(
    r: &mut BitReader<'_>,
    slice_type: &SliceType,
    num_ref_idx_l0_active_minus1: u32,
    num_ref_idx_l1_active_minus1: u32,
    chroma_array_type: u32,
) -> Result<PredWeightTable, SliceHeaderError> {
    let luma_log2_weight_denom = r.ue()?;
    if luma_log2_weight_denom > 7 {
        return Err(SliceHeaderError::LumaLog2WeightDenomOutOfRange(
            luma_log2_weight_denom,
        ));
    }
    let chroma_log2_weight_denom = if chroma_array_type != 0 {
        let v = r.ue()?;
        if v > 7 {
            return Err(SliceHeaderError::ChromaLog2WeightDenomOutOfRange(v));
        }
        v
    } else {
        0
    };

    let (luma_weights_l0, chroma_weights_l0) =
        parse_weight_list(r, num_ref_idx_l0_active_minus1, chroma_array_type)?;

    // §7.3.3.2 — list 1 branch only for B slices (slice_type % 5 == 1).
    let (luma_weights_l1, chroma_weights_l1) = if slice_type.has_list_1() {
        parse_weight_list(r, num_ref_idx_l1_active_minus1, chroma_array_type)?
    } else {
        (Vec::new(), Vec::new())
    };

    Ok(PredWeightTable {
        luma_log2_weight_denom,
        chroma_log2_weight_denom,
        luma_weights_l0,
        chroma_weights_l0,
        luma_weights_l1,
        chroma_weights_l1,
    })
}

/// §7.3.3.2 — one pass of the `for (i = 0; i <= num_ref_idx_lX_active_minus1; i++)`
/// loop, covering both the luma and chroma per-entry arrays.
#[allow(clippy::type_complexity)]
fn parse_weight_list(
    r: &mut BitReader<'_>,
    num_ref_idx_minus1: u32,
    chroma_array_type: u32,
) -> Result<(Vec<Option<(i32, i32)>>, Vec<Option<[(i32, i32); 2]>>), SliceHeaderError> {
    let count = num_ref_idx_minus1 as usize + 1;
    let mut luma = Vec::with_capacity(count);
    let mut chroma = Vec::with_capacity(if chroma_array_type != 0 { count } else { 0 });
    for _ in 0..count {
        let luma_flag = r.u(1)? == 1;
        luma.push(if luma_flag {
            let w = r.se()?;
            let o = r.se()?;
            Some((w, o))
        } else {
            None
        });
        if chroma_array_type != 0 {
            let chroma_flag = r.u(1)? == 1;
            if chroma_flag {
                let wcb = r.se()?;
                let ocb = r.se()?;
                let wcr = r.se()?;
                let ocr = r.se()?;
                chroma.push(Some([(wcb, ocb), (wcr, ocr)]));
            } else {
                chroma.push(None);
            }
        }
    }
    Ok((luma, chroma))
}

/// §7.3.3.3 — parse `dec_ref_pic_marking()`.
fn parse_dec_ref_pic_marking(
    r: &mut BitReader<'_>,
    idr_pic_flag: bool,
) -> Result<DecRefPicMarking, SliceHeaderError> {
    if idr_pic_flag {
        let no_output_of_prior_pics_flag = r.u(1)? == 1;
        let long_term_reference_flag = r.u(1)? == 1;
        Ok(DecRefPicMarking {
            no_output_of_prior_pics_flag,
            long_term_reference_flag,
            adaptive_marking: None,
        })
    } else {
        let adaptive = r.u(1)? == 1;
        let adaptive_marking = if adaptive {
            let mut ops = Vec::new();
            loop {
                // §7.3.3.3 — memory_management_control_operation ue(v).
                let mmco = r.ue()?;
                match mmco {
                    0 => break,
                    1 => {
                        let diff = r.ue()?;
                        ops.push(MmcoOp::MarkShortTermUnused(diff));
                    }
                    2 => {
                        let ltpn = r.ue()?;
                        ops.push(MmcoOp::MarkLongTermUnused(ltpn));
                    }
                    3 => {
                        let diff = r.ue()?;
                        let ltfi = r.ue()?;
                        ops.push(MmcoOp::AssignLongTerm(diff, ltfi));
                    }
                    4 => {
                        let max = r.ue()?;
                        ops.push(MmcoOp::SetMaxLongTermIdx(max));
                    }
                    5 => {
                        ops.push(MmcoOp::MarkAllUnused);
                    }
                    6 => {
                        let ltfi = r.ue()?;
                        ops.push(MmcoOp::AssignCurrentLongTerm(ltfi));
                    }
                    _ => return Err(SliceHeaderError::MmcoOutOfRange(mmco)),
                }
            }
            Some(ops)
        } else {
            None
        };
        Ok(DecRefPicMarking {
            no_output_of_prior_pics_flag: false,
            long_term_reference_flag: false,
            adaptive_marking,
        })
    }
}

/// §7.4.3 — true when the active PPS uses slice_group_map_type 3, 4, or 5.
fn is_changing_map_type(pps: &Pps) -> bool {
    matches!(
        pps.slice_group_map,
        Some(crate::pps::SliceGroupMap::Changing { .. })
    )
}

/// §7.4.2.2 — `SliceGroupChangeRate = slice_group_change_rate_minus1 + 1`
/// when the PPS uses a Changing FMO map; returns 1 as a safe default
/// otherwise (the bit-width formula uses 1 as the divisor floor, and
/// callers only invoke this when `is_changing_map_type` is true).
fn slice_group_change_rate(pps: &Pps) -> u32 {
    match &pps.slice_group_map {
        Some(crate::pps::SliceGroupMap::Changing {
            change_rate_minus1, ..
        }) => *change_rate_minus1 + 1,
        _ => 1,
    }
}

/// `Ceil(Log2(n))` for `n >= 1`. Same helper as in pps.rs — duplicated
/// here to avoid exposing a crate-wide util module.
fn ceil_log2(n: u32) -> u32 {
    if n <= 1 {
        0
    } else {
        32 - (n - 1).leading_zeros()
    }
}

