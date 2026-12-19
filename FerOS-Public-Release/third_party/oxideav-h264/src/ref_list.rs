//! §8.2.4 + §8.2.5 — Reference picture list construction and marking.
//!
//! Pure state-machine operations on a DPB (decoded picture buffer)
//! and per-slice reference lists. No bitstream dependency.
//!
//! This module implements:
//!  - §8.2.4.1 — Decoding process for picture numbers.
//!  - §8.2.4.2.1 — Initialisation process for reference picture list
//!    for P and SP slices in frames.
//!  - §8.2.4.2.3 — Initialisation process for reference picture lists
//!    for B slices in frames.
//!  - §8.2.4.3  — Modification process for reference picture lists.
//!  - §8.2.5.1  — Sequence of operations for decoded reference picture
//!    marking.
//!  - §8.2.5.3  — Sliding window decoded reference picture marking.
//!  - §8.2.5.4  — Adaptive memory control decoded reference picture
//!    marking (MMCO 1..=6).
//!
//! Field-specific initialisation (§8.2.4.2.2 / §8.2.4.2.4 / §8.2.4.2.5)
//! is implemented by [`init_ref_pic_list_p_field`] /
//! [`init_ref_pic_lists_b_field`], which build per-field
//! [`RefFieldEntry`] lists via the §8.2.4.2.5 parity-alternation
//! interleave, and [`modify_ref_pic_list_field`] (§8.2.4.3) applies RPLM
//! ops to them using the field forms of PicNum / LongTermPicNum. The
//! frame-only entry points ([`init_ref_pic_list_p`] /
//! [`init_ref_pic_lists_b`] / [`modify_ref_pic_list`]) return `dpb_key`
//! lists and remain the path used for frame-coded streams. Wiring the
//! field lists into pixel reconstruction is gated on the field-coded
//! reconstruction path (`field_pic_flag == 1`), which is a separate
//! phase; these functions are complete and unit-tested against the spec
//! equations independently of that wiring.

#[allow(unused_imports)]
use crate::prelude::*;
// Spec-driven §8.2.4 / §8.2.5 ops legitimately take many parameters
// (DPB + slice + POC + frame_num + MMCO ops + marking flags). Suppress
// clippy's too_many_arguments.

/// Marking state of a decoded picture in the DPB.
///
/// §8.2.5 — a reference picture is either short-term, long-term, or
/// "unused for reference" (which we represent as `Unused` and which
/// may then be evicted from the DPB by the caller at its discretion).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefMarking {
    ShortTerm,
    LongTerm,
    /// Marked as "unused for reference".
    Unused,
}

/// Field / frame descriptor per §8.2.4.1. Used for both DPB entries and
/// slice header data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicStructure {
    TopField,
    BottomField,
    Frame,
    /// Complementary field pair (two fields that share a frame_num).
    FieldPair,
}

impl PicStructure {
    /// True when this is a coded field (`field_pic_flag == 1` at decode
    /// time).
    pub fn is_field(self) -> bool {
        matches!(self, PicStructure::TopField | PicStructure::BottomField)
    }

    /// True when this is a bottom field.
    pub fn is_bottom(self) -> bool {
        matches!(self, PicStructure::BottomField)
    }
}

/// Parity of a single reference field. Used by the §8.2.4.2.5
/// parity-alternation interleave to designate *which* field of a stored
/// reference frame occupies a given `RefPicListX` index when the current
/// picture is a coded field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldParity {
    Top,
    Bottom,
}

impl FieldParity {
    /// The opposite parity.
    fn flip(self) -> FieldParity {
        match self {
            FieldParity::Top => FieldParity::Bottom,
            FieldParity::Bottom => FieldParity::Top,
        }
    }
}

/// One entry of a field-coded `RefPicListX` (§8.2.4.2.2 / §8.2.4.2.4).
///
/// When decoding a coded field, each *field* of a stored reference frame
/// is a separate reference picture with its own list index (§8.2.4.2.4),
/// so a list entry must name both the DPB frame (`dpb_key`) and the
/// `parity` of the field within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefFieldEntry {
    pub dpb_key: u32,
    pub parity: FieldParity,
}

/// A decoded picture as held in the DPB.
#[derive(Debug, Clone)]
pub struct DpbEntry {
    /// `frame_num` from the slice header(s) of the picture. Only
    /// meaningful for short-term refs (§8.2.4.1).
    pub frame_num: u32,
    pub top_field_order_cnt: i32,
    pub bottom_field_order_cnt: i32,
    /// `PicOrderCnt(picX)` per equation 8-1 — min of top/bottom for a
    /// frame or complementary field pair, or the single field's POC.
    pub pic_order_cnt: i32,
    pub structure: PicStructure,
    pub marking: RefMarking,
    /// `LongTermFrameIdx` when `marking == LongTerm`. Unused otherwise.
    pub long_term_frame_idx: u32,
    /// Storage key — caller-supplied, this module doesn't interpret.
    pub dpb_key: u32,
    /// Round-436 §8.2.5.4 — per-parity marking `[top, bottom]`.
    ///
    /// §8.2.4.1 treats each field of a stored reference frame as a
    /// reference picture with its own marking, and the field forms of
    /// the MMCO operations (§8.2.5.4.1/.4.2/.4.3, field_pic_flag = 1)
    /// mark **individual fields** — one field of a frame can be
    /// "unused for reference" or long-term while the other stays
    /// short-term. For a single-field entry the own-parity slot
    /// mirrors `marking` (the other slot is `Unused`); for
    /// `Frame`/`FieldPair` entries both slots usually equal `marking`
    /// until a field MMCO diverges them. The unit-level `marking`
    /// stays the FRAME-level marking (§8.2.5.4.1: unmarking one field
    /// also unmarks the frame/pair, "but the marking of the other
    /// field is not changed") — keep the two in sync through
    /// `DpbEntry::set_field_marking` / `DpbEntry::mark_all` /
    /// [`DpbEntry::sync_field_markings`].
    pub field_markings: [RefMarking; 2],
}

impl DpbEntry {
    /// §8.2.4.1 eq. 8-27 / 8-28 / 8-30 / 8-31 — derive `FrameNumWrap`
    /// and `PicNum` for a short-term reference.
    ///
    /// `current_frame_num` is the `frame_num` value of the current
    /// picture being decoded; `max_frame_num` is `MaxFrameNum` per
    /// eq. 7-10 (`2 ^ (log2_max_frame_num_minus4 + 4)`).
    pub fn pic_num(
        &self,
        current_frame_num: u32,
        max_frame_num: u32,
        current_is_field: bool,
        current_bottom: bool,
    ) -> i32 {
        // eq. 8-27 — FrameNumWrap = FrameNum - MaxFrameNum when
        // FrameNum > frame_num (current), else FrameNum.
        let frame_num_wrap = if self.frame_num > current_frame_num {
            self.frame_num as i64 - max_frame_num as i64
        } else {
            self.frame_num as i64
        };

        if !current_is_field {
            // Frame picture — eq. 8-28: PicNum = FrameNumWrap.
            frame_num_wrap as i32
        } else {
            // Field picture — eq. 8-30 / 8-31. Same parity gets the
            // "+1" boost, opposite parity doesn't. For a reference
            // frame used as a field reference, both parities are
            // considered: we pick the one whose parity matches the
            // referencing field's parity. For field pair / single
            // field DPB entries, the entry's own structure determines
            // parity.
            let same_parity = match self.structure {
                PicStructure::TopField => !current_bottom,
                PicStructure::BottomField => current_bottom,
                // Frame / field pair: treat as if its parity matches
                // the current field (both fields available).
                PicStructure::Frame | PicStructure::FieldPair => true,
            };
            if same_parity {
                (2 * frame_num_wrap + 1) as i32
            } else {
                (2 * frame_num_wrap) as i32
            }
        }
    }

    /// §8.2.4.1 eq. 8-30 / 8-31 — `PicNum` of a *specific parity field*
    /// of this stored reference frame, as seen by a current field of
    /// parity `current_bottom`.
    ///
    /// Unlike [`Self::pic_num`] (which infers the field parity from
    /// `self.structure`), this names the parity explicitly via
    /// `field_parity` — needed by §8.2.4.3.1 field modification, where a
    /// stored *frame* can supply either of its two parity fields and the
    /// PicNum hinges on whether that chosen field matches the current
    /// field's parity.
    fn field_pic_num(
        &self,
        field_parity: FieldParity,
        current_frame_num: u32,
        max_frame_num: u32,
        current_bottom: bool,
    ) -> i32 {
        let frame_num_wrap = if self.frame_num > current_frame_num {
            self.frame_num as i64 - max_frame_num as i64
        } else {
            self.frame_num as i64
        };
        let same_parity = (field_parity == FieldParity::Bottom) == current_bottom;
        if same_parity {
            (2 * frame_num_wrap + 1) as i32
        } else {
            (2 * frame_num_wrap) as i32
        }
    }

