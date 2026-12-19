//! §7.3.2.1.3 — Subset sequence parameter set RBSP parsing.
//!
//! A subset SPS (NAL unit type 15) wraps an ordinary
//! `seq_parameter_set_data()` body (§7.3.2.1.1, shared with
//! [`crate::sps::Sps`]) followed by a per-profile extension structure:
//!
//! * `profile_idc ∈ {83, 86}` — `seq_parameter_set_svc_extension()`
//!   (§F.7.3.2.1.4) and the optional `svc_vui_parameters_extension()`
//!   (§F.14.1). Fully parsed here, surfaced as
//!   [`SubsetSpsExtension::Svc`].
//! * `profile_idc ∈ {118, 128, 134}` —
//!   `seq_parameter_set_mvc_extension()` (§G.7.3.2.1.4) and the
//!   optional `mvc_vui_parameters_extension()` (§G.14.1). Fully
//!   parsed here.
//! * `profile_idc ∈ {138, 135}` — `seq_parameter_set_mvcd_extension()`
//!   (§H.7.3.2.1.4) and the optional `mvcd_vui_parameters_extension()`
//!   (§H.14.1) + texture `mvc_vui_parameters_extension()` (§G.14.1).
//!   Fully parsed here, surfaced as [`SubsetSpsExtension::Mvcd`].
//! * `profile_idc == 139` — MVCD + `seq_parameter_set_3davc_extension()`
//!   (Annex I). The trailing 3D-AVC body is not parsed yet, so the
//!   leading MVCD half is left unparsed too (the RBSP tail can't be
//!   located); surfaced as [`SubsetSpsExtension::Mvcd3dNotParsed`].
//!
//! Per §7.4.1.2.1, subset sequence parameter sets use a
//! `seq_parameter_set_id` value space *separate* from that of ordinary
//! sequence parameter sets — [`crate::decoder::Decoder`] stores them in
//! their own table.
//!
//! Semantics references used for range checks:
//!   * §7.4.2.1.3 — subset SPS RBSP semantics (`bit_equal_to_one`,
//!     `additional_extension2_flag`).
//!   * §G.7.4.2.1.4 — MVC extension semantics (all `0..=1023` view-id
//!     bounds, the `Min(15, num_views_minus1)` inter-view reference
//!     count cap, `num_level_values_signalled_minus1 ≤ 63`, the
//!     `{4, 8, 12}` grid-position constraint, and the
//!     `default_grid_position_flag == 1` inference rules).
//!   * §G.14.2 — MVC VUI extension semantics (`0..=1023` bounds on
//!     operation-point counts and view ids).

#[allow(unused_imports)]
use crate::prelude::*;
use crate::bitstream::{BitError, BitReader};
use crate::sps::{Sps, SpsError};
use crate::vui::{HrdParameters, VuiError};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SubsetSpsError {
    #[error("bitstream read failed: {0}")]
    Bitstream(#[from] BitError),
    #[error("seq_parameter_set_data parse failed: {0}")]
    Sps(#[from] SpsError),
    /// §G.14.1 — the embedded `hrd_parameters()` structures reuse the
    /// §E.1.2 parser.
    #[error("embedded hrd_parameters parse failed: {0}")]
    Hrd(#[from] VuiError),
    /// §7.4.2.1.3 — "bit_equal_to_one shall be equal to 1".
    #[error("bit_equal_to_one is 0")]
    BitEqualToOneViolated,
    /// §G.7.4.2.1.4 — `num_views_minus1` in 0..=1023. Checked before
    /// allocating any per-view storage (anti-OOM gate).
    #[error("num_views_minus1 out of range (got {0}, max 1023)")]
    NumViewsOutOfRange(u32),
    /// §G.7.4.2.1.4 — `view_id[i]` in 0..=1023.
    #[error("view_id[{i}] out of range (got {value}, max 1023)")]
    ViewIdOutOfRange { i: usize, value: u32 },
    /// §G.7.4.2.1.4 — `num_anchor_refs_lX[i]` /
    /// `num_non_anchor_refs_lX[i]` "shall not be greater than
    /// Min( 15, num_views_minus1 )". Checked before allocating the
    /// reference list.
    #[error(
        "num_{kind}_refs_l{list}[{i}] out of range (got {value}, max {max} = Min(15, num_views_minus1))"
    )]
    NumInterViewRefsOutOfRange {
        /// `"anchor"` or `"non_anchor"`.
        kind: &'static str,
        list: u8,
        i: usize,
        value: u32,
        max: u32,
    },
    /// §G.7.4.2.1.4 — `anchor_ref_lX[i][j]` / `non_anchor_ref_lX[i][j]`
    /// in 0..=1023.
    #[error("{kind}_ref_l{list}[{i}][{j}] out of range (got {value}, max 1023)")]
    InterViewRefOutOfRange {
        /// `"anchor"` or `"non_anchor"`.
        kind: &'static str,
        list: u8,
        i: usize,
        j: usize,
        value: u32,
    },
    /// §G.7.4.2.1.4 — `num_level_values_signalled_minus1` in 0..=63.
    #[error("num_level_values_signalled_minus1 out of range (got {0}, max 63)")]
    NumLevelValuesOutOfRange(u32),
    /// §G.7.4.2.1.4 — `num_applicable_ops_minus1[i]` in 0..=1023.
    #[error("num_applicable_ops_minus1[{i}] out of range (got {value}, max 1023)")]
    NumApplicableOpsOutOfRange { i: usize, value: u32 },
    /// §G.7.4.2.1.4 — `applicable_op_num_target_views_minus1[i][j]` in
    /// 0..=1023.
    #[error("applicable_op_num_target_views_minus1[{i}][{j}] out of range (got {value}, max 1023)")]
    NumTargetViewsOutOfRange { i: usize, j: usize, value: u32 },
    /// §G.7.4.2.1.4 — `applicable_op_target_view_id[i][j][k]` in
    /// 0..=1023.
    #[error("applicable_op_target_view_id[{i}][{j}][{k}] out of range (got {value}, max 1023)")]
    TargetViewIdOutOfRange {
        i: usize,
        j: usize,
        k: usize,
        value: u32,
    },
    /// §G.7.4.2.1.4 — `applicable_op_num_views_minus1[i][j]` in 0..=1023.
    #[error("applicable_op_num_views_minus1[{i}][{j}] out of range (got {value}, max 1023)")]
    OpNumViewsOutOfRange { i: usize, j: usize, value: u32 },
    /// §G.7.4.2.1.4 — each of `view0_grid_position_x` /
    /// `view0_grid_position_y` / `view1_grid_position_x` /
    /// `view1_grid_position_y` "shall be equal to 4, 8 or 12".
    #[error("{field} must be 4, 8 or 12 (got {value})")]
    GridPositionInvalid { field: &'static str, value: u8 },
    /// §G.14.2 — `vui_mvc_num_ops_minus1` in 0..=1023.
    #[error("vui_mvc_num_ops_minus1 out of range (got {0}, max 1023)")]
    VuiNumOpsOutOfRange(u32),
    /// §G.14.2 — `vui_mvc_num_target_output_views_minus1[i]` in 0..=1023.
    #[error("vui_mvc_num_target_output_views_minus1[{i}] out of range (got {value}, max 1023)")]
    VuiNumTargetOutputViewsOutOfRange { i: usize, value: u32 },
    /// §G.14.2 — `vui_mvc_view_id[i][j]` in 0..=1023.
    #[error("vui_mvc_view_id[{i}][{j}] out of range (got {value}, max 1023)")]
    VuiViewIdOutOfRange { i: usize, j: usize, value: u32 },
    /// §F.7.4.2.1.4 — `extended_spatial_scalability_idc` "shall be in the
    /// range of 0 to 2, inclusive". The u(2) read can yield 3.
    #[error("extended_spatial_scalability_idc out of range (got {0}, max 2)")]
    ExtendedSpatialScalabilityIdcOutOfRange(u32),
    /// §F.7.4.2.1.4 — `chroma_phase_y_plus1` /
    /// `seq_ref_layer_chroma_phase_y_plus1` "shall be in the range of 0
    /// to 2, inclusive". The u(2) read can yield 3.
    #[error("{field} out of range (got {value}, max 2)")]
    ChromaPhaseYOutOfRange {
        /// `"chroma_phase_y_plus1"` or
        /// `"seq_ref_layer_chroma_phase_y_plus1"`.
        field: &'static str,
        value: u32,
    },
    /// §F.14.2 — `vui_ext_num_entries_minus1` in 0..=1023. Checked
    /// before allocating any per-entry storage (anti-OOM gate).
    #[error("vui_ext_num_entries_minus1 out of range (got {0}, max 1023)")]
    VuiExtNumEntriesOutOfRange(u32),
    /// §H.7.4.2.1.4 — `applicable_op_num_texture_views_minus1[i][j]` in
    /// 0..=1023.
    #[error(
        "applicable_op_num_texture_views_minus1[{i}][{j}] out of range (got {value}, max 1023)"
    )]
    OpNumTextureViewsOutOfRange { i: usize, j: usize, value: u32 },
    /// §H.7.4.2.1.4 — `applicable_op_num_depth_views[i][j]` in 0..=1023
    /// (the semantics name it `applicable_op_num_depth_views_minus1`, but
    /// the §H.7.3.2.1.4 syntax reads `applicable_op_num_depth_views`
    /// directly as `ue(v)`).
    #[error("applicable_op_num_depth_views[{i}][{j}] out of range (got {value}, max 1023)")]
    OpNumDepthViewsOutOfRange { i: usize, j: usize, value: u32 },
    /// §H.14.2 — `vui_mvcd_num_ops_minus1` in 0..=1023.
    #[error("vui_mvcd_num_ops_minus1 out of range (got {0}, max 1023)")]
    VuiMvcdNumOpsOutOfRange(u32),
    /// §H.14.2 — `vui_mvcd_num_target_output_views_minus1[i]` in 0..=1023.
    #[error("vui_mvcd_num_target_output_views_minus1[{i}] out of range (got {value}, max 1023)")]
    VuiMvcdNumTargetOutputViewsOutOfRange { i: usize, value: u32 },
    /// §H.14.2 — `vui_mvcd_view_id[i][j]` in 0..=1023.
    #[error("vui_mvcd_view_id[{i}][{j}] out of range (got {value}, max 1023)")]
    VuiMvcdViewIdOutOfRange { i: usize, j: usize, value: u32 },
}

