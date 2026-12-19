//! POC-ordered output queue per Annex C of ITU-T Rec. H.264 (08/2024).
//!
//! After each picture is decoded and reconstructed, the decoder calls
//! [`DpbOutput::push`]. Completed pictures are held until output order
//! (POC ascending) is resolvable; they then become available via
//! [`DpbOutput::pop_ready`] or [`DpbOutput::flush`] at end-of-stream.
//!
//! Spec references
//! ---------------
//! * §C.2.2 — "Storage and output of decoded pictures"
//! * §C.4   — "Bumping process" / output timing of decoded pictures
//! * §C.4.4 — "Marking decoded pictures as 'not needed for output'"
//! * §8.2.5.4 — MMCO op 5 resets the DPB; callers use [`DpbOutput::reset`]
//! * Annex A Table A-1 — per-level `MaxDpbMbs` → default `max_num_reorder_frames`
//! * §E.2.1 — SPS VUI `bitstream_restriction` overrides the default
//!
//! This module is the *output side* of the DPB — it orders completed
//! pictures by PicOrderCnt for display. Reference-picture storage used
//! by motion compensation lives in `ref_list.rs`.
//!
//! Picture payload type
//! --------------------
//! [`OutputEntry`] is generic over the picture payload `P` so this
//! module compiles independently of the still-in-flight `picture::Picture`
//! rewrite. Once `picture.rs` is filled in, callers parameterise this
//! queue with `OutputEntry<crate::picture::Picture>` (or the type alias
//! `DefaultDpbOutput`) and nothing else changes — ordering decisions
//! use the explicit `pic_order_cnt` + `frame_num` carried alongside.

#![allow(dead_code)]

#[allow(unused_imports)]
use crate::prelude::*;
/// A single entry in the output queue.
///
/// The picture payload `P` is opaque to this module: ordering is driven
/// solely by the `pic_order_cnt` / `frame_num` stored alongside it, per
/// Annex C.
#[derive(Debug, Clone)]
pub struct OutputEntry<P> {
    /// The decoded picture samples (opaque to ordering logic).
    pub picture: P,
    /// PicOrderCnt derived per §8.2.1 — governs *output* order.
    pub pic_order_cnt: i32,
    /// §7.4.3 `frame_num` — governs *decoding* order; used as POC
    /// tiebreaker per the §C.4 NOTE.
    pub frame_num: u32,
    /// §C.4 — set to true on insertion; cleared when the picture is
    /// emitted (bumped) and thereby transitions to "not needed for
    /// output".
    pub needed_for_output: bool,
}

/// POC-ordered output DPB.
///
/// The queue holds up to `max_num_reorder_frames` completed pictures;
/// a further insertion triggers a §C.4 bumping step, evicting the
/// lowest-POC entry to the caller.
pub struct DpbOutput<P> {
    /// Maximum entries held before bumping begins. Sourced from
    /// SPS VUI `bitstream_restriction::max_num_reorder_frames` (§E.2.1)
    /// when present, else the Annex A Table A-1 per-level default.
    pub max_num_reorder_frames: u32,
    /// §E.2.1 / §A.3.1 — upper bound on total DPB occupancy.
    /// Carried here for API completeness; enforcement of reference
    /// retention is `ref_list`'s job. This module never holds more
    /// than `max_num_reorder_frames` pictures anyway.
    pub max_dec_frame_buffering: u32,
    entries: Vec<OutputEntry<P>>,
}

impl<P> DpbOutput<P> {
    /// Create a new output DPB sized per §E.2.1 / Annex A Table A-1.
    pub fn new(max_num_reorder_frames: u32, max_dec_frame_buffering: u32) -> Self {
        Self {
            max_num_reorder_frames,
            max_dec_frame_buffering,
            entries: Vec::new(),
        }
    }

    /// §C.4 — Push a newly-decoded picture, bumping if the queue is full.
    ///
    /// If adding the entry would cause the queue to exceed
    /// `max_num_reorder_frames`, the lowest-POC entry currently held
    /// (per §C.4 ordering, tiebroken by `frame_num`) is returned and
    /// the new entry takes its place in the queue. Otherwise returns
    /// `None` and the picture stays queued until a later push / pop /
    /// flush.
    pub fn push(&mut self, mut entry: OutputEntry<P>) -> Option<OutputEntry<P>> {
        // §C.4: "picture is needed for output" on entry.
        entry.needed_for_output = true;

        let bumped = if self.entries.len() as u32 >= self.max_num_reorder_frames {
            self.bump_lowest()
        } else {
            None
        };

        self.entries.push(entry);
        bumped
    }