    /// §8.2.4.1 eq. 8-32 / 8-33 — `LongTermPicNum` of a *specific parity
    /// field* of this stored long-term reference frame.
    fn field_long_term_pic_num(&self, field_parity: FieldParity, current_bottom: bool) -> i32 {
        let same_parity = (field_parity == FieldParity::Bottom) == current_bottom;
        if same_parity {
            (2 * self.long_term_frame_idx + 1) as i32
        } else {
            (2 * self.long_term_frame_idx) as i32
        }
    }

    /// §8.2.4.1 eq. 8-29 / 8-32 / 8-33 — `LongTermPicNum` for a
    /// long-term reference.
    pub fn long_term_pic_num(&self, current_is_field: bool, current_bottom: bool) -> i32 {
        if !current_is_field {
            // eq. 8-29
            self.long_term_frame_idx as i32
        } else {
            let same_parity = match self.structure {
                PicStructure::TopField => !current_bottom,
                PicStructure::BottomField => current_bottom,
                PicStructure::Frame | PicStructure::FieldPair => true,
            };
            if same_parity {
                // eq. 8-32
                (2 * self.long_term_frame_idx + 1) as i32
            } else {
                // eq. 8-33
                (2 * self.long_term_frame_idx) as i32
            }
        }
    }

    /// True if this entry is a short-term reference.
    fn is_short_term(&self) -> bool {
        matches!(self.marking, RefMarking::ShortTerm)
    }

    /// True if this entry is a long-term reference.
    pub fn is_long_term(&self) -> bool {
        matches!(self.marking, RefMarking::LongTerm)
    }

    /// True if this entry is used for reference at all.
    fn is_ref(&self) -> bool {
        !matches!(self.marking, RefMarking::Unused)
    }

    /// Round-436 §8.2.5.4 — the marking of one parity field.
    fn field_marking(&self, parity: FieldParity) -> RefMarking {
        self.field_markings[usize::from(parity == FieldParity::Bottom)]
    }

    /// Round-436 §8.2.5.4 — set one parity field's marking and resync
    /// the unit-level `marking`: a single-field entry mirrors its own
    /// field; a frame/pair keeps the FRAME-level marking only while
    /// both fields agree (§8.2.5.4.1: unmarking one field unmarks the
    /// frame/pair without touching the other field; §8.2.5.4.3: the
    /// pair becomes long-term only when BOTH fields are long-term).
    fn set_field_marking(&mut self, parity: FieldParity, m: RefMarking) {
        self.field_markings[usize::from(parity == FieldParity::Bottom)] = m;
        self.marking = match self.structure {
            PicStructure::TopField => self.field_markings[0],
            PicStructure::BottomField => self.field_markings[1],
            PicStructure::Frame | PicStructure::FieldPair => {
                if self.field_markings[0] == self.field_markings[1] {
                    self.field_markings[0]
                } else {
                    RefMarking::Unused
                }
            }
        };
    }

    /// Round-436 §8.2.5.4 — mark the whole unit (frame-level marking +
    /// every decoded field).
    fn mark_all(&mut self, m: RefMarking) {
        self.marking = m;
        self.sync_field_markings();
    }

    /// Initialise / resync `field_markings` from the unit-level
    /// `marking` + `structure`.
    pub fn sync_field_markings(&mut self) {
        self.field_markings = match self.structure {
            PicStructure::TopField => [self.marking, RefMarking::Unused],
            PicStructure::BottomField => [RefMarking::Unused, self.marking],
            PicStructure::Frame | PicStructure::FieldPair => [self.marking, self.marking],
        };
    }

    /// True when any decoded field of this entry carries marking `m`.
    fn any_field_is(&self, m: RefMarking) -> bool {
        [FieldParity::Top, FieldParity::Bottom]
            .into_iter()
            .any(|p| self.has_field(p) && self.field_marking(p) == m)
    }

    /// True when any decoded field is still a reference (drives DPB
    /// retention — a frame whose frame-level marking dropped may still
    /// carry one referenced field).
    pub fn is_any_field_ref(&self) -> bool {
        self.any_field_is(RefMarking::ShortTerm) || self.any_field_is(RefMarking::LongTerm)
    }

    /// §8.2.4.2.5 — is the `parity` field decoded AND marked with the
    /// reference class `m`? ("not marked as 'used for short-term
    /// reference'" fields are skipped by the interleave.)
    fn has_field_marked(&self, parity: FieldParity, m: RefMarking) -> bool {
        self.has_field(parity) && self.field_marking(parity) == m
    }

    /// §8.2.4.2.5 — does this stored frame carry a *decoded* field of the
    /// given `parity`?
    ///
    /// A `Frame` or complementary `FieldPair` carries both parities; a
    /// single coded field (`TopField` / `BottomField`) carries only its
    /// own parity. The §8.2.4.2.5 interleave skips ("the missing field is
    /// ignored") any frame whose field of the requested parity was not
    /// decoded or is not marked with the matching reference type.
    fn has_field(&self, parity: FieldParity) -> bool {
        match self.structure {
            PicStructure::Frame | PicStructure::FieldPair => true,
            PicStructure::TopField => parity == FieldParity::Top,
            PicStructure::BottomField => parity == FieldParity::Bottom,
        }
    }

    /// `PicOrderCnt` of the individual field of the given `parity`, per
    /// §8.2.4.1 (`top_field_order_cnt` / `bottom_field_order_cnt`). For a
    /// frame/pair the two may differ; for a single field both members hold
    /// that field's POC.
    fn field_poc(&self, parity: FieldParity) -> i32 {
        match parity {
            FieldParity::Top => self.top_field_order_cnt,
            FieldParity::Bottom => self.bottom_field_order_cnt,
        }
    }
}

/// `modification_of_pic_nums_idc` operation from §7.3.3.1 / Table 7-7.
/// Mirrors the shape of `crate::slice_header::RefPicListModificationOp`
/// but re-declared here so this module has no upward dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RplmOp {
    /// idc 0 — `abs_diff_pic_num_minus1`, subtract from picNumPred.
    Subtract(u32),
    /// idc 1 — `abs_diff_pic_num_minus1`, add to picNumPred.
    Add(u32),
    /// idc 2 — `long_term_pic_num` of the picture to splice in.
    LongTerm(u32),
}

/// MMCO op descriptor — mirrors `slice_header::MmcoOp`.
///
/// §7.3.3.3 Table 7-9 — see each variant's doc comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MmcoOp {
    /// op 1 — `difference_of_pic_nums_minus1`.
    MarkShortTermUnused(u32),
    /// op 2 — `long_term_pic_num`.
    MarkLongTermUnused(u32),
    /// op 3 — `(difference_of_pic_nums_minus1, long_term_frame_idx)`.
    AssignLongTerm(u32, u32),
    /// op 4 — `max_long_term_frame_idx_plus1`.
    SetMaxLongTermIdx(u32),
    /// op 5 — reset all refs.
    MarkAllUnused,
    /// op 6 — `long_term_frame_idx` for the current picture.
    AssignCurrentLongTerm(u32),
}

// ---------------------------------------------------------------------
// §8.2.4.2 — Initialisation of reference picture lists.
// ---------------------------------------------------------------------