/// §G.7.3.2.1.4 — the per-view inter-view dependency lists, indexed by
/// view order index (VOIdx). The syntax only signals entries for
/// `i ∈ 1..=num_views_minus1`; VOIdx 0 (the base view) carries no
/// inter-view references — §G.7.4.2.1.4 pins
/// `num_anchor_refs_lX[0] == 0` and `num_non_anchor_refs_lX[0] == 0` —
/// so its entry here is always four empty lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MvcViewDependency {
    /// `anchor_ref_l0[i][..]` — view_id values (0..=1023) of the view
    /// components available for inter-view prediction in the initial
    /// RefPicList0 when decoding *anchor* view components with this
    /// VOIdx (§G.8.2.1).
    pub anchor_refs_l0: Vec<u16>,
    /// `anchor_ref_l1[i][..]` — RefPicList1 counterpart.
    pub anchor_refs_l1: Vec<u16>,
    /// `non_anchor_ref_l0[i][..]` — RefPicList0 inter-view references
    /// when decoding *non-anchor* view components with this VOIdx.
    pub non_anchor_refs_l0: Vec<u16>,
    /// `non_anchor_ref_l1[i][..]` — RefPicList1 counterpart.
    pub non_anchor_refs_l1: Vec<u16>,
}

/// §G.7.3.2.1.4 — one operation point to which a signalled
/// `level_idc[i]` applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcApplicableOp {
    /// `applicable_op_temporal_id[i][j]` — u(3).
    pub temporal_id: u8,
    /// `applicable_op_target_view_id[i][j][..]` — the target output
    /// views of this operation point (each 0..=1023).
    pub target_view_ids: Vec<u16>,
    /// `applicable_op_num_views_minus1[i][j]` — plus 1 is the number of
    /// views required to decode the target output views (including the
    /// views they transitively depend on, per the §G.8.5 sub-bitstream
    /// extraction process).
    pub num_views_minus1: u16,
}

/// §G.7.3.2.1.4 — one signalled level value and the operation points it
/// applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcLevelValue {
    /// `level_idc[i]` — u(8).
    pub level_idc: u8,
    /// One entry per `j ∈ 0..=num_applicable_ops_minus1[i]`.
    pub applicable_ops: Vec<MvcApplicableOp>,
}

/// §G.7.3.2.1.4 — the trailing MFC (frame-compatible) block, present
/// only when `profile_idc == 134` (MFC High).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MfcExtension {
    /// `mfc_format_idc` — u(6). Table G-1: 0 = base view side-by-side
    /// (non-base view inferred top-bottom), 1 = base view top-bottom
    /// (non-base view inferred side-by-side). Values 2..=63 are
    /// reserved; §G.7.4.2.1.4 directs decoders to ignore the coded
    /// video sequence when the value is greater than 1, so the parser
    /// stores the raw value rather than rejecting.
    pub mfc_format_idc: u8,
    /// `default_grid_position_flag` — present only when
    /// `mfc_format_idc ∈ {0, 1}`.
    pub default_grid_position_flag: Option<bool>,
    /// `(view0_grid_position_x, view0_grid_position_y,
    /// view1_grid_position_x, view1_grid_position_y)` — present only
    /// when `default_grid_position_flag == 0`; each constrained to
    /// {4, 8, 12} by §G.7.4.2.1.4.
    pub explicit_grid_position: Option<(u8, u8, u8, u8)>,
    /// `rpu_filter_enabled_flag` — 1: down/upsampling filter processes
    /// generate inter-view prediction references; 0: all their sample
    /// values are set equal to 128.
    pub rpu_filter_enabled_flag: bool,
    /// `rpu_field_processing_flag` — present only when
    /// `frame_mbs_only_flag == 0`. Use
    /// [`MfcExtension::rpu_field_processing`] for the §G.7.4.2.1.4
    /// inferred semantic value.
    pub rpu_field_processing_flag: Option<bool>,
}

impl MfcExtension {
    /// §G.7.4.2.1.4 — the effective `(view0_grid_position_x,
    /// view0_grid_position_y, view1_grid_position_x,
    /// view1_grid_position_y)` quadruple: the explicit values when
    /// `default_grid_position_flag == 0`, otherwise the inferred set
    /// (`mfc_format_idc == 0` → (4, 8, 12, 8); `mfc_format_idc == 1` →
    /// (8, 4, 8, 12)). `None` when `mfc_format_idc` is a reserved value
    /// (2..=63), for which no grid position is defined.
    pub fn grid_positions(&self) -> Option<(u8, u8, u8, u8)> {
        if let Some(explicit) = self.explicit_grid_position {
            return Some(explicit);
        }
        match (self.default_grid_position_flag, self.mfc_format_idc) {
            (Some(true), 0) => Some((4, 8, 12, 8)),
            (Some(true), 1) => Some((8, 4, 8, 12)),
            _ => None,
        }
    }

    /// §G.7.4.2.1.4 — "When not present, the value of
    /// rpu_field_processing_flag is inferred to be equal to 0."
    pub fn rpu_field_processing(&self) -> bool {
        self.rpu_field_processing_flag.unwrap_or(false)
    }
}