    /// §C.4 — Conservative bump: returns the lowest-POC entry only
    /// while the queue is at/over capacity.
    ///
    /// Per the Annex C bumping process, output is deferred until the
    /// queue cannot accept another picture without bumping. Callers
    /// that know the stream has ended should use [`flush`] instead.
    pub fn pop_ready(&mut self) -> Option<OutputEntry<P>> {
        if (self.entries.len() as u32) > self.max_num_reorder_frames {
            self.bump_lowest()
        } else {
            None
        }
    }

    /// §C.4 — End-of-stream: drain everything in POC-ascending order.
    ///
    /// This is the "no_output_of_prior_pics_flag == 0" / end-of-stream
    /// path of the bumping process, where every remaining picture
    /// marked "needed for output" is emitted.
    pub fn flush(&mut self) -> Vec<OutputEntry<P>> {
        // Sort ascending by POC, tie-break by frame_num (§C.4 NOTE).
        self.entries.sort_by(|a, b| {
            a.pic_order_cnt
                .cmp(&b.pic_order_cnt)
                .then(a.frame_num.cmp(&b.frame_num))
        });
        let mut out = crate::padrao::mem::take(&mut self.entries);
        for e in out.iter_mut() {
            e.needed_for_output = false;
        }
        out
    }

    /// §8.2.5.4 MMCO op 5 — resets the DPB.
    ///
    /// Per the spec, after MMCO 5 all reference pictures are marked
    /// "unused for reference" and any picture not yet output is still
    /// to be output (§C.4 bumping empties the DPB). This helper drains
    /// the queue in output order, giving the caller the final batch.
    pub fn reset(&mut self) -> Vec<OutputEntry<P>> {
        self.flush()
    }

    /// Number of pictures currently held in the output queue.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no picture is currently held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// §C.4 bumping primitive — remove and return the lowest-POC entry
    /// (ties broken by smaller `frame_num`). Returns `None` on empty.
    fn bump_lowest(&mut self) -> Option<OutputEntry<P>> {
        if self.entries.is_empty() {
            return None;
        }
        // Find index of min (poc, frame_num).
        let mut min_idx = 0usize;
        for i in 1..self.entries.len() {
            let a = &self.entries[i];
            let b = &self.entries[min_idx];
            if a.pic_order_cnt < b.pic_order_cnt
                || (a.pic_order_cnt == b.pic_order_cnt && a.frame_num < b.frame_num)
            {
                min_idx = i;
            }
        }
        let mut e = self.entries.remove(min_idx);
        // §C.4 — bumping transitions the picture to "not needed for output".
        e.needed_for_output = false;
        Some(e)
    }
}

/// Annex A Table A-1 — `MaxDpbMbs` per `level_idc`.
///
/// `level_idc` is the raw `u8` from §7.4.2.1.1; intermediate levels
/// (e.g. 2.1) are encoded as `10 * <level>` so `21 → 2.1`.
///
/// **Level 1b disambiguation**: `level_idc == 11` is shared between
/// Level 1.1 (MaxDpbMbs = 900) and Level 1b (MaxDpbMbs = 396, same as
/// Level 1). The two are distinguished by `constraint_set3_flag`
/// (§A.3.4.1) — when set, the stream signals Level 1b. For Baseline /
/// Constrained Baseline the spec also allows `level_idc == 9` to mean
/// Level 1b directly; we honour that path too.
///
/// Unknown `level_idc` values fall through to the lowest bucket
/// (MaxDpbMbs = 396) to minimise over-allocation while still
/// permitting at least one reference picture.
pub(crate) fn max_dpb_mbs_for_level(level_idc: u8, constraint_set3_flag: bool) -> u32 {
    match level_idc {
        9 => 396,  // Level 1b (Baseline / Constrained Baseline shorthand)
        10 => 396, // level 1
        11 => {
            if constraint_set3_flag {
                396 // Level 1b
            } else {
                900 // Level 1.1
            }
        }
        12 => 2_376, // level 1.2
        13 => 2_376, // level 1.3
        20 => 2_376, // level 2
        21 => 4_752, // level 2.1
        22 => 8_100, // level 2.2
        30 => 8_100, // level 3
        31 => 18_000,
        32 => 20_480,
        40 => 32_768,
        41 => 32_768,
        42 => 34_816,
        50 => 110_400,
        51 => 184_320,
        52 => 184_320,
        60 => 696_320,
        61 => 696_320,
        62 => 696_320,
        _ => 396, // conservative fallback
    }
}