/// §8.2.4.2.1 — Initialisation process for the reference picture list
/// for P and SP slices in frames.
///
/// Ordering:
///   1. Short-term frames/complementary field pairs, sorted by
///      descending `PicNum`.
///   2. Long-term frames/complementary field pairs, sorted by
///      ascending `LongTermPicNum`.
///
/// Returns a list of `dpb_key` values in the order they should occupy
/// RefPicList0.
pub fn init_ref_pic_list_p(
    dpb: &[DpbEntry],
    current_frame_num: u32,
    max_frame_num: u32,
    current_structure: PicStructure,
    current_bottom: bool,
) -> Vec<u32> {
    let current_is_field = current_structure.is_field();

    // 1. Short-term, descending PicNum.
    let mut short: Vec<(i32, u32)> = dpb
        .iter()
        .filter(|e| e.is_short_term())
        .map(|e| {
            (
                e.pic_num(
                    current_frame_num,
                    max_frame_num,
                    current_is_field,
                    current_bottom,
                ),
                e.dpb_key,
            )
        })
        .collect();
    short.sort_by_key(|e| crate::padrao::cmp::Reverse(e.0));

    // 2. Long-term, ascending LongTermPicNum.
    let mut long: Vec<(i32, u32)> = dpb
        .iter()
        .filter(|e| e.is_long_term())
        .map(|e| {
            (
                e.long_term_pic_num(current_is_field, current_bottom),
                e.dpb_key,
            )
        })
        .collect();
    long.sort_by_key(|a| a.0);

    let mut out: Vec<u32> = Vec::with_capacity(short.len() + long.len());
    out.extend(short.into_iter().map(|(_, k)| k));
    out.extend(long.into_iter().map(|(_, k)| k));
    out
}

/// §8.2.4.2.3 — Initialisation process for reference picture lists for
/// B slices in frames.
///
/// RefPicList0 ordering:
///   1a. Short-term refs with `PicOrderCnt(entryShortTerm)` less than
///       `PicOrderCnt(CurrPic)`, sorted by descending PicOrderCnt.
///   1b. Then short-term refs with `PicOrderCnt >= PicOrderCnt(CurrPic)`,
///       sorted by ascending PicOrderCnt.
///   2.  Then long-term refs, sorted by ascending `LongTermPicNum`.
///
/// RefPicList1 ordering:
///   1a. Short-term refs with `PicOrderCnt(entryShortTerm)` greater than
///       `PicOrderCnt(CurrPic)`, sorted by ascending PicOrderCnt.
///   1b. Then short-term refs with `PicOrderCnt <= PicOrderCnt(CurrPic)`,
///       sorted by descending PicOrderCnt.
///   2.  Then long-term refs, sorted by ascending `LongTermPicNum`.
///
/// Plus the tie-breaker: if `RefPicList1 == RefPicList0` and the list
/// has more than one entry, swap positions `[0]` and `[1]` of List1.
pub fn init_ref_pic_lists_b(
    dpb: &[DpbEntry],
    current_poc: i32,
    current_structure: PicStructure,
    current_bottom: bool,
) -> (Vec<u32>, Vec<u32>) {
    let current_is_field = current_structure.is_field();

    // Partition short-term refs by POC vs current.
    let mut st_less: Vec<(i32, u32)> = Vec::new();
    let mut st_geq: Vec<(i32, u32)> = Vec::new();
    let mut st_greater: Vec<(i32, u32)> = Vec::new();
    let mut st_leq: Vec<(i32, u32)> = Vec::new();

    for e in dpb.iter().filter(|e| e.is_short_term()) {
        let poc = e.pic_order_cnt;
        if poc < current_poc {
            st_less.push((poc, e.dpb_key));
        } else {
            st_geq.push((poc, e.dpb_key));
        }
        if poc > current_poc {
            st_greater.push((poc, e.dpb_key));
        } else {
            st_leq.push((poc, e.dpb_key));
        }
    }

    // RefPicList0: st_less desc by POC, then st_geq asc by POC.
    st_less.sort_by_key(|e| crate::padrao::cmp::Reverse(e.0));
    st_geq.sort_by_key(|a| a.0);

    // RefPicList1: st_greater asc, then st_leq desc.
    st_greater.sort_by_key(|a| a.0);
    st_leq.sort_by_key(|e| crate::padrao::cmp::Reverse(e.0));

    // Long-term refs, ascending LongTermPicNum (shared by both lists).
    let mut long: Vec<(i32, u32)> = dpb
        .iter()
        .filter(|e| e.is_long_term())
        .map(|e| {
            (
                e.long_term_pic_num(current_is_field, current_bottom),
                e.dpb_key,
            )
        })
        .collect();
    long.sort_by_key(|a| a.0);

    let mut list0: Vec<u32> = Vec::new();
    list0.extend(st_less.iter().map(|(_, k)| *k));
    list0.extend(st_geq.iter().map(|(_, k)| *k));
    list0.extend(long.iter().map(|(_, k)| *k));

    let mut list1: Vec<u32> = Vec::new();
    list1.extend(st_greater.iter().map(|(_, k)| *k));
    list1.extend(st_leq.iter().map(|(_, k)| *k));
    list1.extend(long.iter().map(|(_, k)| *k));

    // §8.2.4.2.3 final rule — when RefPicList1 has more than one entry
    // and is identical to RefPicList0, swap [0] and [1] of List1.
    if list1.len() > 1 && list1 == list0 {
        list1.swap(0, 1);
    }

    (list0, list1)
}

// ---------------------------------------------------------------------
// §8.2.4.2.2 / §8.2.4.2.4 / §8.2.4.2.5 — Field reference-list init.
//
// When the current picture is a coded field (`field_pic_flag == 1`) the
// initialisation runs in two stages:
//
//   1. An ordered list of reference *frames* is built (§8.2.4.2.2 for
//      P/SP, §8.2.4.2.4 for B) using the same frame-level FrameNumWrap /
//      PicOrderCnt ordering as the frame cases, but treating any frame
//      with at least one referenced field as a list member.
//   2. §8.2.4.2.5 walks that ordered frame list and emits one
//      `RefFieldEntry` per field, alternating parity (starting with the
//      current field's own parity) and skipping frames whose field of the
//      wanted parity is absent. When a parity runs out, the remaining
//      fields of the other parity are appended in frame order.
//
// Each emitted entry names a specific (`dpb_key`, `parity`) field, since
// §8.2.4.2.4 makes every field of a stored frame a separate reference
// picture with its own list index.
// ---------------------------------------------------------------------

/// §8.2.4.2.5 — Initialisation process for reference picture lists in
/// fields. Given an ordered list of reference-frame `dpb_key`s and the
/// `current_parity` of the field being decoded, interleave the per-frame
/// fields by alternating parity.
///
/// `frame_order` is the §8.2.4.2.2 / §8.2.4.2.4 ordered frame list (each
/// a `dpb_key`); `dpb` is consulted via `has_field` to know which
/// parities each frame actually carries. The same helper serves both the
/// short-term and long-term stages (the spec text for the two stages is
/// identical except for the marking type, which the caller already
/// filtered into `frame_order`).
fn interleave_fields(
    frame_order: &[u32],
    dpb: &[DpbEntry],
    current_parity: FieldParity,
    class: RefMarking,
) -> Vec<RefFieldEntry> {
    // Index from dpb_key → entry for the `has_field` lookups.
    let lookup = |key: u32| -> Option<&DpbEntry> { dpb.iter().find(|e| e.dpb_key == key) };

    let mut out: Vec<RefFieldEntry> = Vec::with_capacity(frame_order.len() * 2);
    // A per-frame "already consumed" flag per parity so the leftover pass
    // doesn't re-emit a field that the alternating pass already placed.
    let mut used_top = vec![false; frame_order.len()];
    let mut used_bot = vec![false; frame_order.len()];

    // Alternating pass — start with the current field's own parity.
    let mut want = current_parity;
    // Per-parity scan cursors into `frame_order`: the spec advances to
    // "the next available stored reference field of the chosen parity".
    let mut cursor_top = 0usize;
    let mut cursor_bot = 0usize;

    loop {
        let (cursor, used) = match want {
            FieldParity::Top => (&mut cursor_top, &mut used_top),
            FieldParity::Bottom => (&mut cursor_bot, &mut used_bot),
        };
        // Advance the cursor to the next frame carrying a `want`-parity
        // field that has not been consumed yet.
        let mut found: Option<usize> = None;
        while *cursor < frame_order.len() {
            let i = *cursor;
            *cursor += 1;
            if used[i] {
                continue;
            }
            if lookup(frame_order[i])
                .map(|e| e.has_field_marked(want, class))
                .unwrap_or(false)
            {
                found = Some(i);
                break;
            }
        }
        match found {
            Some(i) => {
                used[i] = true;
                out.push(RefFieldEntry {
                    dpb_key: frame_order[i],
                    parity: want,
                });
                want = want.flip();
            }
            None => {
                // No more fields of the wanted parity. If the *other*
                // parity still has any unconsumed field, the spec switches
                // to appending those in frame order; otherwise we are done.
                let other = want.flip();
                let other_has_more = frame_order.iter().enumerate().any(|(i, &k)| {
                    let used_other = match other {
                        FieldParity::Top => used_top[i],
                        FieldParity::Bottom => used_bot[i],
                    };
                    !used_other
                        && lookup(k)
                            .map(|e| e.has_field_marked(other, class))
                            .unwrap_or(false)
                });
                if other_has_more {
                    want = other;
                } else {
                    break;
                }
            }
        }
    }

    out
}