/// §G.7.3.2.1.4 — `seq_parameter_set_mvc_extension()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpsMvcExtension {
    /// `view_id[i]` for `i ∈ 0..=num_views_minus1` — the view_id of the
    /// view with VOIdx equal to `i` (each 0..=1023). The vector length
    /// is `num_views_minus1 + 1`.
    pub view_ids: Vec<u16>,
    /// Inter-view dependency lists, one entry per VOIdx (same length as
    /// `view_ids`; index 0 is always empty — see
    /// [`MvcViewDependency`]).
    pub view_dependencies: Vec<MvcViewDependency>,
    /// `level_idc[i]` + operation points, one entry per
    /// `i ∈ 0..=num_level_values_signalled_minus1`.
    pub level_values: Vec<MvcLevelValue>,
    /// The `profile_idc == 134` MFC tail; `None` for profiles 118/128.
    pub mfc: Option<MfcExtension>,
}

impl SpsMvcExtension {
    /// `num_views_minus1 + 1` — the maximum number of coded views in
    /// the coded video sequence (§G.7.4.2.1.4 NOTE 2: the actual number
    /// of views present may be less).
    pub fn num_views(&self) -> usize {
        self.view_ids.len()
    }

    /// §G.7.3.2.1.4 — parse from the current cursor position.
    /// `profile_idc` selects the trailing MFC block (134 only) and
    /// `frame_mbs_only_flag` gates `rpu_field_processing_flag` inside
    /// it.
    pub fn parse(
        r: &mut BitReader<'_>,
        profile_idc: u8,
        frame_mbs_only_flag: bool,
    ) -> Result<Self, SubsetSpsError> {
        // §G.7.4.2.1.4 — num_views_minus1 in 0..=1023; checked before
        // any allocation sized from it.
        let num_views_minus1 = r.ue()?;
        if num_views_minus1 > 1023 {
            return Err(SubsetSpsError::NumViewsOutOfRange(num_views_minus1));
        }
        let num_views = num_views_minus1 as usize + 1;

        let mut view_ids = Vec::with_capacity(num_views);
        for i in 0..num_views {
            let value = r.ue()?;
            if value > 1023 {
                return Err(SubsetSpsError::ViewIdOutOfRange { i, value });
            }
            view_ids.push(value as u16);
        }

        // §G.7.4.2.1.4 — the per-list reference count cap
        // Min( 15, num_views_minus1 ).
        let max_refs = num_views_minus1.min(15);
        let mut view_dependencies = vec![MvcViewDependency::default(); num_views];
        // First loop: anchor references for i ∈ 1..=num_views_minus1.
        for (i, dep) in view_dependencies.iter_mut().enumerate().skip(1) {
            dep.anchor_refs_l0 = parse_inter_view_ref_list(r, "anchor", 0, i, max_refs)?;
            dep.anchor_refs_l1 = parse_inter_view_ref_list(r, "anchor", 1, i, max_refs)?;
        }
        // Second loop: non-anchor references for i ∈ 1..=num_views_minus1.
        for (i, dep) in view_dependencies.iter_mut().enumerate().skip(1) {
            dep.non_anchor_refs_l0 = parse_inter_view_ref_list(r, "non_anchor", 0, i, max_refs)?;
            dep.non_anchor_refs_l1 = parse_inter_view_ref_list(r, "non_anchor", 1, i, max_refs)?;
        }

        // §G.7.4.2.1.4 — num_level_values_signalled_minus1 in 0..=63.
        let num_level_values_minus1 = r.ue()?;
        if num_level_values_minus1 > 63 {
            return Err(SubsetSpsError::NumLevelValuesOutOfRange(
                num_level_values_minus1,
            ));
        }
        let mut level_values = Vec::with_capacity(num_level_values_minus1 as usize + 1);
        for i in 0..=num_level_values_minus1 as usize {
            let level_idc = r.u(8)? as u8;
            // §G.7.4.2.1.4 — num_applicable_ops_minus1[i] in 0..=1023.
            let num_ops_minus1 = r.ue()?;
            if num_ops_minus1 > 1023 {
                return Err(SubsetSpsError::NumApplicableOpsOutOfRange {
                    i,
                    value: num_ops_minus1,
                });
            }
            let mut applicable_ops = Vec::with_capacity(num_ops_minus1 as usize + 1);
            for j in 0..=num_ops_minus1 as usize {
                let temporal_id = r.u(3)? as u8;
                // §G.7.4.2.1.4 —
                // applicable_op_num_target_views_minus1[i][j] in 0..=1023.
                let num_target_views_minus1 = r.ue()?;
                if num_target_views_minus1 > 1023 {
                    return Err(SubsetSpsError::NumTargetViewsOutOfRange {
                        i,
                        j,
                        value: num_target_views_minus1,
                    });
                }
                let mut target_view_ids = Vec::with_capacity(num_target_views_minus1 as usize + 1);
                for k in 0..=num_target_views_minus1 as usize {
                    let value = r.ue()?;
                    if value > 1023 {
                        return Err(SubsetSpsError::TargetViewIdOutOfRange { i, j, k, value });
                    }
                    target_view_ids.push(value as u16);
                }
                // §G.7.4.2.1.4 — applicable_op_num_views_minus1[i][j]
                // in 0..=1023.
                let op_num_views_minus1 = r.ue()?;
                if op_num_views_minus1 > 1023 {
                    return Err(SubsetSpsError::OpNumViewsOutOfRange {
                        i,
                        j,
                        value: op_num_views_minus1,
                    });
                }
                applicable_ops.push(MvcApplicableOp {
                    temporal_id,
                    target_view_ids,
                    num_views_minus1: op_num_views_minus1 as u16,
                });
            }
            level_values.push(MvcLevelValue {
                level_idc,
                applicable_ops,
            });
        }

        // §G.7.3.2.1.4 — the MFC tail rides only on profile_idc 134.
        let mfc = if profile_idc == 134 {
            let mfc_format_idc = r.u(6)? as u8;
            let mut default_grid_position_flag = None;
            let mut explicit_grid_position = None;
            if mfc_format_idc == 0 || mfc_format_idc == 1 {
                let flag = r.u(1)? == 1;
                default_grid_position_flag = Some(flag);
                if !flag {
                    let v0x = read_grid_position(r, "view0_grid_position_x")?;
                    let v0y = read_grid_position(r, "view0_grid_position_y")?;
                    let v1x = read_grid_position(r, "view1_grid_position_x")?;
                    let v1y = read_grid_position(r, "view1_grid_position_y")?;
                    explicit_grid_position = Some((v0x, v0y, v1x, v1y));
                }
            }
            let rpu_filter_enabled_flag = r.u(1)? == 1;
            let rpu_field_processing_flag = if !frame_mbs_only_flag {
                Some(r.u(1)? == 1)
            } else {
                None
            };
            Some(MfcExtension {
                mfc_format_idc,
                default_grid_position_flag,
                explicit_grid_position,
                rpu_filter_enabled_flag,
                rpu_field_processing_flag,
            })
        } else {
            None
        };

        Ok(SpsMvcExtension {
            view_ids,
            view_dependencies,
            level_values,
            mfc,
        })
    }
}

/// §G.7.3.2.1.4 — one `num_*_refs_lX[i]` count + its `*_ref_lX[i][j]`
/// list, with the §G.7.4.2.1.4 `Min(15, num_views_minus1)` count cap
/// and the 0..=1023 view-id range check.
fn parse_inter_view_ref_list(
    r: &mut BitReader<'_>,
    kind: &'static str,
    list: u8,
    i: usize,
    max_refs: u32,
) -> Result<Vec<u16>, SubsetSpsError> {
    let count = r.ue()?;
    if count > max_refs {
        return Err(SubsetSpsError::NumInterViewRefsOutOfRange {
            kind,
            list,
            i,
            value: count,
            max: max_refs,
        });
    }
    let mut refs = Vec::with_capacity(count as usize);
    for j in 0..count as usize {
        let value = r.ue()?;
        if value > 1023 {
            return Err(SubsetSpsError::InterViewRefOutOfRange {
                kind,
                list,
                i,
                j,
                value,
            });
        }
        refs.push(value as u16);
    }
    Ok(refs)
}

/// §G.7.4.2.1.4 — read one u(4) grid-position field and enforce the
/// "shall be equal to 4, 8 or 12" constraint.
fn read_grid_position(r: &mut BitReader<'_>, field: &'static str) -> Result<u8, SubsetSpsError> {
    let value = r.u(4)? as u8;
    if !matches!(value, 4 | 8 | 12) {
        return Err(SubsetSpsError::GridPositionInvalid { field, value });
    }
    Ok(value)
}

/// §G.14.1 — the per-operation-point timing triple, mirroring the
/// §E.2.1 `timing_info` semantics for the sub-bitstream extracted at
/// this operation point (§G.14.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcVuiTimingInfo {
    /// `vui_mvc_num_units_in_tick[i]` — u(32).
    pub num_units_in_tick: u32,
    /// `vui_mvc_time_scale[i]` — u(32).
    pub time_scale: u32,
    /// `vui_mvc_fixed_frame_rate_flag[i]` — u(1).
    pub fixed_frame_rate_flag: bool,
}

/// §G.14.1 — one operation point inside
/// `mvc_vui_parameters_extension()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcVuiOp {
    /// `vui_mvc_temporal_id[i]` — u(3); the maximum temporal_id of all
    /// VCL NAL units in this operation point's representation.
    pub temporal_id: u8,
    /// `vui_mvc_view_id[i][..]` — the target output views (each
    /// 0..=1023).
    pub target_output_view_ids: Vec<u16>,
    /// Present when `vui_mvc_timing_info_present_flag[i] == 1`.
    pub timing_info: Option<MvcVuiTimingInfo>,
    /// Present when `vui_mvc_nal_hrd_parameters_present_flag[i] == 1`.
    pub nal_hrd_parameters: Option<HrdParameters>,
    /// Present when `vui_mvc_vcl_hrd_parameters_present_flag[i] == 1`.
    pub vcl_hrd_parameters: Option<HrdParameters>,
    /// `vui_mvc_low_delay_hrd_flag[i]` — present only when one of the
    /// two HRD blocks is.
    pub low_delay_hrd_flag: Option<bool>,
    /// `vui_mvc_pic_struct_present_flag[i]` — u(1).
    pub pic_struct_present_flag: bool,
}

/// §G.14.1 — `mvc_vui_parameters_extension()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcVuiParametersExtension {
    /// One entry per `i ∈ 0..=vui_mvc_num_ops_minus1`.
    pub ops: Vec<MvcVuiOp>,
}

impl MvcVuiParametersExtension {
    /// §G.14.1 — parse from the current cursor position.
    pub fn parse(r: &mut BitReader<'_>) -> Result<Self, SubsetSpsError> {
        // §G.14.2 — vui_mvc_num_ops_minus1 in 0..=1023; checked before
        // allocation.
        let num_ops_minus1 = r.ue()?;
        if num_ops_minus1 > 1023 {
            return Err(SubsetSpsError::VuiNumOpsOutOfRange(num_ops_minus1));
        }
        let mut ops = Vec::with_capacity(num_ops_minus1 as usize + 1);
        for i in 0..=num_ops_minus1 as usize {
            let temporal_id = r.u(3)? as u8;
            // §G.14.2 — vui_mvc_num_target_output_views_minus1[i] in
            // 0..=1023.
            let num_target_views_minus1 = r.ue()?;
            if num_target_views_minus1 > 1023 {
                return Err(SubsetSpsError::VuiNumTargetOutputViewsOutOfRange {
                    i,
                    value: num_target_views_minus1,
                });
            }
            let mut target_output_view_ids =
                Vec::with_capacity(num_target_views_minus1 as usize + 1);
            for j in 0..=num_target_views_minus1 as usize {
                let value = r.ue()?;
                if value > 1023 {
                    return Err(SubsetSpsError::VuiViewIdOutOfRange { i, j, value });
                }
                target_output_view_ids.push(value as u16);
            }
            let timing_info = if r.u(1)? == 1 {
                Some(MvcVuiTimingInfo {
                    num_units_in_tick: r.u(32)?,
                    time_scale: r.u(32)?,
                    fixed_frame_rate_flag: r.u(1)? == 1,
                })
            } else {
                None
            };
            let nal_hrd_parameters = if r.u(1)? == 1 {
                Some(HrdParameters::parse(r)?)
            } else {
                None
            };
            let vcl_hrd_parameters = if r.u(1)? == 1 {
                Some(HrdParameters::parse(r)?)
            } else {
                None
            };
            let low_delay_hrd_flag = if nal_hrd_parameters.is_some() || vcl_hrd_parameters.is_some()
            {
                Some(r.u(1)? == 1)
            } else {
                None
            };
            let pic_struct_present_flag = r.u(1)? == 1;
            ops.push(MvcVuiOp {
                temporal_id,
                target_output_view_ids,
                timing_info,
                nal_hrd_parameters,
                vcl_hrd_parameters,
                low_delay_hrd_flag,
                pic_struct_present_flag,
            });
        }
        Ok(MvcVuiParametersExtension { ops })
    }
}

/// §H.7.3.2.1.4 — one entry of the per-view information loop of
/// `seq_parameter_set_mvcd_extension()`. Each VOIdx `i ∈ 0..=num_views_minus1`
/// carries a `view_id` plus two presence flags distinguishing whether a
/// texture view and/or a depth view exists for that VOIdx.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MvcdViewInfo {
    /// `view_id[i]` (0..=1023).
    pub view_id: u16,
    /// `depth_view_present_flag[i]` — when set, a depth view exists for
    /// this VOIdx and contributes one entry to `DepthViewId[]`
    /// (§H.7.4.2.1.4).
    pub depth_view_present_flag: bool,
    /// `texture_view_present_flag[i]`. §H.7.4.2.1.4 — when
    /// `depth_view_present_flag[i] == 0`, this shall be 1.
    pub texture_view_present_flag: bool,
}

/// §H.7.3.2.1.4 — one `applicable_op_target_view_id[i][j][k]` plus its
/// per-view depth / texture inclusion flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MvcdOpTargetView {
    /// `applicable_op_target_view_id[i][j][k]` (0..=1023).
    pub target_view_id: u16,
    /// `applicable_op_depth_flag[i][j][k]` — whether the depth view with
    /// this view_id is included in the j-th operation point.
    pub depth_flag: bool,
    /// `applicable_op_texture_flag[i][j][k]`. §H.7.4.2.1.4 — when
    /// `applicable_op_depth_flag` is 0, this shall be 1.
    pub texture_flag: bool,
}

/// §H.7.3.2.1.4 — one operation point to which a signalled
/// `level_idc[i]` applies (the MVCD counterpart of [`MvcApplicableOp`],
/// extended with depth/texture view counts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcdApplicableOp {
    /// `applicable_op_temporal_id[i][j]` — u(3).
    pub temporal_id: u8,
    /// `applicable_op_target_view_id[i][j][..]` + per-view depth/texture
    /// flags (length `applicable_op_num_target_views_minus1[i][j] + 1`).
    pub target_views: Vec<MvcdOpTargetView>,
    /// `applicable_op_num_texture_views_minus1[i][j]` — plus 1 is the
    /// number of texture views required to decode the target output
    /// views of this operation point.
    pub num_texture_views_minus1: u16,
    /// `applicable_op_num_depth_views[i][j]` — the number of depth views
    /// required to decode the target output views.
    pub num_depth_views: u16,
}