/// §8.2.4.2.2 — Initialisation process for the reference picture list for
/// P and SP slices in fields.
///
/// Builds `refFrameList0ShortTerm` (short-term frames, descending
/// `FrameNumWrap`) and `refFrameList0LongTerm` (long-term frames,
/// ascending `LongTermFrameIdx`), then invokes §8.2.4.2.5 on each and
/// concatenates short-term fields ahead of long-term fields.
///
/// `current_bottom` selects the starting parity for the §8.2.4.2.5
/// alternation (the current field's own parity).
pub fn init_ref_pic_list_p_field(
    dpb: &[DpbEntry],
    current_frame_num: u32,
    max_frame_num: u32,
    current_bottom: bool,
) -> Vec<RefFieldEntry> {
    let current_parity = if current_bottom {
        FieldParity::Bottom
    } else {
        FieldParity::Top
    };

    // refFrameList0ShortTerm — every frame with ≥1 short-term field,
    // ordered by descending FrameNumWrap (eq. 8-27). `pic_num` with
    // `current_is_field = false` yields FrameNumWrap directly (eq. 8-28),
    // which is the frame-level ordering key the spec asks for here.
    // §8.2.4.2.2 step 1: frames having one or more fields marked
    // "used for short-term reference".
    let mut short: Vec<(i32, u32)> = dpb
        .iter()
        .filter(|e| e.any_field_is(RefMarking::ShortTerm))
        .map(|e| {
            (
                e.pic_num(current_frame_num, max_frame_num, false, false),
                e.dpb_key,
            )
        })
        .collect();
    short.sort_by_key(|e| crate::padrao::cmp::Reverse(e.0));
    let short_frames: Vec<u32> = short.into_iter().map(|(_, k)| k).collect();

    // refFrameList0LongTerm — ascending LongTermFrameIdx (§8.2.4.2.2
    // step 2: frames having one or more fields marked "used for
    // long-term reference").
    let mut long: Vec<(u32, u32)> = dpb
        .iter()
        .filter(|e| e.any_field_is(RefMarking::LongTerm))
        .map(|e| (e.long_term_frame_idx, e.dpb_key))
        .collect();
    long.sort_by_key(|a| a.0);
    let long_frames: Vec<u32> = long.into_iter().map(|(_, k)| k).collect();

    let mut out = interleave_fields(&short_frames, dpb, current_parity, RefMarking::ShortTerm);
    out.extend(interleave_fields(
        &long_frames,
        dpb,
        current_parity,
        RefMarking::LongTerm,
    ));
    out
}

/// §8.2.4.2.4 — Initialisation process for reference picture lists for B
/// slices in fields.
///
/// Builds three ordered frame lists keyed on `PicOrderCnt`:
///
/// * `refFrameList0ShortTerm` — frames with POC ≤ current first
///   (descending POC), then the rest (ascending POC);
/// * `refFrameList1ShortTerm` — frames with POC > current first
///   (ascending POC), then the rest (descending POC);
/// * `refFrameListLongTerm` — ascending `LongTermFrameIdx`.
///
/// Each is fed through §8.2.4.2.5; short-term fields precede long-term
/// fields. Finally, if `RefPicList1` has >1 entry and equals
/// `RefPicList0`, the first two entries of List1 are swapped.
///
/// The per-frame ordering POC is the frame's `pic_order_cnt`
/// (`min(top,bottom)` per eq. 8-1, already stored on the entry), matching
/// the spec's use of `PicOrderCnt(entryShortTerm)` over a frame.
pub fn init_ref_pic_lists_b_field(
    dpb: &[DpbEntry],
    current_poc: i32,
    current_bottom: bool,
) -> (Vec<RefFieldEntry>, Vec<RefFieldEntry>) {
    let current_parity = if current_bottom {
        FieldParity::Bottom
    } else {
        FieldParity::Top
    };

    // List0 frame order: POC ≤ current desc, then POC > current asc.
    let mut l0_le: Vec<(i32, u32)> = Vec::new();
    let mut l0_gt: Vec<(i32, u32)> = Vec::new();
    // List1 frame order: POC > current asc, then POC ≤ current desc.
    let mut l1_gt: Vec<(i32, u32)> = Vec::new();
    let mut l1_le: Vec<(i32, u32)> = Vec::new();

    for e in dpb.iter().filter(|e| e.any_field_is(RefMarking::ShortTerm)) {
        let poc = e.pic_order_cnt;
        if poc <= current_poc {
            l0_le.push((poc, e.dpb_key));
            l1_le.push((poc, e.dpb_key));
        } else {
            l0_gt.push((poc, e.dpb_key));
            l1_gt.push((poc, e.dpb_key));
        }
    }
    l0_le.sort_by_key(|e| crate::padrao::cmp::Reverse(e.0));
    l0_gt.sort_by_key(|a| a.0);
    l1_gt.sort_by_key(|a| a.0);
    l1_le.sort_by_key(|e| crate::padrao::cmp::Reverse(e.0));

    let mut l0_frames: Vec<u32> = Vec::new();
    l0_frames.extend(l0_le.iter().map(|(_, k)| *k));
    l0_frames.extend(l0_gt.iter().map(|(_, k)| *k));
    let mut l1_frames: Vec<u32> = Vec::new();
    l1_frames.extend(l1_gt.iter().map(|(_, k)| *k));
    l1_frames.extend(l1_le.iter().map(|(_, k)| *k));

    // refFrameListLongTerm — ascending LongTermFrameIdx (shared;
    // §8.2.4.2.4 NOTE 5: an entry with only one field marked long-term
    // is included — the interleave then skips the other field).
    let mut long: Vec<(u32, u32)> = dpb
        .iter()
        .filter(|e| e.any_field_is(RefMarking::LongTerm))
        .map(|e| (e.long_term_frame_idx, e.dpb_key))
        .collect();
    long.sort_by_key(|a| a.0);
    let long_frames: Vec<u32> = long.into_iter().map(|(_, k)| k).collect();

    let mut list0 = interleave_fields(&l0_frames, dpb, current_parity, RefMarking::ShortTerm);
    list0.extend(interleave_fields(
        &long_frames,
        dpb,
        current_parity,
        RefMarking::LongTerm,
    ));

    let mut list1 = interleave_fields(&l1_frames, dpb, current_parity, RefMarking::ShortTerm);
    list1.extend(interleave_fields(
        &long_frames,
        dpb,
        current_parity,
        RefMarking::LongTerm,
    ));

    // §8.2.4.2.4 final rule — when RefPicList1 has more than one entry and
    // is identical to RefPicList0, swap [0] and [1] of List1.
    if list1.len() > 1 && list1 == list0 {
        list1.swap(0, 1);
    }

    (list0, list1)
}

// ---------------------------------------------------------------------
// §8.2.4.3 — Modification process for reference picture lists.
// ---------------------------------------------------------------------