/// §H.7.3.2.1.4 — one signalled level value and the MVCD operation
/// points it applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcdLevelValue {
    /// `level_idc[i]` — u(8).
    pub level_idc: u8,
    /// One entry per `j ∈ 0..=num_applicable_ops_minus1[i]`.
    pub applicable_ops: Vec<MvcdApplicableOp>,
}

/// §H.7.3.2.1.4 — `seq_parameter_set_mvcd_extension()`, the Annex H
/// (MVC + depth) tail of a subset SPS for MVCD profiles
/// (`profile_idc ∈ {138, 135}`; also the leading half of the
/// `profile_idc == 139` 3D-AVC body).
///
/// §H.7.4.2.1.4 inherits the §G.7.4.2.1.4 semantics by reference, so the
/// view-id / count range bounds and the `Min(15, num_views_minus1)`
/// reference-count cap match the MVC extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpsMvcdExtension {
    /// `view_id[i]` + presence flags, one entry per VOIdx
    /// `i ∈ 0..=num_views_minus1`.
    pub views: Vec<MvcdViewInfo>,
    /// Inter-view dependency lists, one entry per VOIdx (same length as
    /// `views`). Entries are signalled only for `i ∈ 1..=num_views_minus1`
    /// with `depth_view_present_flag[i] == 1`; every other VOIdx keeps
    /// four empty lists (§H.7.3.2.1.4 — the loops are gated on
    /// `depth_view_present_flag[i]`).
    pub view_dependencies: Vec<MvcViewDependency>,
    /// `level_idc[i]` + operation points, one entry per
    /// `i ∈ 0..=num_level_values_signalled_minus1`.
    pub level_values: Vec<MvcdLevelValue>,
}

impl SpsMvcdExtension {
    /// `num_views_minus1 + 1` — the maximum number of coded views (texture
    /// + depth) in the coded video sequence.
    pub fn num_views(&self) -> usize {
        self.views.len()
    }

    /// §H.7.4.2.1.4 — `NumDepthViews`, the count of VOIdx values carrying
    /// a depth view (the number of entries pushed into `DepthViewId[]`).
    pub fn num_depth_views(&self) -> usize {
        self.views
            .iter()
            .filter(|v| v.depth_view_present_flag)
            .count()
    }

    /// §H.7.3.2.1.4 — parse from the current cursor position.
    pub fn parse(r: &mut BitReader<'_>) -> Result<Self, SubsetSpsError> {
        // §G.7.4.2.1.4 (by reference from §H.7.4.2.1.4) —
        // num_views_minus1 in 0..=1023; checked before any allocation.
        let num_views_minus1 = r.ue()?;
        if num_views_minus1 > 1023 {
            return Err(SubsetSpsError::NumViewsOutOfRange(num_views_minus1));
        }
        let num_views = num_views_minus1 as usize + 1;

        // First loop: view_id + depth/texture presence flags per VOIdx.
        let mut views = Vec::with_capacity(num_views);
        for i in 0..num_views {
            let view_id = r.ue()?;
            if view_id > 1023 {
                return Err(SubsetSpsError::ViewIdOutOfRange { i, value: view_id });
            }
            let depth_view_present_flag = r.u(1)? == 1;
            let texture_view_present_flag = r.u(1)? == 1;
            views.push(MvcdViewInfo {
                view_id: view_id as u16,
                depth_view_present_flag,
                texture_view_present_flag,
            });
        }

        // §G.7.4.2.1.4 — the per-list reference count cap
        // Min( 15, num_views_minus1 ).
        let max_refs = num_views_minus1.min(15);
        let mut view_dependencies = vec![MvcViewDependency::default(); num_views];
        // §H.7.3.2.1.4 — the anchor + non-anchor reference loops run for
        // i ∈ 1..=num_views_minus1 but only when depth_view_present_flag[i]
        // is set (unlike §G's MVC body, which signals them for every i).
        for (i, dep) in view_dependencies.iter_mut().enumerate().skip(1) {
            if views[i].depth_view_present_flag {
                dep.anchor_refs_l0 = parse_inter_view_ref_list(r, "anchor", 0, i, max_refs)?;
                dep.anchor_refs_l1 = parse_inter_view_ref_list(r, "anchor", 1, i, max_refs)?;
            }
        }
        for (i, dep) in view_dependencies.iter_mut().enumerate().skip(1) {
            if views[i].depth_view_present_flag {
                dep.non_anchor_refs_l0 =
                    parse_inter_view_ref_list(r, "non_anchor", 0, i, max_refs)?;
                dep.non_anchor_refs_l1 =
                    parse_inter_view_ref_list(r, "non_anchor", 1, i, max_refs)?;
            }
        }

        // §G.7.4.2.1.4 — num_level_values_signalled_minus1 in 0..=63.
        let num_level_values_minus1 = r.ue()?;
        if num_level_values_minus1 > 63 {
            return Err(SubsetSpsError::NumLevelValuesOutOfRange(
                num_level_values_minus1,
            ));
        }
        let mut level_values = Vec::with_capacity(num_level_values_minus1 as usize + 1);
        for i in 0..=num_level_values_minus1 as usize {
            let level_idc = r.u(8)? as u8;
            // §G.7.4.2.1.4 — num_applicable_ops_minus1[i] in 0..=1023.
            let num_ops_minus1 = r.ue()?;
            if num_ops_minus1 > 1023 {
                return Err(SubsetSpsError::NumApplicableOpsOutOfRange {
                    i,
                    value: num_ops_minus1,
                });
            }
            let mut applicable_ops = Vec::with_capacity(num_ops_minus1 as usize + 1);
            for j in 0..=num_ops_minus1 as usize {
                let temporal_id = r.u(3)? as u8;
                // §G.7.4.2.1.4 —
                // applicable_op_num_target_views_minus1[i][j] in 0..=1023.
                let num_target_views_minus1 = r.ue()?;
                if num_target_views_minus1 > 1023 {
                    return Err(SubsetSpsError::NumTargetViewsOutOfRange {
                        i,
                        j,
                        value: num_target_views_minus1,
                    });
                }
                let mut target_views = Vec::with_capacity(num_target_views_minus1 as usize + 1);
                for k in 0..=num_target_views_minus1 as usize {
                    let target_view_id = r.ue()?;
                    if target_view_id > 1023 {
                        return Err(SubsetSpsError::TargetViewIdOutOfRange {
                            i,
                            j,
                            k,
                            value: target_view_id,
                        });
                    }
                    let depth_flag = r.u(1)? == 1;
                    let texture_flag = r.u(1)? == 1;
                    target_views.push(MvcdOpTargetView {
                        target_view_id: target_view_id as u16,
                        depth_flag,
                        texture_flag,
                    });
                }
                // §H.7.4.2.1.4 —
                // applicable_op_num_texture_views_minus1[i][j] in 0..=1023.
                let num_texture_views_minus1 = r.ue()?;
                if num_texture_views_minus1 > 1023 {
                    return Err(SubsetSpsError::OpNumTextureViewsOutOfRange {
                        i,
                        j,
                        value: num_texture_views_minus1,
                    });
                }
                // §H.7.4.2.1.4 — applicable_op_num_depth_views[i][j] in
                // 0..=1023.
                let num_depth_views = r.ue()?;
                if num_depth_views > 1023 {
                    return Err(SubsetSpsError::OpNumDepthViewsOutOfRange {
                        i,
                        j,
                        value: num_depth_views,
                    });
                }
                applicable_ops.push(MvcdApplicableOp {
                    temporal_id,
                    target_views,
                    num_texture_views_minus1: num_texture_views_minus1 as u16,
                    num_depth_views: num_depth_views as u16,
                });
            }
            level_values.push(MvcdLevelValue {
                level_idc,
                applicable_ops,
            });
        }

        Ok(SpsMvcdExtension {
            views,
            view_dependencies,
            level_values,
        })
    }
}