/// §8.2.4.3 — apply RPLM ops to a reference picture list.
///
/// The initial list provided by the caller is first truncated to the
/// target `num_active` entries (per §8.2.4.2) if it has more, or padded
/// with a sentinel `u32::MAX` ("no reference picture") if it has fewer.
/// Each op then either splices a short-term or long-term ref into the
/// current `refIdxLX` position per §8.2.4.3.1 / §8.2.4.3.2.
///
/// Implementation notes:
///  - picNumLXPred is initialised to `CurrPicNum` and updated after
///    each short-term modification (§8.2.4.3.1).
///  - The temporary "length + 1" trick from the spec is reproduced
///    here: we push the new entry, shift tail entries, then truncate
///    back to `num_active`.
///  - `u32::MAX` is used as the sentinel for "no reference picture".
pub fn modify_ref_pic_list(
    list: &mut Vec<u32>,
    ops: &[RplmOp],
    dpb: &[DpbEntry],
    num_active: u32,
    current_frame_num: u32,
    max_frame_num: u32,
    current_is_field: bool,
    current_bottom: bool,
) {
    // Normalise to exactly `num_active` entries (§8.2.4.2 fall-through).
    let target = num_active as usize;
    if list.len() > target {
        list.truncate(target);
    }
    while list.len() < target {
        list.push(u32::MAX); // sentinel — "no reference picture".
    }

    if ops.is_empty() {
        return;
    }

    // §7.4.3 — CurrPicNum derivation.
    let curr_pic_num: i32 = if current_is_field {
        (2 * current_frame_num + 1) as i32
    } else {
        current_frame_num as i32
    };
    // §7.4.3 — MaxPicNum derivation.
    let max_pic_num: i32 = if current_is_field {
        (2 * max_frame_num) as i32
    } else {
        max_frame_num as i32
    };

    let mut ref_idx_lx: usize = 0;
    let mut pic_num_lx_pred: i32 = curr_pic_num;

    for op in ops {
        match *op {
            RplmOp::Subtract(abs_diff) | RplmOp::Add(abs_diff) => {
                // §8.2.4.3.1 — short-term modification.
                let delta = (abs_diff + 1) as i32;

                // eq. 8-34 / 8-35 — picNumLXNoWrap.
                let pic_num_lx_no_wrap: i32 = if matches!(op, RplmOp::Subtract(_)) {
                    if pic_num_lx_pred - delta < 0 {
                        pic_num_lx_pred - delta + max_pic_num
                    } else {
                        pic_num_lx_pred - delta
                    }
                } else {
                    // Add
                    if pic_num_lx_pred + delta >= max_pic_num {
                        pic_num_lx_pred + delta - max_pic_num
                    } else {
                        pic_num_lx_pred + delta
                    }
                };

                pic_num_lx_pred = pic_num_lx_no_wrap;

                // eq. 8-36 — picNumLX.
                let pic_num_lx: i32 = if pic_num_lx_no_wrap > curr_pic_num {
                    pic_num_lx_no_wrap - max_pic_num
                } else {
                    pic_num_lx_no_wrap
                };

                // Locate the matching short-term ref in the DPB.
                let target_key = dpb
                    .iter()
                    .find(|e| {
                        e.is_short_term()
                            && e.pic_num(
                                current_frame_num,
                                max_frame_num,
                                current_is_field,
                                current_bottom,
                            ) == pic_num_lx
                    })
                    .map(|e| e.dpb_key)
                    .unwrap_or(u32::MAX);

                splice_into_list(list, ref_idx_lx, num_active as usize, target_key, |k| {
                    // PicNumF filter — for this routine, the
                    // "short-term matching" path should skip the
                    // entry we just inserted. An entry that isn't
                    // marked short-term gets PicNumF = MaxPicNum
                    // (per §8.2.4.3.1), which won't equal any
                    // short-term picNumLX — so we only need to
                    // suppress re-matching the same dpb_key. The
                    // spec uses the "PicNumF(RefPicListX[cIdx]) !=
                    // picNumLX" test; we implement the equivalent
                    // "dbp_key != target" check because an entry
                    // at a new list index corresponds to exactly
                    // one DPB pic per our mapping.
                    k != target_key
                });
                ref_idx_lx += 1;
            }
            RplmOp::LongTerm(long_term_pic_num) => {
                // §8.2.4.3.2 — long-term modification.
                let target_key = dpb
                    .iter()
                    .find(|e| {
                        e.is_long_term()
                            && e.long_term_pic_num(current_is_field, current_bottom)
                                == long_term_pic_num as i32
                    })
                    .map(|e| e.dpb_key)
                    .unwrap_or(u32::MAX);

                splice_into_list(list, ref_idx_lx, num_active as usize, target_key, |k| {
                    k != target_key
                });
                ref_idx_lx += 1;
            }
        }
    }
}

/// Common helper for §8.2.4.3.1 eq. 8-37 and §8.2.4.3.2 eq. 8-38 —
/// shift entries right from `ref_idx_lx`, insert `target_key`, then
/// drop any existing occurrence of `target_key` further along in the
/// list (the `filter_retain` predicate picks which entries survive
/// the compact step).
///
/// The spec temporarily extends the list length by 1 during the
/// procedure and truncates back to `num_active` at the end; we emulate
/// that by working on a temporary vec.
fn splice_into_list<F>(
    list: &mut Vec<u32>,
    ref_idx_lx: usize,
    num_active: usize,
    target_key: u32,
    filter_retain: F,
) where
    F: Fn(u32) -> bool,
{
    if ref_idx_lx >= num_active {
        return;
    }
    // Temporary "one element longer" vec per the spec's pseudo-code.
    let mut tmp: Vec<u32> = Vec::with_capacity(num_active + 1);
    // Copy [0 .. ref_idx_lx] unchanged.
    tmp.extend_from_slice(&list[..ref_idx_lx]);
    // Insert the target.
    tmp.push(target_key);
    // Append the rest, filtering out the duplicate of target_key.
    for &k in &list[ref_idx_lx..] {
        if filter_retain(k) {
            tmp.push(k);
        }
    }
    // Re-pad / truncate to num_active.
    while tmp.len() < num_active {
        tmp.push(u32::MAX);
    }
    tmp.truncate(num_active);
    *list = tmp;
}

/// Sentinel "no reference picture" entry for a field list.
fn no_ref_field() -> RefFieldEntry {
    RefFieldEntry {
        dpb_key: u32::MAX,
        parity: FieldParity::Top,
    }
}

/// §8.2.4.3 — apply RPLM ops to a *field-coded* reference picture list
/// (`field_pic_flag == 1`).
///
/// Operates on the `RefFieldEntry` lists produced by
/// [`init_ref_pic_list_p_field`] / [`init_ref_pic_lists_b_field`]. The
/// short-term ops (idc 0/1) resolve `picNumLX` to a *field* of the DPB —
/// the entry whose field-level PicNum (eq. 8-30/8-31, parity-relative to
/// the current field) equals `picNumLX`; the long-term op (idc 2)
/// resolves a field whose field-level LongTermPicNum (eq. 8-32/8-33)
/// equals `long_term_pic_num`. CurrPicNum / MaxPicNum use the field forms
/// (`2*frame_num+1` / `2*MaxFrameNum`, §7.4.3 / clause 8.2.4.1).
///
/// `current_bottom` is the current field's parity. The candidate field's
/// parity is the one stored in each DPB entry (single fields) or chosen
/// by matching `picNumLX` against both parities of a stored frame/pair.
pub fn modify_ref_pic_list_field(
    list: &mut Vec<RefFieldEntry>,
    ops: &[RplmOp],
    dpb: &[DpbEntry],
    num_active: u32,
    current_frame_num: u32,
    max_frame_num: u32,
    current_bottom: bool,
) {
    // Normalise to exactly `num_active` entries (§8.2.4.2 fall-through).
    let target = num_active as usize;
    if list.len() > target {
        list.truncate(target);
    }
    while list.len() < target {
        list.push(no_ref_field());
    }

    if ops.is_empty() {
        return;
    }

    // §7.4.3 — field forms of CurrPicNum / MaxPicNum.
    let curr_pic_num: i32 = (2 * current_frame_num + 1) as i32;
    let max_pic_num: i32 = (2 * max_frame_num) as i32;

    let mut ref_idx_lx: usize = 0;
    let mut pic_num_lx_pred: i32 = curr_pic_num;

    for op in ops {
        match *op {
            RplmOp::Subtract(abs_diff) | RplmOp::Add(abs_diff) => {
                let delta = (abs_diff + 1) as i32;

                // eq. 8-34 / 8-35 — picNumLXNoWrap.
                let pic_num_lx_no_wrap: i32 = if matches!(op, RplmOp::Subtract(_)) {
                    if pic_num_lx_pred - delta < 0 {
                        pic_num_lx_pred - delta + max_pic_num
                    } else {
                        pic_num_lx_pred - delta
                    }
                } else if pic_num_lx_pred + delta >= max_pic_num {
                    pic_num_lx_pred + delta - max_pic_num
                } else {
                    pic_num_lx_pred + delta
                };

                pic_num_lx_pred = pic_num_lx_no_wrap;

                // eq. 8-36 — picNumLX.
                let pic_num_lx: i32 = if pic_num_lx_no_wrap > curr_pic_num {
                    pic_num_lx_no_wrap - max_pic_num
                } else {
                    pic_num_lx_no_wrap
                };

                // Find the (frame, parity) field whose field-PicNum
                // matches. A stored frame/pair can match on either parity;
                // a single field matches only its own.
                let target = find_field_short_term(
                    dpb,
                    pic_num_lx,
                    current_frame_num,
                    max_frame_num,
                    current_bottom,
                );
                splice_field_into_list(list, ref_idx_lx, num_active as usize, target);
                ref_idx_lx += 1;
            }
            RplmOp::LongTerm(long_term_pic_num) => {
                let target = find_field_long_term(dpb, long_term_pic_num as i32, current_bottom);
                splice_field_into_list(list, ref_idx_lx, num_active as usize, target);
                ref_idx_lx += 1;
            }
        }
    }
}

/// Locate the short-term reference *field* whose field-level PicNum
/// equals `pic_num_lx`. Returns the sentinel "no reference picture" when
/// nothing matches (a non-conforming stream).
fn find_field_short_term(
    dpb: &[DpbEntry],
    pic_num_lx: i32,
    current_frame_num: u32,
    max_frame_num: u32,
    current_bottom: bool,
) -> RefFieldEntry {
    for e in dpb.iter() {
        for parity in [FieldParity::Top, FieldParity::Bottom] {
            if e.has_field_marked(parity, RefMarking::ShortTerm)
                && e.field_pic_num(parity, current_frame_num, max_frame_num, current_bottom)
                    == pic_num_lx
            {
                return RefFieldEntry {
                    dpb_key: e.dpb_key,
                    parity,
                };
            }
        }
    }
    no_ref_field()
}

/// Locate the long-term reference *field* whose field-level
/// LongTermPicNum equals `long_term_pic_num`.
fn find_field_long_term(
    dpb: &[DpbEntry],
    long_term_pic_num: i32,
    current_bottom: bool,
) -> RefFieldEntry {
    for e in dpb.iter() {
        for parity in [FieldParity::Top, FieldParity::Bottom] {
            if e.has_field_marked(parity, RefMarking::LongTerm)
                && e.field_long_term_pic_num(parity, current_bottom) == long_term_pic_num
            {
                return RefFieldEntry {
                    dpb_key: e.dpb_key,
                    parity,
                };
            }
        }
    }
    no_ref_field()
}

/// §8.2.4.3.1 eq. 8-37 / §8.2.4.3.2 eq. 8-38 for field lists — shift
/// entries right from `ref_idx_lx`, insert the `target` field, then drop
/// any later occurrence of the identical `(dpb_key, parity)` field. A
/// field is uniquely identified by `(dpb_key, parity)`, so the
/// `PicNumF`/`LongTermPicNumF` "!= picNumLX" compaction reduces to "drop
/// the duplicate of the just-inserted field".
fn splice_field_into_list(
    list: &mut Vec<RefFieldEntry>,
    ref_idx_lx: usize,
    num_active: usize,
    target: RefFieldEntry,
) {
    if ref_idx_lx >= num_active {
        return;
    }
    let mut tmp: Vec<RefFieldEntry> = Vec::with_capacity(num_active + 1);
    tmp.extend_from_slice(&list[..ref_idx_lx]);
    tmp.push(target);
    for &e in &list[ref_idx_lx..] {
        if e != target {
            tmp.push(e);
        }
    }
    while tmp.len() < num_active {
        tmp.push(no_ref_field());
    }
    tmp.truncate(num_active);
    *list = tmp;
}

// ---------------------------------------------------------------------
// §8.2.5 — Decoded reference picture marking.
// ---------------------------------------------------------------------

/// §8.2.5.3 — Sliding window decoded reference picture marking.
///
/// When `numShortTerm + numLongTerm == Max(max_num_ref_frames, 1)`,
/// mark as "unused for reference" the short-term ref with the smallest
/// `FrameNumWrap` value. We need the current `frame_num` to compute
/// `FrameNumWrap` correctly, but the spec §8.2.5.3 specifies "smallest
/// value of FrameNumWrap" — i.e., the oldest short-term in display
/// order modulo wrap. Callers that haven't yet assigned a frame_num to
/// the current picture can pass 0 / `max_frame_num` safely as the
/// ordering by FrameNumWrap of existing refs is invariant under the
/// wrap mapping so long as all refs are compared consistently.
///
/// For simplicity and to avoid threading yet another parameter in, we
/// sort by `frame_num` treating `frame_num > current_frame_num` values
/// as "wrapped" (i.e., `frame_num - max_frame_num`) as §8.2.4.1
/// eq. 8-27 prescribes.
pub fn sliding_window_marking(
    dpb: &mut [DpbEntry],
    max_num_ref_frames: u32,
    current_frame_num: u32,
    max_frame_num: u32,
    current_entry: Option<&DpbEntry>,
) {
    // §8.2.5.3 first branch — when the current picture is a coded
    // field that is the SECOND field (in decoding order) of a
    // complementary reference field pair whose first field is marked
    // "used for short-term reference", the current picture joins the
    // pair's marking and NO eviction takes place (the pair occupies
    // one frame slot that the first field already claimed).
    if let Some(cur) = current_entry
        && cur.structure.is_field()
    {
        let first_field_is_short_term_ref = dpb.iter().any(|e| {
            e.structure.is_field()
                && e.frame_num == cur.frame_num
                && e.structure.is_bottom() != cur.structure.is_bottom()
                && e.is_short_term()
        });
        if first_field_is_short_term_ref {
            return;
        }
    }

    // §8.2.5.3 step 1 — numShortTerm / numLongTerm count reference
    // FRAMES, complementary reference field PAIRS and non-paired
    // reference fields (a pair of coded fields is ONE unit, not two).
    // Round 436: the per-entry count evicted a stored field pair's
    // fields after only `max_num_ref_frames / 2` frames — invisible to
    // P-field chains (which reference the immediately previous frame)
    // but fatal to B fields, whose two anchors must both survive.
    let units = ref_units(dpb);
    let num_short = units
        .iter()
        .filter(|u| {
            u.iter()
                .any(|&i| dpb[i].any_field_is(RefMarking::ShortTerm))
        })
        .count() as u32;
    let num_long = units
        .iter()
        .filter(|u| u.iter().any(|&i| dpb[i].any_field_is(RefMarking::LongTerm)))
        .count() as u32;
    let cap = max_num_ref_frames.max(1);

    if num_short + num_long < cap {
        return; // No eviction needed.
    }
    if num_short == 0 {
        return; // Nothing short-term to evict (spec's "numShortTerm > 0"
        // precondition — a conformant stream shouldn't hit this
        // branch, but we guard anyway).
    }

    // §8.2.5.3 step 2 — the short-term unit with the smallest
    // FrameNumWrap is marked "unused for reference"; when it is a
    // frame or a complementary field pair, BOTH fields are marked.
    let fnw = |frame_num: u32| -> i64 {
        if frame_num > current_frame_num {
            frame_num as i64 - max_frame_num as i64
        } else {
            frame_num as i64
        }
    };
    let best = units
        .iter()
        .filter(|u| {
            u.iter()
                .any(|&i| dpb[i].any_field_is(RefMarking::ShortTerm))
        })
        .min_by_key(|u| fnw(dpb[u[0]].frame_num));
    if let Some(unit) = best {
        for &i in unit {
            dpb[i].mark_all(RefMarking::Unused);
        }
    }
}

/// §8.2.5.3 / §8.2.4.1 — group the reference DPB entries into
/// reference "units": a decoded reference frame, a complementary
/// reference field pair, or a non-paired reference field. Two
/// coded-field entries of opposite parity sharing `frame_num` form one
/// complementary-pair unit; every other entry is a unit of its own.
/// Returns the entry indices belonging to each unit (non-reference
/// entries are excluded).
fn ref_units(dpb: &[DpbEntry]) -> Vec<Vec<usize>> {
    let mut units: Vec<Vec<usize>> = Vec::new();
    let mut used = vec![false; dpb.len()];
    for i in 0..dpb.len() {
        if used[i] || !dpb[i].is_any_field_ref() {
            continue;
        }
        used[i] = true;
        let mut unit = vec![i];
        if dpb[i].structure.is_field() {
            // §3 — complementary field pair: the opposite-parity field
            // of the same frame (shared `frame_num`).
            for (j, e) in dpb.iter().enumerate().skip(i + 1) {
                if !used[j]
                    && e.is_any_field_ref()
                    && e.structure.is_field()
                    && e.frame_num == dpb[i].frame_num
                    && e.structure.is_bottom() != dpb[i].structure.is_bottom()
                {
                    used[j] = true;
                    unit.push(j);
                    break;
                }
            }
        }
        units.push(unit);
    }
    units
}