/// §H.14.1 — one operation point inside `mvcd_vui_parameters_extension()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcdVuiOp {
    /// `vui_mvcd_temporal_id[i]` — u(3).
    pub temporal_id: u8,
    /// `vui_mvcd_view_id[i][..]` + per-view depth/texture flags
    /// (length `vui_mvcd_num_target_output_views_minus1[i] + 1`).
    pub target_output_views: Vec<MvcdVuiTargetView>,
    /// Present when `vui_mvcd_timing_info_present_flag[i] == 1`.
    pub timing_info: Option<MvcVuiTimingInfo>,
    /// Present when `vui_mvcd_nal_hrd_parameters_present_flag[i] == 1`.
    pub nal_hrd_parameters: Option<HrdParameters>,
    /// Present when `vui_mvcd_vcl_hrd_parameters_present_flag[i] == 1`.
    pub vcl_hrd_parameters: Option<HrdParameters>,
    /// `vui_mvcd_low_delay_hrd_flag[i]` — present only when one of the
    /// two HRD blocks is.
    pub low_delay_hrd_flag: Option<bool>,
    /// `vui_mvcd_pic_struct_present_flag[i]` — u(1).
    pub pic_struct_present_flag: bool,
}

/// §H.14.1 — one `vui_mvcd_view_id[i][j]` plus its depth / texture
/// inclusion flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MvcdVuiTargetView {
    /// `vui_mvcd_view_id[i][j]` (0..=1023).
    pub view_id: u16,
    /// `vui_mvcd_depth_flag[i][j]`.
    pub depth_flag: bool,
    /// `vui_mvcd_texture_flag[i][j]`. §H.14.2 — when
    /// `vui_mvcd_depth_flag[i][j]` is 0, this shall be 1.
    pub texture_flag: bool,
}

/// §H.14.1 — `mvcd_vui_parameters_extension()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvcdVuiParametersExtension {
    /// One entry per `i ∈ 0..=vui_mvcd_num_ops_minus1`.
    pub ops: Vec<MvcdVuiOp>,
}

impl MvcdVuiParametersExtension {
    /// §H.14.1 — parse from the current cursor position.
    pub fn parse(r: &mut BitReader<'_>) -> Result<Self, SubsetSpsError> {
        // §H.14.2 — vui_mvcd_num_ops_minus1 in 0..=1023; checked before
        // allocation.
        let num_ops_minus1 = r.ue()?;
        if num_ops_minus1 > 1023 {
            return Err(SubsetSpsError::VuiMvcdNumOpsOutOfRange(num_ops_minus1));
        }
        let mut ops = Vec::with_capacity(num_ops_minus1 as usize + 1);
        for i in 0..=num_ops_minus1 as usize {
            let temporal_id = r.u(3)? as u8;
            // §H.14.2 — vui_mvcd_num_target_output_views_minus1[i] in
            // 0..=1023.
            let num_target_views_minus1 = r.ue()?;
            if num_target_views_minus1 > 1023 {
                return Err(SubsetSpsError::VuiMvcdNumTargetOutputViewsOutOfRange {
                    i,
                    value: num_target_views_minus1,
                });
            }
            let mut target_output_views = Vec::with_capacity(num_target_views_minus1 as usize + 1);
            for j in 0..=num_target_views_minus1 as usize {
                let view_id = r.ue()?;
                if view_id > 1023 {
                    return Err(SubsetSpsError::VuiMvcdViewIdOutOfRange {
                        i,
                        j,
                        value: view_id,
                    });
                }
                let depth_flag = r.u(1)? == 1;
                let texture_flag = r.u(1)? == 1;
                target_output_views.push(MvcdVuiTargetView {
                    view_id: view_id as u16,
                    depth_flag,
                    texture_flag,
                });
            }
            let timing_info = if r.u(1)? == 1 {
                Some(MvcVuiTimingInfo {
                    num_units_in_tick: r.u(32)?,
                    time_scale: r.u(32)?,
                    fixed_frame_rate_flag: r.u(1)? == 1,
                })
            } else {
                None
            };
            let nal_hrd_parameters = if r.u(1)? == 1 {
                Some(HrdParameters::parse(r)?)
            } else {
                None
            };
            let vcl_hrd_parameters = if r.u(1)? == 1 {
                Some(HrdParameters::parse(r)?)
            } else {
                None
            };
            let low_delay_hrd_flag = if nal_hrd_parameters.is_some() || vcl_hrd_parameters.is_some()
            {
                Some(r.u(1)? == 1)
            } else {
                None
            };
            let pic_struct_present_flag = r.u(1)? == 1;
            ops.push(MvcdVuiOp {
                temporal_id,
                target_output_views,
                timing_info,
                nal_hrd_parameters,
                vcl_hrd_parameters,
                low_delay_hrd_flag,
                pic_struct_present_flag,
            });
        }
        Ok(MvcdVuiParametersExtension { ops })
    }
}

/// §F.7.3.2.1.4 — geometrical resampling parameters, present only when
/// `extended_spatial_scalability_idc == 1`. Each offset is `se(v)` in
/// the range `−2^15 .. 2^15 − 1`; absent fields infer to 0 per
/// §F.7.4.2.1.4.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SvcSeqRefLayerOffsets {
    /// `seq_ref_layer_chroma_phase_x_plus1_flag` — present only when
    /// `ChromaArrayType > 0`; otherwise inferred equal to
    /// `chroma_phase_x_plus1_flag` per §F.7.4.2.1.4.
    pub ref_layer_chroma_phase_x_plus1_flag: bool,
    /// `seq_ref_layer_chroma_phase_y_plus1` (0..=2) — present only when
    /// `ChromaArrayType > 0`; otherwise inferred equal to
    /// `chroma_phase_y_plus1`.
    pub ref_layer_chroma_phase_y_plus1: u8,
    /// `seq_scaled_ref_layer_left_offset` (units of two luma samples).
    pub scaled_ref_layer_left_offset: i32,
    /// `seq_scaled_ref_layer_top_offset` (units of two/four luma samples
    /// per `frame_mbs_only_flag`).
    pub scaled_ref_layer_top_offset: i32,
    /// `seq_scaled_ref_layer_right_offset` (units of two luma samples).
    pub scaled_ref_layer_right_offset: i32,
    /// `seq_scaled_ref_layer_bottom_offset` (units of two/four luma
    /// samples per `frame_mbs_only_flag`).
    pub scaled_ref_layer_bottom_offset: i32,
}

/// §F.7.3.2.1.4 — `seq_parameter_set_svc_extension()`, the Annex F
/// (scalable extension) tail of a subset SPS for SVC profiles
/// (`profile_idc ∈ {83, 86}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpsSvcExtension {
    /// `inter_layer_deblocking_filter_control_present_flag` — u(1).
    pub inter_layer_deblocking_filter_control_present_flag: bool,
    /// `extended_spatial_scalability_idc` (0..=2) — u(2).
    pub extended_spatial_scalability_idc: u8,
    /// `chroma_phase_x_plus1_flag`; present only when
    /// `ChromaArrayType ∈ {1, 2}`, else inferred to `true` (value 1) per
    /// §F.7.4.2.1.4.
    pub chroma_phase_x_plus1_flag: bool,
    /// `chroma_phase_y_plus1` (0..=2); present only when
    /// `ChromaArrayType == 1`, else inferred to 1.
    pub chroma_phase_y_plus1: u8,
    /// Geometrical parameters — `Some` only when
    /// `extended_spatial_scalability_idc == 1`.
    pub seq_ref_layer_offsets: Option<SvcSeqRefLayerOffsets>,
    /// `seq_tcoeff_level_prediction_flag` — u(1).
    pub seq_tcoeff_level_prediction_flag: bool,
    /// `adaptive_tcoeff_level_prediction_flag`; present only when
    /// `seq_tcoeff_level_prediction_flag == 1`, else inferred to `false`
    /// (0) per §F.7.4.2.1.4.
    pub adaptive_tcoeff_level_prediction_flag: bool,
    /// `slice_header_restriction_flag` — u(1).
    pub slice_header_restriction_flag: bool,
}