/// §8.2.4.2.1 / §8.2.4.2.3 — the two stored coded-field halves behind a
/// synthetic complementary-pair unit produced by
/// [`collapse_field_pairs`]. The caller materialises the full-height
/// reference frame by re-interleaving the two half-height stored
/// pictures (top → even rows, bottom → odd rows per §8.4.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldPairKeys {
    /// The synthetic unit's `dpb_key` (= the top field's key).
    pub unit_key: u32,
    pub top_key: u32,
    pub bottom_key: u32,
}

/// §8.2.4.1 / §8.2.4.2.1 / §8.2.4.2.3 — collapse the per-coded-picture
/// DPB entries into the frame-level reference UNITS a FRAME slice's
/// list initialisation ranges over: "decoded reference frames or
/// complementary reference field pairs".
///
/// * `Frame` / `FieldPair` entries pass through unchanged.
/// * Two coded-field entries of opposite parity sharing `frame_num`
///   collapse into ONE synthetic `FieldPair` entry whose
///   - `dpb_key` is the top field's key (resolvable through the
///     returned [`FieldPairKeys`] map),
///   - `top/bottom_field_order_cnt` come from the respective fields
///     and `pic_order_cnt` is eq. 8-1 `Min(top, bottom)`,
///   - unit `marking` is short-term / long-term only when BOTH fields
///     carry that marking (§3.36 a complementary *reference* field
///     pair has both fields marked as reference; §8.2.4.2.1 ranges
///     over "short-term complementary reference field pairs" and
///     §8.2.5.4.3's completion rule gives a long-term pair a shared
///     `LongTermFrameIdx` only when both fields are long-term). A
///     pair with mixed / partial markings is not a frame-reference
///     unit and is dropped.
/// * Non-paired reference fields are EXCLUDED (§8.2.4.2.1 NOTE and
///   §8.2.4.2.3 NOTE 2: "a non-paired reference field is not used for
///   inter prediction for decoding a frame").
pub fn collapse_field_pairs(dpb: &[DpbEntry]) -> (Vec<DpbEntry>, Vec<FieldPairKeys>) {
    let mut out: Vec<DpbEntry> = Vec::with_capacity(dpb.len());
    let mut pairings: Vec<FieldPairKeys> = Vec::new();
    for unit in ref_units(dpb) {
        match unit.as_slice() {
            [i] => {
                let e = &dpb[*i];
                match e.structure {
                    PicStructure::Frame | PicStructure::FieldPair => out.push(e.clone()),
                    // Non-paired reference field — excluded for frames.
                    PicStructure::TopField | PicStructure::BottomField => {}
                }
            }
            [i, j] => {
                let (top, bottom) = if dpb[*i].structure.is_bottom() {
                    (&dpb[*j], &dpb[*i])
                } else {
                    (&dpb[*i], &dpb[*j])
                };
                let top_m = top.field_marking(FieldParity::Top);
                let bottom_m = bottom.field_marking(FieldParity::Bottom);
                let marking = if top_m == bottom_m {
                    top_m
                } else {
                    RefMarking::Unused
                };
                if marking == RefMarking::Unused {
                    continue;
                }
                let top_poc = top.field_poc(FieldParity::Top);
                let bottom_poc = bottom.field_poc(FieldParity::Bottom);
                out.push(DpbEntry {
                    frame_num: top.frame_num,
                    top_field_order_cnt: top_poc,
                    bottom_field_order_cnt: bottom_poc,
                    // eq. 8-1 — PicOrderCnt of a complementary field
                    // pair = Min(TopFieldOrderCnt, BottomFieldOrderCnt).
                    pic_order_cnt: top_poc.min(bottom_poc),
                    structure: PicStructure::FieldPair,
                    marking,
                    // §8.2.5.4.3 — a long-term pair shares one index.
                    long_term_frame_idx: top.long_term_frame_idx,
                    dpb_key: top.dpb_key,
                    field_markings: [top_m, bottom_m],
                });
                pairings.push(FieldPairKeys {
                    unit_key: top.dpb_key,
                    top_key: top.dpb_key,
                    bottom_key: bottom.dpb_key,
                });
            }
            _ => unreachable!("ref_units yields 1- or 2-entry units"),
        }
    }
    (out, pairings)
}

/// §8.2.5.4 — Adaptive memory control decoded reference picture
/// marking. Applies MMCO ops 1..=6 in order.
///
/// `current_entry_ref` represents the *current* picture that's about
/// to be added to the DPB as a reference; this function does NOT add
/// it — it only adjusts the marking of `current_entry_ref` for MMCO 6
/// (mark current as long-term) and updates existing DPB entries for
/// ops 1..=5. Ops 3 and 6 may also evict a previous picture that
/// shares the target `LongTermFrameIdx`.
///
/// Returns `true` if MMCO 5 was applied — caller then resets POC /
/// frame_num state per §8.2.1 NOTE 1.
pub fn apply_mmco(
    dpb: &mut [DpbEntry],
    ops: &[MmcoOp],
    current_entry_ref: &mut DpbEntry,
    current_frame_num: u32,
    max_frame_num: u32,
) -> bool {
    let mut mmco5 = false;

    // §7.4.3 — CurrPicNum.
    let current_is_field = current_entry_ref.structure.is_field();
    let current_bottom = current_entry_ref.structure.is_bottom();
    let curr_pic_num: i32 = if current_is_field {
        (2 * current_frame_num + 1) as i32
    } else {
        current_frame_num as i32
    };

    // §8.2.5.4.1/.4.3 field forms — locate the short-term reference
    // FIELD whose eq. 8-30/8-31 PicNum equals `pic_num_x`, returning
    // `(entry index, parity)`.
    let find_st_field = |dpb: &[DpbEntry], pic_num_x: i32| -> Option<(usize, FieldParity)> {
        for (i, e) in dpb.iter().enumerate() {
            for parity in [FieldParity::Top, FieldParity::Bottom] {
                if e.has_field_marked(parity, RefMarking::ShortTerm)
                    && e.field_pic_num(parity, current_frame_num, max_frame_num, current_bottom)
                        == pic_num_x
                {
                    return Some((i, parity));
                }
            }
        }
        None
    };

    // §8.2.5.4.3/.4.6 — shared eviction pre-pass: a LongTermFrameIdx
    // being (re)assigned first unmarks its previous holder(s):
    //   * a long-term FRAME or long-term complementary field PAIR with
    //     that index: the frame/pair AND both fields become "unused
    //     for reference";
    //   * a long-term reference FIELD with that index: becomes "unused
    //     for reference" UNLESS it is part of the complementary field
    //     pair that includes the picture gaining the index (for MMCO 3
    //     the picNumX target — `spare` names its (entry, parity) and
    //     `spare_frame_num` its frame; for MMCO 6 the current picture
    //     — `spare_frame_num` names the current frame).
    let evict_ltfi = |dpb: &mut [DpbEntry],
                      ltfi: u32,
                      spare: Option<(usize, FieldParity)>,
                      spare_frame_num: Option<u32>| {
        for (j, e) in dpb.iter_mut().enumerate() {
            if e.long_term_frame_idx != ltfi {
                continue;
            }
            let top_lt = e.has_field_marked(FieldParity::Top, RefMarking::LongTerm);
            let bot_lt = e.has_field_marked(FieldParity::Bottom, RefMarking::LongTerm);
            if !top_lt && !bot_lt {
                continue;
            }
            if top_lt && bot_lt {
                // Long-term frame / complementary pair holder.
                e.mark_all(RefMarking::Unused);
                continue;
            }
            // Single long-term field holder.
            let lt_parity = if top_lt {
                FieldParity::Top
            } else {
                FieldParity::Bottom
            };
            // Pair exception — the protected field is the other parity
            // of the SAME Frame/FieldPair entry as the target …
            if let Some((si, sp)) = spare
                && si == j
                && sp != lt_parity
            {
                continue;
            }
            // … or a separate coded-field entry of the same frame
            // (shared `frame_num`) as the picture gaining the index.
            if let Some(sfn) = spare_frame_num
                && e.structure.is_field()
                && e.frame_num == sfn
            {
                continue;
            }
            e.set_field_marking(lt_parity, RefMarking::Unused);
        }
    };

    for op in ops {
        match *op {
            MmcoOp::MarkShortTermUnused(diff) => {
                // §8.2.5.4.1 eq. 8-39.
                let pic_num_x = curr_pic_num - (diff as i32 + 1);
                if current_is_field {
                    // Field form — only the named FIELD is marked
                    // "unused for reference"; the frame-level marking
                    // drops but the other field's marking is not
                    // changed (`set_field_marking`).
                    if let Some((i, parity)) = find_st_field(dpb, pic_num_x) {
                        dpb[i].set_field_marking(parity, RefMarking::Unused);
                    }
                } else {
                    // Frame form — the frame / complementary pair AND
                    // both fields. A pair stored as two coded-field
                    // entries shares `frame_num`, so both match.
                    for e in dpb.iter_mut() {
                        if e.is_short_term()
                            && e.pic_num(current_frame_num, max_frame_num, false, false)
                                == pic_num_x
                        {
                            e.mark_all(RefMarking::Unused);
                        }
                    }
                }
            }
            MmcoOp::MarkLongTermUnused(ltpn) => {
                // §8.2.5.4.2.
                if current_is_field {
                    // Field form — eq. 8-32/8-33 LongTermPicNum names
                    // one FIELD.
                    let mut found: Option<(usize, FieldParity)> = None;
                    'outer: for (i, e) in dpb.iter().enumerate() {
                        for parity in [FieldParity::Top, FieldParity::Bottom] {
                            if e.has_field_marked(parity, RefMarking::LongTerm)
                                && e.field_long_term_pic_num(parity, current_bottom) == ltpn as i32
                            {
                                found = Some((i, parity));
                                break 'outer;
                            }
                        }
                    }
                    if let Some((i, parity)) = found {
                        dpb[i].set_field_marking(parity, RefMarking::Unused);
                    }
                } else {
                    for e in dpb.iter_mut() {
                        if e.is_long_term() && e.long_term_pic_num(false, false) == ltpn as i32 {
                            e.mark_all(RefMarking::Unused);
                        }
                    }
                }
            }
            MmcoOp::AssignLongTerm(diff, ltfi) => {
                // §8.2.5.4.3.
                let pic_num_x = curr_pic_num - (diff as i32 + 1);
                if current_is_field {
                    let target = find_st_field(dpb, pic_num_x);
                    let spare_frame_num = target.map(|(i, _)| dpb[i].frame_num);
                    evict_ltfi(dpb, ltfi, target, spare_frame_num);
                    if let Some((i, parity)) = target {
                        // Promote the FIELD. When the other field of
                        // the same frame is already long-term with
                        // this index the frame/pair marking follows
                        // (`set_field_marking` derives it; a pair
                        // stored as two coded-field entries is
                        // long-term through both entries).
                        dpb[i].set_field_marking(parity, RefMarking::LongTerm);
                        dpb[i].long_term_frame_idx = ltfi;
                    }
                } else {
                    evict_ltfi(dpb, ltfi, None, None);
                    for e in dpb.iter_mut() {
                        if e.is_short_term()
                            && e.pic_num(current_frame_num, max_frame_num, false, false)
                                == pic_num_x
                        {
                            e.mark_all(RefMarking::LongTerm);
                            e.long_term_frame_idx = ltfi;
                        }
                    }
                }
            }
            MmcoOp::SetMaxLongTermIdx(max_plus1) => {
                // §8.2.5.4.4 — MaxLongTermFrameIdx = max_plus1 - 1 when
                // max_plus1 > 0; "no long-term frame indices" when 0.
                // Every field/frame marked long-term with an index
                // above the new maximum becomes unused.
                let clear_all = max_plus1 == 0;
                let max_ltfi = max_plus1.saturating_sub(1);
                for e in dpb.iter_mut() {
                    if !e.any_field_is(RefMarking::LongTerm) {
                        continue;
                    }
                    if clear_all || e.long_term_frame_idx > max_ltfi {
                        for parity in [FieldParity::Top, FieldParity::Bottom] {
                            if e.has_field_marked(parity, RefMarking::LongTerm) {
                                e.set_field_marking(parity, RefMarking::Unused);
                            }
                        }
                    }
                }
            }
            MmcoOp::MarkAllUnused => {
                // §8.2.5.4.5. Also sets MaxLongTermFrameIdx to "no
                // long-term frame indices" — we express that implicitly
                // by leaving no long-term entries in the DPB; a caller
                // that tracks `MaxLongTermFrameIdx` separately should
                // reset it when `mmco5_triggered == true`.
                for e in dpb.iter_mut() {
                    e.mark_all(RefMarking::Unused);
                }
                mmco5 = true;
            }
            MmcoOp::AssignCurrentLongTerm(ltfi) => {
                // §8.2.5.4.6 — mark the *current* picture as long-term.
                // A previous holder of the index is unmarked first,
                // except a long-term reference FIELD that is part of
                // the complementary field pair including the CURRENT
                // picture (the second-field pair-completion case).
                let spare_frame_num = if current_is_field {
                    Some(current_entry_ref.frame_num)
                } else {
                    None
                };
                evict_ltfi(dpb, ltfi, None, spare_frame_num);
                current_entry_ref.marking = RefMarking::LongTerm;
                current_entry_ref.long_term_frame_idx = ltfi;
                current_entry_ref.sync_field_markings();
                if current_is_field {
                    // Pair completion — when the first field of the
                    // current frame is already long-term, the pair
                    // shares LongTermFrameIdx.
                    for e in dpb.iter_mut() {
                        if e.structure.is_field()
                            && e.frame_num == current_entry_ref.frame_num
                            && e.structure.is_bottom() != current_bottom
                            && e.any_field_is(RefMarking::LongTerm)
                        {
                            e.long_term_frame_idx = ltfi;
                        }
                    }
                }
            }
        }
    }

    mmco5
}

/// §8.2.5.1 — combined decoded reference picture marking process.
///
/// This is a convenience wrapper that dispatches to:
///  - IDR path: mark all existing refs unused, then mark the current
///    as short-term (or long-term if `long_term_reference_flag_for_idr`).
///  - Non-IDR adaptive path: invoke `apply_mmco`.
///  - Non-IDR sliding-window path: invoke `sliding_window_marking`.
///
/// Returns `true` iff MMCO 5 was triggered. `no_output_of_prior_pics_flag`
/// is accepted here for future use (it affects output decisions in
/// Annex C, not marking) and currently unused.
#[allow(clippy::too_many_arguments)]
pub fn perform_marking(
    dpb: &mut [DpbEntry],
    current_entry: &mut DpbEntry,
    max_num_ref_frames: u32,
    is_idr: bool,
    long_term_reference_flag_for_idr: bool,
    _no_output_of_prior_pics_flag: bool,
    adaptive_ops: Option<&[MmcoOp]>,
    current_frame_num: u32,
    max_frame_num: u32,
) -> bool {
    if is_idr {
        // §8.2.5.1 — all reference pictures are marked as "unused for
        // reference". Then, based on long_term_reference_flag, either
        // mark the IDR itself as short-term (and reset MaxLongTermFrameIdx
        // to "no long-term frame indices") or as long-term with
        // LongTermFrameIdx = 0 and MaxLongTermFrameIdx = 0.
        for e in dpb.iter_mut() {
            e.mark_all(RefMarking::Unused);
        }
        if long_term_reference_flag_for_idr {
            current_entry.marking = RefMarking::LongTerm;
            current_entry.long_term_frame_idx = 0;
        } else {
            current_entry.marking = RefMarking::ShortTerm;
        }
        current_entry.sync_field_markings();
        return false;
    }

    match adaptive_ops {
        Some(ops) => {
            let mmco5 = apply_mmco(dpb, ops, current_entry, current_frame_num, max_frame_num);
            // §8.2.5.1 step 3 — if current not marked as long-term by
            // MMCO 6, mark it as short-term.
            if !matches!(current_entry.marking, RefMarking::LongTerm) {
                current_entry.marking = RefMarking::ShortTerm;
            }
            current_entry.sync_field_markings();
            mmco5
        }
        None => {
            sliding_window_marking(
                dpb,
                max_num_ref_frames,
                current_frame_num,
                max_frame_num,
                Some(current_entry),
            );
            // §8.2.5.1 step 3.
            current_entry.marking = RefMarking::ShortTerm;
            current_entry.sync_field_markings();
            false
        }
    }
}

// ---------------------------------------------------------------------
// Tests — hand-computed from spec equations.
// ---------------------------------------------------------------------