impl SpsSvcExtension {
    /// §F.7.3.2.1.4 — parse from the current cursor. `chroma_array_type`
    /// is `ChromaArrayType` (§6.2) derived from the embedded
    /// `seq_parameter_set_data()`; it gates the chroma-phase and
    /// reference-layer-chroma-phase reads. `frame_mbs_only_flag` is
    /// carried in the returned offsets' implicit units but is not needed
    /// for parsing (the `se(v)` reads are unit-agnostic).
    pub fn parse(r: &mut BitReader<'_>, chroma_array_type: u32) -> Result<Self, SubsetSpsError> {
        let inter_layer_deblocking_filter_control_present_flag = r.u(1)? == 1;
        let extended_spatial_scalability_idc = r.u(2)?;
        if extended_spatial_scalability_idc > 2 {
            return Err(SubsetSpsError::ExtendedSpatialScalabilityIdcOutOfRange(
                extended_spatial_scalability_idc,
            ));
        }
        let extended_spatial_scalability_idc = extended_spatial_scalability_idc as u8;

        // §F.7.4.2.1.4 — chroma_phase_x_plus1_flag inferred to 1 when
        // absent; chroma_phase_y_plus1 inferred to 1 when absent.
        let chroma_phase_x_plus1_flag = if chroma_array_type == 1 || chroma_array_type == 2 {
            r.u(1)? == 1
        } else {
            true
        };
        let chroma_phase_y_plus1 = if chroma_array_type == 1 {
            let v = r.u(2)?;
            if v > 2 {
                return Err(SubsetSpsError::ChromaPhaseYOutOfRange {
                    field: "chroma_phase_y_plus1",
                    value: v,
                });
            }
            v as u8
        } else {
            1
        };

        let seq_ref_layer_offsets = if extended_spatial_scalability_idc == 1 {
            // §F.7.4.2.1.4 — when ChromaArrayType == 0 these chroma-phase
            // fields are absent and inferred from the layer's own
            // chroma_phase_* values.
            let (ref_layer_chroma_phase_x_plus1_flag, ref_layer_chroma_phase_y_plus1) =
                if chroma_array_type > 0 {
                    let x = r.u(1)? == 1;
                    let y = r.u(2)?;
                    if y > 2 {
                        return Err(SubsetSpsError::ChromaPhaseYOutOfRange {
                            field: "seq_ref_layer_chroma_phase_y_plus1",
                            value: y,
                        });
                    }
                    (x, y as u8)
                } else {
                    (chroma_phase_x_plus1_flag, chroma_phase_y_plus1)
                };
            Some(SvcSeqRefLayerOffsets {
                ref_layer_chroma_phase_x_plus1_flag,
                ref_layer_chroma_phase_y_plus1,
                scaled_ref_layer_left_offset: r.se()?,
                scaled_ref_layer_top_offset: r.se()?,
                scaled_ref_layer_right_offset: r.se()?,
                scaled_ref_layer_bottom_offset: r.se()?,
            })
        } else {
            None
        };

        let seq_tcoeff_level_prediction_flag = r.u(1)? == 1;
        // §F.7.4.2.1.4 — adaptive_tcoeff_level_prediction_flag inferred
        // to 0 when seq_tcoeff_level_prediction_flag == 0.
        let adaptive_tcoeff_level_prediction_flag = if seq_tcoeff_level_prediction_flag {
            r.u(1)? == 1
        } else {
            false
        };
        let slice_header_restriction_flag = r.u(1)? == 1;

        Ok(SpsSvcExtension {
            inter_layer_deblocking_filter_control_present_flag,
            extended_spatial_scalability_idc,
            chroma_phase_x_plus1_flag,
            chroma_phase_y_plus1,
            seq_ref_layer_offsets,
            seq_tcoeff_level_prediction_flag,
            adaptive_tcoeff_level_prediction_flag,
            slice_header_restriction_flag,
        })
    }
}

/// §F.14.1 — one information entry inside
/// `svc_vui_parameters_extension()`. Mirrors the §E.2.1 timing /
/// §E.1.2 HRD reuse pattern (cf. [`MvcVuiOp`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvcVuiEntry {
    /// `vui_ext_dependency_id[i]` — u(3).
    pub dependency_id: u8,
    /// `vui_ext_quality_id[i]` — u(4).
    pub quality_id: u8,
    /// `vui_ext_temporal_id[i]` — u(3).
    pub temporal_id: u8,
    /// Present when `vui_ext_timing_info_present_flag[i] == 1`. Reuses
    /// the §E.2.1 timing triple ([`MvcVuiTimingInfo`]).
    pub timing_info: Option<MvcVuiTimingInfo>,
    /// Present when `vui_ext_nal_hrd_parameters_present_flag[i] == 1`.
    pub nal_hrd_parameters: Option<HrdParameters>,
    /// Present when `vui_ext_vcl_hrd_parameters_present_flag[i] == 1`.
    pub vcl_hrd_parameters: Option<HrdParameters>,
    /// `vui_ext_low_delay_hrd_flag[i]` — present only when one of the
    /// two HRD blocks is.
    pub low_delay_hrd_flag: Option<bool>,
    /// `vui_ext_pic_struct_present_flag[i]` — u(1).
    pub pic_struct_present_flag: bool,
}

/// §F.14.1 — `svc_vui_parameters_extension()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvcVuiParametersExtension {
    /// One entry per `i ∈ 0..=vui_ext_num_entries_minus1`.
    pub entries: Vec<SvcVuiEntry>,
}

impl SvcVuiParametersExtension {
    /// §F.14.1 — parse from the current cursor position.
    pub fn parse(r: &mut BitReader<'_>) -> Result<Self, SubsetSpsError> {
        // §F.14.2 — vui_ext_num_entries_minus1 in 0..=1023; checked
        // before allocation.
        let num_entries_minus1 = r.ue()?;
        if num_entries_minus1 > 1023 {
            return Err(SubsetSpsError::VuiExtNumEntriesOutOfRange(
                num_entries_minus1,
            ));
        }
        let mut entries = Vec::with_capacity(num_entries_minus1 as usize + 1);
        for _ in 0..=num_entries_minus1 {
            let dependency_id = r.u(3)? as u8;
            let quality_id = r.u(4)? as u8;
            let temporal_id = r.u(3)? as u8;
            let timing_info = if r.u(1)? == 1 {
                Some(MvcVuiTimingInfo {
                    num_units_in_tick: r.u(32)?,
                    time_scale: r.u(32)?,
                    fixed_frame_rate_flag: r.u(1)? == 1,
                })
            } else {
                None
            };
            let nal_hrd_parameters = if r.u(1)? == 1 {
                Some(HrdParameters::parse(r)?)
            } else {
                None
            };
            let vcl_hrd_parameters = if r.u(1)? == 1 {
                Some(HrdParameters::parse(r)?)
            } else {
                None
            };
            let low_delay_hrd_flag = if nal_hrd_parameters.is_some() || vcl_hrd_parameters.is_some()
            {
                Some(r.u(1)? == 1)
            } else {
                None
            };
            let pic_struct_present_flag = r.u(1)? == 1;
            entries.push(SvcVuiEntry {
                dependency_id,
                quality_id,
                temporal_id,
                timing_info,
                nal_hrd_parameters,
                vcl_hrd_parameters,
                low_delay_hrd_flag,
                pic_struct_present_flag,
            });
        }
        Ok(SvcVuiParametersExtension { entries })
    }
}

/// §7.3.2.1.3 — the per-profile extension branch of a subset SPS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubsetSpsExtension {
    /// `profile_idc ∈ {118, 128, 134}` — the Annex G MVC extension and
    /// its optional MVC VUI.
    Mvc {
        extension: SpsMvcExtension,
        /// `Some(..)` when `mvc_vui_parameters_present_flag == 1`.
        vui: Option<MvcVuiParametersExtension>,
    },
    /// `profile_idc ∈ {83, 86}` — the Annex F SVC extension and its
    /// optional SVC VUI.
    Svc {
        extension: SpsSvcExtension,
        /// `Some(..)` when `svc_vui_parameters_present_flag == 1`.
        vui: Option<SvcVuiParametersExtension>,
    },
    /// `profile_idc ∈ {138, 135}` — the Annex H
    /// `seq_parameter_set_mvcd_extension()` and its optional MVCD VUI.
    Mvcd {
        extension: SpsMvcdExtension,
        /// `Some(..)` when `mvcd_vui_parameters_present_flag == 1`.
        vui: Option<MvcdVuiParametersExtension>,
        /// `Some(..)` when `texture_vui_parameters_present_flag == 1` —
        /// §H.7.3.2.1.4 reuses the §G.14.1 `mvc_vui_parameters_extension()`
        /// for the texture-view VUI tail.
        texture_vui: Option<MvcVuiParametersExtension>,
    },
    /// `profile_idc == 139` — Annex H MVCD + Annex I 3D-AVC. The leading
    /// `seq_parameter_set_mvcd_extension()` half is not parsed because the
    /// trailing `seq_parameter_set_3davc_extension()` body (Annex I) is
    /// not yet implemented, so `additional_extension2_flag` cannot be
    /// located.
    Mvcd3dNotParsed,
    /// Any other (legal §A.2) `profile_idc` — the §7.3.2.1.3 syntax
    /// table has no extension branch for it; only
    /// `additional_extension2_flag` follows the base
    /// `seq_parameter_set_data()`.
    None,
}

/// §7.3.2.1.3 — `subset_seq_parameter_set_rbsp()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsetSps {
    /// The embedded `seq_parameter_set_data()` body (§7.3.2.1.1).
    /// NOTE — per §7.4.1.2.1 its `seq_parameter_set_id` lives in a
    /// value space separate from ordinary SPSs.
    pub sps: Sps,
    /// The per-profile extension branch.
    pub extension: SubsetSpsExtension,
    /// §7.4.2.1.3 — "shall be equal to 0 in bitstreams conforming to
    /// this Recommendation | International Standard"; when 1, decoders
    /// ignore all data that follow it (this parser consumes and
    /// discards the `additional_extension2_data_flag` run). `None`
    /// when the extension branch was not parsed
    /// ([`SubsetSpsExtension::Mvcd3dNotParsed`]) — the flag sits after
    /// the unparsed structure and cannot be located.
    pub additional_extension2_flag: Option<bool>,
}

impl SubsetSps {
    /// §7.3.2.1.3 — parse a `subset_seq_parameter_set_rbsp()` from a
    /// slice that holds the RBSP body (NAL header byte stripped,
    /// emulation prevention bytes removed — normally obtained from
    /// [`crate::nal::parse_nal_unit`] on a NAL unit of type 15).
    pub fn parse(rbsp: &[u8]) -> Result<Self, SubsetSpsError> {
        let mut r = BitReader::new(rbsp);
        let sps = Sps::parse_seq_parameter_set_data(&mut r)?;

        match sps.profile_idc {
            // Annex F SVC profiles (83 Scalable Baseline, 86 Scalable
            // High). §7.3.2.1.3 — no bit_equal_to_one precedes the SVC
            // extension (unlike the MVC/MVCD branches).
            83 | 86 => {
                let chroma_array_type = sps.chroma_array_type();
                let extension = SpsSvcExtension::parse(&mut r, chroma_array_type)?;
                let vui = if r.u(1)? == 1 {
                    Some(SvcVuiParametersExtension::parse(&mut r)?)
                } else {
                    None
                };
                let additional_extension2_flag = Self::finish_rbsp(&mut r)?;
                Ok(SubsetSps {
                    sps,
                    extension: SubsetSpsExtension::Svc { extension, vui },
                    additional_extension2_flag: Some(additional_extension2_flag),
                })
            }
            // Annex G MVC profiles (118 Multiview High, 128 Stereo
            // High, 134 MFC High).
            118 | 128 | 134 => {
                // §7.4.2.1.3 — bit_equal_to_one shall be equal to 1.
                if r.f(1)? != 1 {
                    return Err(SubsetSpsError::BitEqualToOneViolated);
                }
                let extension =
                    SpsMvcExtension::parse(&mut r, sps.profile_idc, sps.frame_mbs_only_flag)?;
                let vui = if r.u(1)? == 1 {
                    Some(MvcVuiParametersExtension::parse(&mut r)?)
                } else {
                    None
                };
                let additional_extension2_flag = Self::finish_rbsp(&mut r)?;
                Ok(SubsetSps {
                    sps,
                    extension: SubsetSpsExtension::Mvc { extension, vui },
                    additional_extension2_flag: Some(additional_extension2_flag),
                })
            }
            // Annex H MVCD profiles (138 Multiview Depth High, 135 MVCD
            // Multiview Depth Stereo).
            138 | 135 => {
                // §7.4.2.1.3 — bit_equal_to_one shall be equal to 1.
                if r.f(1)? != 1 {
                    return Err(SubsetSpsError::BitEqualToOneViolated);
                }
                let extension = SpsMvcdExtension::parse(&mut r)?;
                // §H.7.3.2.1.4 tail — mvcd_vui_parameters_present_flag then
                // texture_vui_parameters_present_flag sit inside the MVCD
                // extension structure.
                let vui = if r.u(1)? == 1 {
                    Some(MvcdVuiParametersExtension::parse(&mut r)?)
                } else {
                    None
                };
                let texture_vui = if r.u(1)? == 1 {
                    Some(MvcVuiParametersExtension::parse(&mut r)?)
                } else {
                    None
                };
                let additional_extension2_flag = Self::finish_rbsp(&mut r)?;
                Ok(SubsetSps {
                    sps,
                    extension: SubsetSpsExtension::Mvcd {
                        extension,
                        vui,
                        texture_vui,
                    },
                    additional_extension2_flag: Some(additional_extension2_flag),
                })
            }
            // Annex H MVCD + Annex I 3D-AVC — not parsed yet.
            139 => Ok(SubsetSps {
                sps,
                extension: SubsetSpsExtension::Mvcd3dNotParsed,
                additional_extension2_flag: None,
            }),
            // Every other legal §A.2 profile: the §7.3.2.1.3 if/else
            // chain has no branch, so additional_extension2_flag
            // directly follows seq_parameter_set_data().
            _ => {
                let additional_extension2_flag = Self::finish_rbsp(&mut r)?;
                Ok(SubsetSps {
                    sps,
                    extension: SubsetSpsExtension::None,
                    additional_extension2_flag: Some(additional_extension2_flag),
                })
            }
        }
    }

    /// §7.3.2.1.3 tail — `additional_extension2_flag`, the reserved
    /// `additional_extension2_data_flag` run when it is 1 (consumed and
    /// discarded per §7.4.2.1.3 "decoders shall ignore all data that
    /// follow"), and the rbsp_trailing_bits (lenient, mirroring
    /// [`Sps::parse`]).
    fn finish_rbsp(r: &mut BitReader<'_>) -> Result<bool, SubsetSpsError> {
        let additional_extension2_flag = r.u(1)? == 1;
        if additional_extension2_flag {
            while r.more_rbsp_data() {
                let _ = r.u(1)?;
            }
        }
        let _ = r.rbsp_trailing_bits();
        Ok(additional_extension2_flag)
    }
}

