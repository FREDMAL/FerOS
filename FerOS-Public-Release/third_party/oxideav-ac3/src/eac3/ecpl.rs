//! Enhanced-coupling sub-band / band geometry — ATSC A/52:2018 Annex E
//! §E.2.3.3.16-19 + §E.3.5.2.
//!
//! Enhanced coupling (`ecplinu == 1`) reconstructs the high-frequency
//! transform coefficients of the fbw channels from a single shared
//! *enhanced coupling channel* plus per-band amplitude / angle / chaos
//! parameters (§E.3.5.5). Before any of that synthesis can run, the
//! decoder has to know the **band geometry**: which transform
//! coefficients (bins) belong to the enhanced-coupling region, how the
//! 22 fixed sub-bands of Table E3.7 are grouped into the variable
//! coupling *bands* that carry one coordinate each, and how many such
//! bands (`necplbnd`) exist for the current block.
//!
//! This module is the pure, spec-tabulated geometry layer. It carries:
//!
//! * [`begin_subbnd`] / [`end_subbnd`] — the Table E3.8 derivations of
//!   `ecpl_begin_subbnd` (from `ecplbegf`) and `ecpl_end_subbnd` (from
//!   `ecplendf`, or from the SPX begin when SPX is co-active).
//! * [`ECPL_SUBBND_TAB`] — Table E3.9 `ecplsubbndtab[]`, the starting
//!   transform-coefficient number of each of the 22 sub-bands (plus the
//!   one-past-the-end sentinel at index 22).
//! * [`DEFAULT_ECPL_BNDSTRC`] — Table E2.14 `defecplbndstrc[]`, the
//!   default banding used the first time enhanced coupling is active in
//!   a frame when `ecplbndstrce == 0`.
//! * [`necplbnd`] — §E.2.3.3.19 band-count derivation from the
//!   per-sub-band `ecplbndstrc[]` merge bits.
//! * [`band_bin_counts`] — the §E.3.5.5.1 `nbins_per_bnd_array[]`
//!   population: how many transform coefficients each enhanced coupling
//!   band spans.
//!
//! The geometry layer is kept isolated and unit-tested so the synthesis
//! steps that build on it (parameter processing, carrier reconstruction,
//! per-channel coefficient generation) start from a verified foundation.
//! The full §E.3.5.5 per-block synthesis is orchestrated by
//! [`synthesize_block`]; the cross-block random sources live on
//! [`EcplState`].
//!
//! As of round 300 the module also carries the **bitstream-syntax** layer
//! that sits on top of the geometry: [`parse_strategy`] reads the
//! §E.2.3.3.16-19 strategy fields and [`parse_coords`] reads the
//! §E.2.3.3.20-26 per-band amplitude / angle / chaos coordinates. These
//! advance the bit cursor exactly per the reference syntax so an
//! enhanced-coupling block can be walked without desync.
//!
//! Round 306 adds the **§E.3.5.5.2 / §E.3.5.5.3 parameter-processing**
//! layer: [`ampbnd`] / [`angle_value`] / [`chaos_value`] decode the
//! Table E3.10-E3.12 index triples, [`process_band_amplitudes`] applies
//! the §E.3.5.5.2 chaos amplitude modification, [`expand_bands_to_bins`]
//! fans the per-band values out to per-bin `ampbin[]`, and
//! [`interpolate_bin_angles`] implements the `ecplangleintrp == 1`
//! linear-interpolation path (§E.3.5.5.3). These turn the decoded index
//! triples into the per-bin amplitude / angle arrays the synthesis
//! consumes — pure tabulated arithmetic with no multi-block state.
//!
//! The next layer (added later) closes the §E.3.5.5.3 angle path with the
//! chaos × random de-correlation term and implements the §E.3.5.5.4
//! channel transform-coefficient generation (the per-bin complex product
//! against the reconstructed coupling channel `Z[k]`):
//! [`apply_decorrelation`], [`generate_channel_coeffs`], the
//! [`RandNoTrans`] init-once non-transient random array, [`gen_rand_trans`]
//! per-block transient random, and the [`synthesis_window`] `y[bin]`
//! factor. These are pure tabulated arithmetic over the carrier `Z[k]`.
//!
//! The final layer ([`reconstruct_carrier`]) implements §E.3.5.5.1: the
//! prev/curr/next windowed IMDCT + overlap-add + forward-DFT that produces
//! the non-aliased complex coupling channel `Z[k]` from the de-normalised
//! enhanced-coupling mantissas. The function takes all three blocks'
//! coefficient buffers (the cross-block state is owned by the caller), so
//! this whole module stays a pure, unit-tested layer end to end.
//!
//! The decoder-level *integration* is provided by [`synthesize_block`]
//! plus the cross-block [`EcplState`] (the §E.3.5.5.3 random
//! de-correlation sources): given the previous / current / next blocks'
//! de-normalised enhanced-coupling coefficients ([`EcplBlock`]), it runs
//! the full §E.3.5.5 "for each block" procedure and writes each coupled
//! channel's transform coefficients. The E-AC-3 dsp layer
//! (`super::dsp`) owns the bitstream extraction + per-block buffering and
//! calls into it.
//!
//! **Spec note (erratum):** the default-banding table is captioned
//! "Table E2.14" in the document's table-of-contents (and list of
//! tables) but is cross-referenced as "Table E2.13" from the body of
//! §E.2.3.3.18 — the latter collides with the *standard* coupling
//! default at the genuine Table E2.13. The two tables hold different
//! values; the enhanced-coupling values used here are those listed in
//! full under the §E.2.3.3.18 heading.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::imdct::{dft_512_forward, imdct_512_fft};
use crate::tables::WINDOW;
use crate::nucleo::bits::BitReader;
use crate::nucleo::{Error, Result};

/// Table E3.9 — `ecplsubbndtab[]`. The starting transform-coefficient
/// number of each of the 22 enhanced-coupling sub-bands, with a
/// one-past-the-end sentinel (`253`) at index 22 so the half-open span
/// of sub-band `s` is `ECPL_SUBBND_TAB[s] .. ECPL_SUBBND_TAB[s + 1]`.
///
/// Sub-bands 0..=3 are 6 bins wide (13..18, 19..24, 25..30, 31..36);
/// sub-bands 4..=21 are 12 bins wide. The enhanced-coupling region thus
/// spans transform coefficients 13..=252.
pub const ECPL_SUBBND_TAB: [usize; 23] = [
    13, 19, 25, 31, 37, 49, 61, 73, 85, 97, 109, 121, 133, 145, 157, 169, 181, 193, 205, 217, 229,
    241, 253,
];

/// Number of enhanced-coupling sub-bands defined by Table E3.7.
pub const N_ECPL_SUBBND: usize = 22;

/// Table E2.14 — `defecplbndstrc[]`. The default enhanced-coupling
/// banding structure, indexed by absolute sub-band number. A `true`
/// ('1') entry means "merge sub-band `s` into the previous band". Per
/// §E.2.3.3.19 the merge bits for sub-bands `<= max(ecpl_begin_subbnd,
/// 8)` are always zero (and not transmitted); the table reflects that —
/// sub-bands 0..=8 are all `false`, with the first merge at sub-band 9.
pub const DEFAULT_ECPL_BNDSTRC: [bool; N_ECPL_SUBBND] = {
    let mut t = [false; N_ECPL_SUBBND];
    // §E.2.3.3.18 default: sub-bands 0..8 → 0; then the per-row values.
    t[9] = true;
    // t[10] = false (12 → 0)
    t[11] = true;
    // t[12] = false
    t[13] = true;
    // t[14] = false
    t[15] = true;
    t[16] = true;
    t[17] = true;
    // t[18] = false
    t[19] = true;
    t[20] = true;
    t[21] = true;
    t
};

/// §E.2.3.3.16 — derive `ecpl_begin_subbnd` from the 4-bit `ecplbegf`
/// code (Table E3.8).
///
/// ```text
/// if (ecplbegf < 3)       ecpl_begin_subbnd = ecplbegf * 2
/// else if (ecplbegf < 13) ecpl_begin_subbnd = ecplbegf + 2
/// else                    ecpl_begin_subbnd = ecplbegf * 2 - 10
/// ```
#[inline]
pub fn begin_subbnd(ecplbegf: u8) -> usize {
    let f = ecplbegf as usize;
    if f < 3 {
        f * 2
    } else if f < 13 {
        f + 2
    } else {
        f * 2 - 10
    }
}

/// §E.2.3.3.17 — derive `ecpl_end_subbnd` (one greater than the highest
/// active enhanced-coupling sub-band), per Table E3.8.
///
/// When spectral extension is **not** in use the end sub-band is taken
/// directly from the 4-bit `ecplendf` code (`ecplendf + 7`). When SPX
/// **is** co-active the enhanced-coupling region is instead bounded by
/// the SPX begin so the two regions abut: `spxbegf + 5` for
/// `spxbegf < 6`, else `spxbegf * 2`. In the SPX-active case `ecplendf`
/// is not transmitted.
#[inline]
pub fn end_subbnd(spxinu: bool, ecplendf: u8, spxbegf: usize) -> usize {
    if !spxinu {
        ecplendf as usize + 7
    } else if spxbegf < 6 {
        spxbegf + 5
    } else {
        spxbegf * 2
    }
}

/// §E.2.3.3.19 — number of enhanced-coupling bands.
///
/// ```text
/// necplbnd  = ecpl_end_subbnd - ecpl_begin_subbnd;
/// necplbnd -= sum(ecplbndstrc[ecpl_begin_subbnd ..= ecpl_end_subbnd-1])
/// ```
///
/// Each set merge bit collapses one sub-band into the previous band, so
/// the count is the number of sub-bands in the active span minus the
/// number of merges. `bndstrc` is indexed by absolute sub-band number.
#[inline]
pub fn necplbnd(begin: usize, end: usize, bndstrc: &[bool; N_ECPL_SUBBND]) -> usize {
    let span = end.saturating_sub(begin);
    // Clamp the slice bounds so an inverted or out-of-grid `begin..end`
    // (only reachable on malformed input — `parse_strategy` rejects it
    // upstream) cannot panic: `lo > hi` would be an invalid range.
    let lo = begin.min(N_ECPL_SUBBND);
    let hi = end.min(N_ECPL_SUBBND).max(lo);
    let merges = bndstrc[lo..hi].iter().filter(|&&b| b).count();
    span - merges
}

/// §E.3.5.5.1 — populate `nbins_per_bnd_array[]`: the number of
/// transform-coefficient bins spanned by each enhanced-coupling band.
///
/// Walking the active sub-band span, a `0` merge bit opens a new band
/// and a `1` merge bit extends the current band; each sub-band
/// contributes `ecplsubbndtab[s+1] - ecplsubbndtab[s]` bins (6 for the
/// narrow low sub-bands, 12 for the rest). The returned vector has
/// length [`necplbnd`].
pub fn band_bin_counts(begin: usize, end: usize, bndstrc: &[bool; N_ECPL_SUBBND]) -> Vec<usize> {
    let mut counts: Vec<usize> = Vec::new();
    // `begin..end` is validated `< N_ECPL_SUBBND` and non-empty by
    // `parse_strategy`; clamp here too so a stray inverted range from a
    // future caller degrades to an empty walk instead of a panic.
    let lo = begin.min(ECPL_SUBBND_TAB.len().saturating_sub(1));
    let hi = end.min(N_ECPL_SUBBND).max(lo);
    for sbnd in lo..hi {
        let bins = ECPL_SUBBND_TAB[sbnd + 1] - ECPL_SUBBND_TAB[sbnd];
        if !bndstrc[sbnd] {
            // New band.
            counts.push(bins);
        } else if let Some(last) = counts.last_mut() {
            // Merge into the current band.
            *last += bins;
        } else {
            // Defensive: a leading merge bit with no open band. The spec
            // guarantees `ecplbndstrc[begin] == 0`, so this can only be
            // reached on malformed input; treat it as a new band.
            counts.push(bins);
        }
    }
    counts
}

/// First transform-coefficient number of the enhanced-coupling region
/// for the given begin sub-band (Table E3.9 lookup). This is where the
/// shared enhanced-coupling channel starts; below it every channel is
/// independently coded.
#[inline]
pub fn begin_bin(begin: usize) -> usize {
    ECPL_SUBBND_TAB[begin.min(N_ECPL_SUBBND)]
}

/// One-past-the-last transform-coefficient number of the
/// enhanced-coupling region for the given end sub-band (Table E3.9
/// lookup).
#[inline]
pub fn end_bin(end: usize) -> usize {
    ECPL_SUBBND_TAB[end.min(N_ECPL_SUBBND)]
}

/// Maximum number of enhanced-coupling bands. Equals [`N_ECPL_SUBBND`]
/// (no merge bits → every sub-band is its own band), so a fixed-size
/// per-band buffer never overflows.
pub const MAX_ECPL_BND: usize = N_ECPL_SUBBND;

/// The decoded **enhanced-coupling strategy** for a block (§E.2.3.3.16-19).
///
/// This is the resolved geometry the coordinate parse + the eventual
/// §E.3.5.5 synthesis consume: the active sub-band span, the per-sub-band
/// merge structure, and the derived band count. It is produced by
/// [`parse_strategy`] from the `cplstre[blk] && cplinu[blk] && ecplinu`
/// branch of Table E1.4, or carried forward unchanged on a block whose
/// `cplstre[blk]` is `0` (strategy reuse).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EcplStrategy {
    /// Raw `ecplbegf` (§E.2.3.3.16) — the 4-bit begin-frequency code as
    /// transmitted, before the [`begin_subbnd`] mapping. Retained because
    /// the §E.3.3.2 `nrematbd` derivation thresholds the raw code directly
    /// (0/1/2/<5), not the derived sub-band index.
    pub ecplbegf: u8,
    /// `ecpl_begin_subbnd` — index of the first active sub-band
    /// (§E.2.3.3.16).
    pub begin_subbnd: usize,
    /// `ecpl_end_subbnd` — one greater than the highest active sub-band
    /// (§E.2.3.3.17).
    pub end_subbnd: usize,
    /// Resolved `ecplbndstrc[]`, indexed by absolute sub-band number: a
    /// `true` entry merges that sub-band into the previous band.
    pub bndstrc: [bool; N_ECPL_SUBBND],
    /// `necplbnd` — number of enhanced-coupling bands (§E.2.3.3.19).
    pub necplbnd: usize,
}

impl EcplStrategy {
    /// First transform-coefficient (bin) of the enhanced-coupling region.
    #[inline]
    pub fn begin_bin(&self) -> usize {
        begin_bin(self.begin_subbnd)
    }

    /// One-past-the-last transform-coefficient (bin) of the region.
    #[inline]
    pub fn end_bin(&self) -> usize {
        end_bin(self.end_subbnd)
    }

    /// Per-band bin counts (`nbins_per_bnd_array[]`, §E.3.5.5.1).
    #[inline]
    pub fn band_bin_counts(&self) -> Vec<usize> {
        band_bin_counts(self.begin_subbnd, self.end_subbnd, &self.bndstrc)
    }
}

/// Parse the enhanced-coupling **strategy** block (§E.2.3.3.16-19 / the
/// `ecplinu` arm of Table E1.4, reached only when
/// `cplstre[blk] && cplinu[blk] && ecplinu`).
///
/// Field order (each `read_u32` advances the cursor exactly as the
/// reference syntax does):
///
/// 1. `ecplbegf` (4 bits) → `ecpl_begin_subbnd` via [`begin_subbnd`].
/// 2. `ecplendf` (4 bits) **only when SPX is off**; when SPX is active
///    `ecpl_end_subbnd` is derived from `spxbegf` and `ecplendf` is *not*
///    transmitted ([`end_subbnd`]).
/// 3. `ecplbndstrce` (1 bit). When set, the per-sub-band merge bits
///    `ecplbndstrc[sbnd]` follow for
///    `sbnd in [max(9, ecpl_begin_subbnd + 1), ecpl_end_subbnd)` — the
///    sub-bands up to and including `max(8, ecpl_begin_subbnd)` are known
///    to be `0` and are never sent (§E.2.3.3.19).
///
/// `ecplbndstrce == 0` means *use the default / reuse the previous*
/// structure. The caller supplies `prev_bndstrc`: pass
/// [`DEFAULT_ECPL_BNDSTRC`] on the first block of the frame that enables
/// enhanced coupling, or the previously-decoded structure on a later
/// block (§E.2.3.3.18). When `ecplbndstrce == 1` the supplied default is
/// ignored and a fresh all-`false` base is populated from the wire bits.
pub fn parse_strategy(
    br: &mut BitReader<'_>,
    spxinu: bool,
    spxbegf: usize,
    prev_bndstrc: &[bool; N_ECPL_SUBBND],
) -> Result<EcplStrategy> {
    let ecplbegf = br.read_u32(4)? as u8;
    let begin = begin_subbnd(ecplbegf);
    let ecplendf = if spxinu { 0 } else { br.read_u32(4)? as u8 };
    let end = end_subbnd(spxinu, ecplendf, spxbegf);

    // §E.2.3.3.16-17: the enhanced-coupling region must be a non-empty
    // span within the valid sub-band grid. `ecplbegf`/`ecplendf` are raw
    // 4-bit codes, so a malformed frame can decode to `begin >= end` or
    // `end > N_ECPL_SUBBND` — e.g. `ecplbegf == 15` (begin = 20) paired
    // with a low `ecplendf`. Left unchecked, the inverted `begin..end`
    // range panics the band-structure slicing in `necplbnd` /
    // `band_bin_counts`. Reject here (mirroring the §E.2.3.3.4-6 SPX
    // sub-band-range guard in `eac3::dsp`) so adversarial input yields a
    // recoverable decode error instead of a process abort.
    if begin >= end || end > N_ECPL_SUBBND {
        return Err(Error::invalid(
            "eac3 ecpl: enhanced-coupling sub-band range invalid \
             (begin >= end or end > N_ECPL_SUBBND)",
        ));
    }

    let ecplbndstrce = br.read_u32(1)? != 0;
    let mut bndstrc = if ecplbndstrce {
        // Fresh structure from the wire. Sub-bands up to and including
        // max(8, begin) are implicitly 0 and not transmitted; the loop
        // starts at max(9, begin + 1). The merge bit for the very first
        // active sub-band is therefore never sent — it always starts a
        // band (§E.2.3.3.19).
        let mut t = [false; N_ECPL_SUBBND];
        let lo = (begin + 1).max(9);
        for sbnd in lo..end.min(N_ECPL_SUBBND) {
            t[sbnd] = br.read_u32(1)? != 0;
        }
        t
    } else {
        // Reuse the default (first block) or the previous block's
        // structure (later block) — no bits consumed.
        *prev_bndstrc
    };
    // §E.2.3.3.19: "the elements of the array corresponding to the
    // sub-bands up to and including ecpl_begin_subbnd or 8 (whichever
    // is greater), are always zero". This must be enforced on the
    // RESOLVED structure too: the Table E2.14 default carries a merge
    // bit at sub-band 9, and a region beginning there (ecplbegf == 7)
    // would otherwise count a phantom merge — `necplbnd` and the
    // §E.3.5.5.1 band walk would disagree by one band, desyncing every
    // coordinate field that follows.
    for slot in bndstrc
        .iter_mut()
        .take((begin.max(8) + 1).min(N_ECPL_SUBBND))
    {
        *slot = false;
    }

    let necplbnd = necplbnd(begin, end, &bndstrc);
    Ok(EcplStrategy {
        ecplbegf,
        begin_subbnd: begin,
        end_subbnd: end,
        bndstrc,
        necplbnd,
    })
}

/// Per-channel decoded enhanced-coupling **parameters** for a block
/// (§E.2.3.3.21-26). Only channels in coupling carry an entry; the angle
/// and chaos arrays of the *first* coupled channel are spec-fixed to `0`
/// and not transmitted, so they stay empty on that channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EcplChannelParams {
    /// `ecplparam1e[ch]` — amplitudes present this block.
    pub param1e: bool,
    /// `ecplparam2e[ch]` — angle + chaos present this block.
    pub param2e: bool,
    /// `ecplamp[ch][bnd]` — 5-bit amplitude index per band (present iff
    /// `param1e`).
    pub amp: Vec<u8>,
    /// `ecplangle[ch][bnd]` — 6-bit angle index per band (present iff
    /// `param2e` and not the first coupled channel).
    pub angle: Vec<u8>,
    /// `ecplchaos[ch][bnd]` — 3-bit chaos index per band (present iff
    /// `param2e` and not the first coupled channel).
    pub chaos: Vec<u8>,
    /// `ecpltrans[ch]` — transient-present flag (not transmitted for the
    /// first coupled channel, where it is `false`).
    pub trans: bool,
}

/// The decoded enhanced-coupling **coordinate** block for one audio block
/// (§E.2.3.3.20-26 / the `ecplinu` arm of the coupling-coordinate loop in
/// Table E1.4, reached when `cplinu[blk] && ecplinu`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EcplCoords {
    /// `ecplangleintrp` — angle-interpolation flag (§E.2.3.3.20).
    pub angleintrp: bool,
    /// Per-front-channel parameters, indexed by channel number. Channels
    /// not in coupling carry a default (all-`false`) entry.
    pub channels: Vec<EcplChannelParams>,
}

/// Parse the enhanced-coupling **coordinate** block (§E.2.3.3.20-26).
///
/// `nfchans` is the number of full-bandwidth channels; `chincpl[ch]`
/// flags which of them are in coupling. `firstcplcos[ch]` is the
/// per-channel "first coupling block this frame" marker (the same one the
/// standard-coupling `cplcoe` gate uses): on the first block a channel
/// enters coupling, its `ecplparam1e`/`ecplparam2e` are *implicit* (not
/// read from the wire) and all parameters are forced present — the spec
/// guarantees every channel transmits its full parameter set the first
/// time enhanced coupling is enabled. The marker is cleared in place so
/// later blocks read the explicit exist bits.
///
/// `necplbnd` is the band count from the active [`EcplStrategy`]. The
/// first coupled channel (`firstchincpl`) never carries `ecplparam2e`,
/// `ecplangle`, `ecplchaos`, or `ecpltrans` — its angle/chaos are
/// spec-fixed to `0` (§E.2.3.3.24-26).
pub fn parse_coords(
    br: &mut BitReader<'_>,
    nfchans: usize,
    chincpl: &[bool],
    firstcplcos: &mut [bool],
    necplbnd: usize,
) -> Result<EcplCoords> {
    let angleintrp = br.read_u32(1)? != 0;
    let mut channels = vec![EcplChannelParams::default(); nfchans];

    // firstchincpl = -1 → the first channel actually in coupling.
    let mut firstchincpl: Option<usize> = None;

    for ch in 0..nfchans {
        if !chincpl[ch] {
            // §E.2.3.3 "!chincpl[ch]" arm: re-arm the first-coupling
            // marker so a later block re-entering coupling treats its
            // parameters as implicit-present again.
            firstcplcos[ch] = true;
            continue;
        }
        let is_first = firstchincpl.is_none();
        if is_first {
            firstchincpl = Some(ch);
        }

        let (param1e, param2e) = if firstcplcos[ch] {
            // First block this channel is in coupling: parameters are
            // implicit. param1e is always 1; param2e is 1 only for
            // channels after the first coupled channel.
            firstcplcos[ch] = false;
            (true, !is_first)
        } else {
            let p1 = br.read_u32(1)? != 0;
            // param2e is transmitted only for channels after the first
            // coupled channel; the first coupled channel's angle/chaos
            // are fixed to 0, so it has no param2e bit.
            let p2 = if !is_first {
                br.read_u32(1)? != 0
            } else {
                false
            };
            (p1, p2)
        };

        let mut params = EcplChannelParams {
            param1e,
            param2e,
            ..Default::default()
        };

        if param1e {
            params.amp.reserve_exact(necplbnd);
            for _ in 0..necplbnd {
                params.amp.push(br.read_u32(5)? as u8);
            }
        }
        if param2e {
            params.angle.reserve_exact(necplbnd);
            params.chaos.reserve_exact(necplbnd);
            for _ in 0..necplbnd {
                params.angle.push(br.read_u32(6)? as u8);
                params.chaos.push(br.read_u32(3)? as u8);
            }
        }
        // ecpltrans[ch] is transmitted only for channels after the first
        // coupled channel.
        if !is_first {
            params.trans = br.read_u32(1)? != 0;
        }

        channels[ch] = params;
    }

    Ok(EcplCoords {
        angleintrp,
        channels,
    })
}

/// §2.3.3.21-22 reuse semantics: when `ecplparam1e[ch] == 0` the
/// previously transmitted amplitudes for that channel are reused, and
/// when `ecplparam2e[ch] == 0` the previously transmitted angle + chaos
/// values are reused. [`parse_coords`] leaves the corresponding vectors
/// empty on a reuse block; this merges the prior block's values into the
/// fresh set so the §E.3.5.5 synthesis sees the persistent coordinates.
///
/// Values are only carried when the prior vector's length matches the
/// active band count (`necplbnd`) — a mid-frame strategy change that
/// alters the banding invalidates stale coordinates (the spec requires
/// retransmission in that case; degrading to silence is the defensive
/// fallback for a malformed stream).
pub fn merge_reused_params(curr: &mut EcplCoords, prev: &EcplCoords, necplbnd: usize) {
    for (ch, params) in curr.channels.iter_mut().enumerate() {
        let Some(prior) = prev.channels.get(ch) else {
            continue;
        };
        if !params.param1e && params.amp.is_empty() && prior.amp.len() == necplbnd {
            params.amp = prior.amp.clone();
        }
        if !params.param2e && params.angle.is_empty() && prior.angle.len() == necplbnd {
            params.angle = prior.angle.clone();
            params.chaos = prior.chaos.clone();
        }
    }
}

// ===========================================================================
// §E.3.5.5.2 / §E.3.5.5.3 — enhanced-coupling parameter processing
// ===========================================================================
//
// This layer turns the decoded per-band index triples (`ecplamp` /
// `ecplangle` / `ecplchaos` carried in [`EcplChannelParams`]) into the
// per-*bin* amplitude and angle arrays the §E.3.5.5.4 complex-product
// synthesis consumes. It is pure tabulated arithmetic over the active
// band geometry — no multi-block state, no FFT.
//
// The §E.3.5.5.3 closing de-correlation step, the §E.3.5.5.4 complex
// synthesis, and the §E.3.5.5.1 carrier reconstruction
// ([`reconstruct_carrier`]) are all added below this block. The remaining
// work outside this pure layer is the decoder-level integration that
// supplies the prev/curr/next mantissa buffers and consumes the per-channel
// coefficients.

/// Table E3.10 — `ecplampexptab[]`. The binary exponent (right-shift
/// count) applied to the mantissa for each 5-bit `ecplamp` index. Index
/// 31 (minus-infinity dB) has no exponent and is handled specially in
/// [`ampbnd`]; its slot here is `0` and never read on that path.
pub const ECPL_AMP_EXP_TAB: [u8; 32] = [
    0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 0,
];

/// Table E3.10 — `ecplampmanttab[]`. The 6-bit mantissa for each 5-bit
/// `ecplamp` index (the `/32` in [`ampbnd`] applies the implicit binary
/// point). Index 31 is `0x00` (minus-infinity dB → amplitude 0).
pub const ECPL_AMP_MANT_TAB: [u8; 32] = [
    0x20, 0x1b, 0x17, 0x13, 0x10, 0x1b, 0x17, 0x13, 0x10, 0x1b, 0x17, 0x13, 0x10, 0x1b, 0x17, 0x13,
    0x10, 0x1b, 0x17, 0x13, 0x10, 0x1b, 0x17, 0x13, 0x10, 0x1b, 0x17, 0x13, 0x10, 0x1b, 0x17, 0x00,
];

/// Table E3.11 — `ecplangletab[]`. The band phase angle (in the spec's
/// normalised `-1.0 ..= 1.0` units, representing `-pi ..= pi`) for each
/// 6-bit `ecplangle` index. Codes 0..=31 are the non-negative angles
/// `0.0, 0.03125, … 0.96875`; codes 32..=63 are the negative angles
/// `-1.0, -0.96875, … -0.03125`.
pub const ECPL_ANGLE_TAB: [f32; 64] = {
    let mut t = [0.0f32; 64];
    let mut i = 0;
    while i < 32 {
        t[i] = i as f32 / 32.0;
        i += 1;
    }
    let mut i = 32;
    while i < 64 {
        t[i] = -1.0 + (i - 32) as f32 / 32.0;
        i += 1;
    }
    t
};

/// Table E3.12 — `ecplchaostab[]`. The chaos scaling factor (in
/// `0.0 ..= -1.0`) for each 3-bit `ecplchaos` index. The values are the
/// eighths `-k/7` for `k = 0..=7`.
pub const ECPL_CHAOS_TAB: [f32; 8] = [
    0.0, -0.142857, -0.285714, -0.428571, -0.571429, -0.714286, -0.857143, -1.0,
];

/// §E.3.5.5.2 — the band amplitude `ampbnd[ch][bnd]` for a single 5-bit
/// `ecplamp` index, *before* the chaos modification.
///
/// ```text
/// if (ecplamp == 31)  ampbnd = 0
/// else                ampbnd = (ecplampmanttab[ecplamp] / 32) >> ecplampexptab[ecplamp]
/// ```
///
/// The spec's `>> exp` is a fixed-point right shift, i.e. division by
/// `2^exp`; we evaluate it in floating point as `(mant / 32) / 2^exp`.
/// Index 0 (`mant = 0x20`, `exp = 0`) yields `1.0` (0 dB); index 30
/// (`mant = 0x17`, `exp = 7`) yields `≈ 0.005615` (≈ -45.01 dB); index
/// 31 yields `0.0` (minus-infinity dB).
#[inline]
pub fn ampbnd(ecplamp: u8) -> f32 {
    let idx = (ecplamp & 0x1f) as usize;
    if idx == 31 {
        return 0.0;
    }
    let mant = ECPL_AMP_MANT_TAB[idx] as f32 / 32.0;
    let exp = ECPL_AMP_EXP_TAB[idx] as i32;
    mant / 2f32.powi(exp)
}

/// §E.3.5.5.2 — the chaos value `chaos[ch][bnd]` for a single 3-bit
/// `ecplchaos` index. The first coupled channel always reads `0.0`
/// regardless of the index (its chaos/angle are spec-fixed to zero).
#[inline]
pub fn chaos_value(ecplchaos: u8, is_first_coupled: bool) -> f32 {
    if is_first_coupled {
        0.0
    } else {
        ECPL_CHAOS_TAB[(ecplchaos & 0x07) as usize]
    }
}

/// §E.3.5.5.3 — the band angle `angle[ch][bnd]` for a single 6-bit
/// `ecplangle` index. The first coupled channel always reads `0.0`.
#[inline]
pub fn angle_value(ecplangle: u8, is_first_coupled: bool) -> f32 {
    if is_first_coupled {
        0.0
    } else {
        ECPL_ANGLE_TAB[(ecplangle & 0x3f) as usize]
    }
}

/// §E.3.5.5.2 — the fully-processed per-band amplitudes for one channel,
/// including the chaos modification.
///
/// For each band, [`ampbnd`] converts the `ecplamp` index to a linear
/// gain, then the chaos modification
///
/// ```text
/// if (ecpltrans == 0 && ch != firstchincpl)
///     ampbnd[bnd] *= 1 + 0.38 * chaos[bnd]
/// ```
///
/// scales it (note `chaos` is `<= 0`, so this *reduces* the amplitude of
/// non-transient, non-first coupled channels). `is_first_coupled` carries
/// the `ch == firstchincpl` test; `trans` carries `ecpltrans[ch]`.
///
/// Returns a vector of length `necplbnd` (the length of `params.amp`).
pub fn process_band_amplitudes(params: &EcplChannelParams, is_first_coupled: bool) -> Vec<f32> {
    let mut out = Vec::with_capacity(params.amp.len());
    for (bnd, &amp_idx) in params.amp.iter().enumerate() {
        let mut a = ampbnd(amp_idx);
        // The chaos modification applies only to non-first coupled
        // channels with no transient. `chaos`/`angle` are only present
        // for those channels (param2e), so a missing entry means 0.
        if !params.trans && !is_first_coupled {
            let chaos_idx = params.chaos.get(bnd).copied().unwrap_or(0);
            let chaos = chaos_value(chaos_idx, is_first_coupled);
            a *= 1.0 + 0.38 * chaos;
        }
        out.push(a);
    }
    out
}

/// §E.3.5.5.2 — expand per-band values to per-sub-band then per-bin.
///
/// `band_vals` holds one value per enhanced-coupling *band*; this fans
/// each band's value out across every transform-coefficient bin it spans,
/// using the merge structure `bndstrc[]` to walk the same band boundaries
/// the parse used. The returned vector is indexed by *bin offset from
/// `begin_bin`* (i.e. element `0` is transform coefficient
/// `ecplsubbndtab[begin_subbnd]`), with length
/// `end_bin(end) - begin_bin(begin)`.
///
/// This is the §E.3.5.5.2 `ampbin[ch][bin]` reconstruction; the same
/// fan-out applies to the no-interpolation angle path (§E.3.5.5.3) and to
/// the per-bin chaos / random expansion.
pub fn expand_bands_to_bins(
    begin: usize,
    end: usize,
    bndstrc: &[bool; N_ECPL_SUBBND],
    band_vals: &[f32],
) -> Vec<f32> {
    let total = end_bin(end).saturating_sub(begin_bin(begin));
    let mut out = Vec::with_capacity(total);
    // `bnd` tracks the current band index into `band_vals`. The first
    // active sub-band always opens band 0 (its merge bit is never sent).
    let mut bnd: isize = -1;
    for sbnd in begin..end.min(N_ECPL_SUBBND) {
        if !bndstrc[sbnd] {
            bnd += 1;
        }
        let val = if bnd >= 0 {
            band_vals.get(bnd as usize).copied().unwrap_or(0.0)
        } else {
            // Defensive: a leading merge bit (spec guarantees the first
            // active sub-band starts a band, so this is malformed input).
            band_vals.first().copied().unwrap_or(0.0)
        };
        let nbins = ECPL_SUBBND_TAB[sbnd + 1] - ECPL_SUBBND_TAB[sbnd];
        for _ in 0..nbins {
            out.push(val);
        }
    }
    out
}

/// §E.3.5.5.3 — per-bin angle reconstruction with linear interpolation
/// between band centres (the `ecplangleintrp == 1` path).
///
/// `band_angles` holds one angle per band (the [`angle_value`] outputs);
/// `nbins_per_bnd` holds the bin count of each band (from
/// [`band_bin_counts`]). The result is one angle per bin across the
/// active region, length `sum(nbins_per_bnd)`. Angles wrap into the
/// `-1.0 ..= 1.0` interval after each interpolation step, exactly as the
/// reference pseudo-code's `while` guards do.
///
/// The single-band case (`nbands < 2`) has no inter-band slope, so the
/// one band's angle is simply fanned across all its bins.
pub fn interpolate_bin_angles(band_angles: &[f32], nbins_per_bnd: &[usize]) -> Vec<f32> {
    let nbands = band_angles.len().min(nbins_per_bnd.len());
    let total: usize = nbins_per_bnd.iter().take(nbands).sum();
    let mut out = vec![0.0f32; total];
    if nbands == 0 {
        return out;
    }
    if nbands == 1 {
        for slot in out.iter_mut() {
            *slot = band_angles[0];
        }
        return out;
    }

    let mut bin: usize = 0;
    for bnd in 1..nbands {
        let nbins_prev = nbins_per_bnd[bnd - 1];
        let nbins_curr = nbins_per_bnd[bnd];
        let angle_prev = band_angles[bnd - 1];
        let mut angle_curr = band_angles[bnd];
        // Unwrap the current band angle to within one step of the prev.
        while (angle_curr - angle_prev) > 1.0 {
            angle_curr -= 2.0;
        }
        while (angle_prev - angle_curr) > 1.0 {
            angle_curr += 2.0;
        }
        let slope = (angle_curr - angle_prev) / ((nbins_curr + nbins_prev) as f32 / 2.0);

        // Lower half of the first band (walks downward from the centre).
        if bnd == 1 && nbins_prev > 1 {
            let (mut y, mut down_bin): (f32, usize);
            if nbins_prev.is_multiple_of(2) {
                y = angle_prev - slope / 2.0;
                down_bin = nbins_prev / 2 - 1;
            } else {
                y = angle_prev - slope;
                down_bin = (nbins_prev - 3) / 2;
            }
            let count = down_bin + 1;
            for _ in 0..count {
                let ytmp = y;
                while y > 1.0 {
                    y -= 2.0;
                }
                while y < -1.0 {
                    y += 2.0;
                }
                out[down_bin] = y;
                down_bin = down_bin.saturating_sub(1);
                y = ytmp - slope;
            }
            bin = count;
        }

        let (mut y, count): (f32, usize) = if nbins_prev.is_multiple_of(2) {
            (angle_prev + slope / 2.0, nbins_curr / 2 + nbins_prev / 2)
        } else {
            (angle_prev, nbins_curr / 2 + nbins_prev.div_ceil(2))
        };
        for _ in 0..count {
            let ytmp = y;
            while y > 1.0 {
                y -= 2.0;
            }
            while y < -1.0 {
                y += 2.0;
            }
            if bin < total {
                out[bin] = y;
                bin += 1;
            }
            y = ytmp + slope;
        }

        // Finish the last band when this is the final iteration. The
        // reference carries `y`/`slope` out of the loop and runs one
        // closing pass; we mirror that by detecting the last band here.
        if bnd == nbands - 1 {
            let last_count = if nbins_curr.is_multiple_of(2) {
                nbins_curr / 2
            } else {
                nbins_curr / 2 + 1
            };
            for _ in 0..last_count {
                let ytmp = y;
                while y > 1.0 {
                    y -= 2.0;
                }
                while y < -1.0 {
                    y += 2.0;
                }
                if bin < total {
                    out[bin] = y;
                    bin += 1;
                }
                y = ytmp + slope;
            }
        }
    }

    out
}

// ===========================================================================
// §E.3.5.5.3 (closing) / §E.3.5.5.4 — de-correlation + complex synthesis
// ===========================================================================
//
// This layer closes the §E.3.5.5.3 angle path (the chaos × random
// de-correlation added to each bin angle) and implements the §E.3.5.5.4
// channel transform-coefficient generation (the per-bin complex product
// against the reconstructed enhanced-coupling channel `Z[k]`).
//
// It consumes the per-bin amplitude / angle arrays produced by the r306
// parameter-processing layer plus the per-bin `chaos` array (the same
// `expand_bands_to_bins` fan-out applied to the band chaos values) and a
// per-bin `rand` array (this module's [`RandNoTrans`] for non-transient
// channels, [`gen_rand_trans`] expanded for transient channels). The
// §E.3.5.5.1 carrier reconstruction that turns the de-normalised
// enhanced-coupling mantissas into the complex carrier `Z[k]` is
// implemented further below in [`reconstruct_carrier`]; the caller owns the
// cross-block mantissa buffers and feeds them in.

/// §E.3.5.5.4 — the post-FFT MDCT synthesis window factor
/// `y[bin] = cos(2π · (N/4 + 0.5) / N · (bin + 0.5))` for the 512-point
/// transform (`N = 512`). The final real coefficient combines `y[bin]`
/// with the mirror `y[N/2 - 1 - bin]` per the spec's
/// `chmant = -2·(y[bin]·Zr + y[N/2-1-bin]·Zi)`.
#[inline]
pub fn synthesis_window(bin: usize, n: usize) -> f32 {
    let nf = n as f32;
    let arg = 2.0 * crate::padrao::f32::consts::PI * (nf / 4.0 + 0.5) / nf * (bin as f32 + 0.5);
    arg.cos()
}

/// §E.3.5.5.3 (closing) — the de-correlation random sequence for a
/// **non-transient** channel: `rand_notrans[ch][bin]`.
///
/// Per spec these values must be (a) uniformly distributed on `-1.0 ..=
/// 1.0`, (b) unique for each bin and channel, and (c) generated **once**
/// (e.g. at decoder init) and held constant for every block of every
/// frame. The generator itself is non-normative ("a scaled array of
/// random values"); a deterministic xorshift seeded per channel satisfies
/// all three properties while keeping decodes reproducible.
///
/// The struct caches one full array of `N/2 = 256` values per channel so a
/// repeated block lookup is a cheap index, matching the spec's
/// "generated once" requirement.
#[derive(Clone, Debug)]
pub struct RandNoTrans {
    /// One `[-1, 1]` value per transform-coefficient bin (`0 .. N/2`).
    vals: Vec<f32>,
}

impl RandNoTrans {
    /// Build the per-bin random array for one channel. `n` is the
    /// transform size (512); the array holds `n / 2` values. `ch` seeds
    /// the generator so each channel gets a distinct, stable sequence.
    pub fn new(ch: usize, n: usize) -> Self {
        let half = n / 2;
        // Seed per channel; a non-zero seed is required for xorshift.
        let mut lfsr: u32 = 0x9E37_79B9 ^ (ch as u32).wrapping_mul(0x0100_0193).wrapping_add(1);
        if lfsr == 0 {
            lfsr = 1;
        }
        let mut vals = Vec::with_capacity(half);
        for _ in 0..half {
            vals.push(uniform_pm1(&mut lfsr));
        }
        Self { vals }
    }

    /// The cached `rand_notrans` value for `bin` (0-based from
    /// transform-coefficient 0). Out-of-range bins return `0.0`.
    #[inline]
    pub fn get(&self, bin: usize) -> f32 {
        self.vals.get(bin).copied().unwrap_or(0.0)
    }
}

/// §E.3.5.5.3 (closing) — the de-correlation random sequence for a
/// **transient** channel: `rand_trans[ch][bnd]`, one fresh value per
/// **band** generated for every block (the band values are afterward fanned
/// out to bins by [`expand_bands_to_bins`], exactly like the chaos array).
///
/// Per spec these are uniform on `-1.0 ..= 1.0`, unique per band and
/// channel, and **new for each block** (in contrast to the non-transient
/// init-once array). The caller threads a mutable LFSR state so successive
/// blocks advance the sequence; `nbands` band values are produced.
pub fn gen_rand_trans(lfsr: &mut u32, nbands: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(nbands);
    for _ in 0..nbands {
        out.push(uniform_pm1(lfsr));
    }
    out
}

/// One xorshift step mapped to a uniform value on `[-1, 1]`. Shared by the
/// non-transient and transient de-correlation generators.
#[inline]
fn uniform_pm1(lfsr: &mut u32) -> f32 {
    let mut x = *lfsr;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    if x == 0 {
        x = 1;
    }
    *lfsr = x;
    (x as f32 / u32::MAX as f32) * 2.0 - 1.0
}

/// §E.3.5.5.3 (closing) — add the chaos-scaled random de-correlation term
/// to each per-bin angle and re-wrap into `-1.0 ..= 1.0`.
///
/// ```text
/// angle[ch][bin] += chaos[ch][bin] * rand[ch][bin];
/// if (angle < -1.0)       angle += 2.0;
/// else if (angle >= 1.0)  angle -= 2.0;
/// ```
///
/// `angles`, `chaos`, and `rand` are all per-bin arrays of equal length
/// (the `chaos` band values fanned out by [`expand_bands_to_bins`]; the
/// `rand` array is either the [`RandNoTrans`] cache for a non-transient
/// channel or the fanned-out [`gen_rand_trans`] band values for a transient
/// channel). The wrap is the spec's single-step fold — `chaos` is
/// `0.0 ..= -1.0` and `rand` is `-1.0 ..= 1.0`, so the product is within
/// `±1.0` and one fold suffices.
pub fn apply_decorrelation(angles: &mut [f32], chaos: &[f32], rand: &[f32]) {
    for (bin, a) in angles.iter_mut().enumerate() {
        let c = chaos.get(bin).copied().unwrap_or(0.0);
        let r = rand.get(bin).copied().unwrap_or(0.0);
        *a += c * r;
        if *a < -1.0 {
            *a += 2.0;
        } else if *a >= 1.0 {
            *a -= 2.0;
        }
    }
}

/// §E.3.5.5.4 — generate the individual-channel transform coefficients
/// from the reconstructed enhanced-coupling channel.
///
/// For each bin in the active region the spec forms the complex product of
/// the carrier `Z[bin] = Zr + j·Zi` with the per-channel coordinate
/// `ampbin · e^{jπ·angle}`:
///
/// ```text
/// Zr_ch = Zr·amp·cos(π·angle) − Zi·amp·sin(π·angle)
/// Zi_ch = Zi·amp·cos(π·angle) + Zr·amp·sin(π·angle)
/// chmant[bin] = -2 · ( y[bin]·Zr_ch + y[N/2-1-bin]·Zi_ch )
/// ```
///
/// `zr` / `zi` are the per-bin real / imaginary parts of the carrier `Z`
/// over `bin = 0 .. N/2` (the §E.3.5.5.1 FFT output, supplied by the
/// caller); `ampbin` / `bin_angle` are the per-bin amplitude / angle
/// arrays for this channel, indexed by *offset from `begin_bin`*. The
/// result `chmant` is written at the absolute transform-coefficient index
/// `begin_bin + offset`. `n` is the transform size (512).
///
/// Bins outside `[begin_bin, begin_bin + ampbin.len())` are left
/// untouched, so the caller can pre-zero or pre-fill the low/independent
/// region.
#[allow(clippy::too_many_arguments)]
pub fn generate_channel_coeffs(
    zr: &[f32],
    zi: &[f32],
    ampbin: &[f32],
    bin_angle: &[f32],
    begin_bin: usize,
    n: usize,
    out: &mut [f32],
) {
    let half = n / 2;
    let span = ampbin.len().min(bin_angle.len());
    for offset in 0..span {
        let bin = begin_bin + offset;
        if bin >= half {
            break;
        }
        let amp = ampbin[offset];
        let angle = bin_angle[offset];
        let (s, c) = (crate::padrao::f32::consts::PI * angle).sin_cos();
        let zr_bin = zr.get(bin).copied().unwrap_or(0.0);
        let zi_bin = zi.get(bin).copied().unwrap_or(0.0);
        let zr_ch = zr_bin * amp * c - zi_bin * amp * s;
        let zi_ch = zi_bin * amp * c + zr_bin * amp * s;
        let y_bin = synthesis_window(bin, n);
        let y_mirror = synthesis_window(half - 1 - bin, n);
        let chmant = -2.0 * (y_bin * zr_ch + y_mirror * zi_ch);
        if let Some(slot) = out.get_mut(bin) {
            *slot = chmant;
        }
    }
}

// ===========================================================================
// §E.3.5.5.1 — enhanced-coupling channel processing (carrier `Z[k]`)
// ===========================================================================
//
// This closes the last deferred piece of §E.3.5.5: turning the
// de-normalised enhanced-coupling mantissas of the previous / current /
// next blocks into the non-aliased complex carrier `Z[k]` the
// §E.3.5.5.4 per-channel synthesis multiplies against. The procedure is
// stateful across blocks (it needs the prev + next block's coefficients),
// so the caller supplies all three buffers; the function itself is pure.
//
// The five spec steps:
//   1) zero-pad each block's ecpl mantissas into a length-N/2 MDCT buffer,
//   2) 512-sample IMDCT (§7.9.4.1 steps 1-5, windowed) of each buffer,
//   3) overlap-add prev's 2nd half + next's 1st half with curr,
//   4) apply the analysis window + xcos3/xsin3 oddly-stacked rotation,
//   5) forward DFT to obtain Z[k], k = 0..N-1.

/// §E.3.5.5.1 step 4 — `xcos3[n] = cos(π·n/N)` for `N = 512`.
#[inline]
fn xcos3(n: usize) -> f32 {
    (crate::padrao::f32::consts::PI * n as f32 / 512.0).cos()
}

/// §E.3.5.5.1 step 4 — `xsin3[n] = -sin(π·n/N)` for `N = 512`.
#[inline]
fn xsin3(n: usize) -> f32 {
    -(crate::padrao::f32::consts::PI * n as f32 / 512.0).sin()
}

/// §E.3.5.5.1 step 5 output — the non-aliased complex enhanced-coupling
/// carrier `Z[k]`, `k = 0 .. N-1` (`N = 512`), as parallel real/imag
/// arrays. Element `k` is `Zr[k] + j·Zi[k]`.
#[derive(Clone, Debug)]
pub struct EcplCarrier {
    /// Real part `Zr[k]`, `k = 0 .. 512`.
    pub zr: [f32; 512],
    /// Imaginary part `Zi[k]`, `k = 0 .. 512`.
    pub zi: [f32; 512],
}

/// §E.3.5.5.1 — reconstruct the non-aliased complex enhanced-coupling
/// channel `Z[k]` from the de-normalised enhanced-coupling mantissas of
/// the previous, current and next blocks.
///
/// `prev` / `curr` / `next` are each the 256 (`= N/2`) MDCT transform
/// coefficients of the enhanced-coupling channel for that block, already
/// de-normalised and **zero outside** the active region
/// `[ecplstartmant, ecplendmant)` (step 1's `XPREV`/`XCURR`/`XNEXT`
/// definition). When enhanced coupling is not in use in the previous or
/// next block, the caller passes an all-zero buffer there (per the spec's
/// "set to zero" rule).
///
/// The procedure (spec steps 2-5):
///
/// 2. Each buffer is run through the windowed 512-sample IMDCT
///    (§7.9.4.1 steps 1-5): [`imdct_512_fft`] gives the bare time samples,
///    then the [`WINDOW`] (Table 7.33) multiply `x[n]·w[n]` /
///    `x[511-n]·w[n]` completes step 5. The result is the 512-sample
///    `xPREV` / `xCURR` / `xNEXT`.
/// 3. Overlap-add: `pcm[n] = xPREV[n+N/2] + xCURR[n]` and
///    `pcm[n+N/2] = xCURR[n+N/2] + xNEXT[n]` for `n = 0 .. N/2`.
/// 4. The complex analysis input is `pcm[n]·w·xcos3[n]` (real) and
///    `pcm[n]·w·xsin3[n]` (imag), with `w = w[n]` over the lower half and
///    `w = w[N/2-n-1]` over the upper half, mirroring the spec's two-arm
///    windowing.
/// 5. A normalised forward DFT ([`dft_512_forward`]) produces `Z[k]`.
pub fn reconstruct_carrier(prev: &[f32; 256], curr: &[f32; 256], next: &[f32; 256]) -> EcplCarrier {
    // Step 2 — windowed IMDCT of each block.
    let windowed = |x: &[f32; 256]| -> [f32; 512] {
        let mut t = [0.0f32; 512];
        imdct_512_fft(x, &mut t);
        for n in 0..256 {
            t[n] *= WINDOW[n];
            t[511 - n] *= WINDOW[n];
        }
        t
    };
    let xprev = windowed(prev);
    let xcurr = windowed(curr);
    let xnext = windowed(next);

    // Step 3 — overlap-add into a single 512-sample pcm buffer.
    //
    // **Spec erratum (codified as `docs/audio/ac3/ac3-errata.md` entry
    // E3):** as printed, §E.3.5.5.1 step 3 omits the §7.9.4.1 step-6
    // factor of 2 ("the factor of 2 scaling undoes headroom scaling
    // performed in the encoder"): step 2 references only "steps 1 to 5"
    // of §7.9.4.1, and step 3 — the direct analogue of step 6, an
    // overlap-add over the same windowed samples — prints
    // `pcm[n] = xPREV[n+N/2] + xCURR[n]` with no multiplier. Taken
    // literally, the whole analysis → §E.3.5.5.4 synthesis chain
    // returns exactly HALF the original MDCT coefficients (measured
    // identity gain exactly 0.5 — every enhanced-coupling channel would
    // decode 6 dB low), while the Table E3.10 amplitude ceiling of
    // exactly 1.0 (`ecplamp = 0` is 0 dB per §E.3.5.4) pins the design
    // intent at a unity identity. The corrected reading applies the
    // same factor of 2 as §7.9.4.1 step 6. (The ETSI TS 102 366 V1.4.1
    // copy carries no counterpart clause — its §E.2.5.5 is
    // amplitude-only and omits the channel-processing subclause
    // entirely — so A/52:2018 §E.3.5.5.1 is the operative text.)
    // Pinned by `tests::carrier_overlap_add_factor2_erratum_identity`
    // (corrected fit gain 1.0 vs exactly 0.5 as printed) and
    // `ecplenc::tests::analysis_synthesis_identity_amp1_angle0`.
    let mut pcm = [0.0f32; 512];
    for n in 0..256 {
        pcm[n] = 2.0 * (xprev[256 + n] + xcurr[n]);
        pcm[256 + n] = 2.0 * (xcurr[256 + n] + xnext[n]);
    }

    // Step 4 — oddly-stacked complex rotation. The window is `w[n]` over
    // the lower half and `w[N/2-n-1]` over the upper half; `WINDOW[n]`
    // holds `w[n]` for `n = 0 .. 256`.
    let mut re = [0.0f32; 512];
    let mut im = [0.0f32; 512];
    for n in 0..256 {
        let wl = WINDOW[n]; // w[n]
        let wu = WINDOW[256 - n - 1]; // w[N/2-n-1]
        re[n] = pcm[n] * wl * xcos3(n);
        re[256 + n] = pcm[256 + n] * wu * xcos3(256 + n);
        im[n] = pcm[n] * wl * xsin3(n);
        im[256 + n] = pcm[256 + n] * wu * xsin3(256 + n);
    }

    // Step 5 — forward DFT to the complex carrier `Z[k]`.
    let (zr, zi) = dft_512_forward(&re, &im);
    EcplCarrier { zr, zi }
}

// ===========================================================================
// §E.3.5.5 — decoder-level enhanced-coupling synthesis orchestration
// ===========================================================================
//
// The pieces above are pure per-step primitives. This layer stitches them
// into the full §E.3.5.5 "for each block" procedure the decoder runs once
// the enhanced-coupling channel mantissas/exponents have been decoded and
// de-normalised:
//
//   1. Process the enhanced-coupling channel → carrier `Z[k]`
//      ([`reconstruct_carrier`], from prev/curr/next mantissa buffers).
//   2. Prepare per-bin amplitudes for each coupled channel
//      ([`process_band_amplitudes`] → [`expand_bands_to_bins`]).
//   3. Prepare per-bin angles for each coupled channel ([`angle_value`] →
//      either [`expand_bands_to_bins`] or [`interpolate_bin_angles`], then
//      [`apply_decorrelation`] with the chaos × random term).
//   4. Generate each coupled channel's transform coefficients from the
//      carrier, amplitudes and angles ([`generate_channel_coeffs`]).
//
// The §E.3.5.5.1 carrier needs the *previous*, *current* and *next*
// block's enhanced-coupling mantissas; the decoder owns those buffers and
// passes all three in. The de-correlation random sources have cross-block
// lifetime (the non-transient array is generated once; the transient LFSR
// advances every block), so they live on the persistent [`EcplState`].

/// Maximum number of full-bandwidth channels that can be in coupling.
/// Matches the AC-3 `MAX_FBW` (5 fbw channels in 3/2 mode).
pub const ECPL_MAX_FBW: usize = 5;

/// Cross-block enhanced-coupling synthesis state. Persisted on the decoder
/// for the lifetime of a stream so the §E.3.5.5.3 random de-correlation
/// sources keep their spec-required lifetimes:
///
/// * `rand_notrans[ch]` — the non-transient random array, "generated once
///   (for example during decoder initialization) and … the same for every
///   block of every frame" (§E.3.5.5.3). Built lazily the first time a
///   channel needs it and then reused.
/// * `trans_lfsr` — the transient random generator state; the transient
///   values "must be new for each block", so this LFSR threads across
///   blocks/frames advancing the sequence.
/// * `prev_frame_last_mant` — the de-normalised enhanced-coupling mantissa
///   buffer of the *last* block of the immediately preceding frame, when
///   that block used enhanced coupling. The §E.3.5.5.1 carrier of block 0
///   needs its "previous block" spectrum; block numbering is continuous
///   across the stream, so the previous frame's final enhanced-coupling
///   block is that neighbour. The spec's "set to zero" rule fires only
///   when enhanced coupling was *not* in use in that previous block, which
///   `None` represents (no carried spectrum → zero `prev`).
#[derive(Clone, Debug, Default)]
pub struct EcplState {
    rand_notrans: [Option<RandNoTrans>; ECPL_MAX_FBW],
    trans_lfsr: u32,
    prev_frame_last_mant: Option<[f32; 256]>,
}

impl EcplState {
    /// Fresh state (no random arrays generated yet, transient LFSR seeded).
    pub fn new() -> Self {
        Self {
            rand_notrans: Default::default(),
            // Non-zero seed required for the xorshift transient generator.
            trans_lfsr: 0x2545_F491,
            prev_frame_last_mant: None,
        }
    }

    /// The carried-over enhanced-coupling mantissa buffer of the previous
    /// frame's last block, or `None` when that block did not use enhanced
    /// coupling (the §E.3.5.5.1 "set to zero" boundary case for block 0's
    /// `previous block`).
    pub fn prev_frame_last_mant(&self) -> Option<&[f32; 256]> {
        self.prev_frame_last_mant.as_ref()
    }

    /// Record this frame's final enhanced-coupling mantissa buffer so the
    /// next frame's block 0 carrier can consult it as its "previous block"
    /// (§E.3.5.5.1). Pass `None` when the frame's last block did not use
    /// enhanced coupling, which resets the carry to the zero boundary case.
    pub fn set_prev_frame_last_mant(&mut self, mant: Option<[f32; 256]>) {
        self.prev_frame_last_mant = mant;
    }

    /// The cached non-transient random array for channel `ch`, building it
    /// on first use (§E.3.5.5.3 "generated once"). `n` is the transform
    /// size (512).
    fn rand_notrans(&mut self, ch: usize, n: usize) -> &RandNoTrans {
        if self.rand_notrans[ch].is_none() {
            self.rand_notrans[ch] = Some(RandNoTrans::new(ch, n));
        }
        self.rand_notrans[ch].as_ref().unwrap()
    }
}

/// One block's decoded enhanced-coupling inputs for [`synthesize_block`].
///
/// `mant` holds the de-normalised enhanced-coupling channel transform
/// coefficients for this block, indexed by absolute bin `0 .. N/2`, zero
/// outside the active region `[ecplstartmant, ecplendmant)` (the §E.3.5.5.1
/// step-1 `XCURR` definition). `strategy` and `coords` are the decoded
/// geometry + per-channel parameters. `chincpl[ch]` flags the coupled
/// channels.
#[derive(Clone, Debug)]
pub struct EcplBlock {
    /// De-normalised ecpl-channel MDCT coefficients, length `N/2 = 256`.
    pub mant: [f32; 256],
    /// Active strategy (band geometry) for this block.
    pub strategy: EcplStrategy,
    /// Per-channel decoded coordinates (angle-interp flag + per-band
    /// amplitude/angle/chaos triples).
    pub coords: EcplCoords,
    /// Whether each fbw channel is in coupling this block.
    pub chincpl: [bool; ECPL_MAX_FBW],
}

/// §E.3.5.5 — synthesise the individual-channel transform coefficients for
/// one block of enhanced coupling, writing each coupled channel's result
/// into `out[ch]`.
///
/// `prev` / `curr` / `next` are the three blocks' de-normalised
/// enhanced-coupling mantissa buffers; pass an all-zero `mant` (e.g. an
/// [`EcplBlock`] whose `mant` is `[0.0; 256]`) for a neighbour where
/// enhanced coupling is not in use, per the §E.3.5.5.1 "set to zero" rule.
/// The synthesis applies to `curr`'s strategy/coords; `prev`/`next` are
/// consulted only for their mantissa buffers (the carrier needs the
/// neighbouring spectra to suppress time-domain aliasing).
///
/// `out[ch]` is the absolute-bin coefficient buffer for fbw channel `ch`
/// (length `N/2 = 256`); only bins in the active region
/// `[begin_bin, end_bin)` are written, so the caller pre-fills the
/// independently-coded low region. `n` is the transform size (512).
///
/// The first coupled channel (`firstchincpl`) has angle/chaos fixed to `0`
/// (§E.3.5.5.2-3), so its synthesis is the pure carrier scaled by its
/// per-bin amplitude.
pub fn synthesize_block(
    state: &mut EcplState,
    prev: &EcplBlock,
    curr: &EcplBlock,
    next: &EcplBlock,
    out: &mut [[f32; 256]],
    n: usize,
) {
    // Step 1-5 — reconstruct the non-aliased complex carrier `Z[k]`.
    let carrier = reconstruct_carrier(&prev.mant, &curr.mant, &next.mant);

    let strat = &curr.strategy;
    let begin = strat.begin_subbnd;
    let end = strat.end_subbnd;
    let begin_bin_abs = strat.begin_bin();
    let nbins_per_bnd = strat.band_bin_counts();

    // The first coupled channel anchors the angle/chaos = 0 rule.
    let firstchincpl = (0..ECPL_MAX_FBW).find(|&ch| curr.chincpl[ch]);

    for ch in 0..ECPL_MAX_FBW {
        if !curr.chincpl[ch] {
            continue;
        }
        let is_first = Some(ch) == firstchincpl;
        let params = curr.coords.channels.get(ch);

        // Step 2 — per-bin amplitudes. Missing params (a channel whose
        // coordinates were not re-sent this block) would normally reuse the
        // prior block's values; the decoder threads the persisted params in
        // via `coords`, so an empty `amp` means "all bands zero".
        let band_amps = match params {
            Some(p) if !p.amp.is_empty() => process_band_amplitudes(p, is_first),
            _ => vec![0.0; nbins_per_bnd.len()],
        };
        let ampbin = expand_bands_to_bins(begin, end, &strat.bndstrc, &band_amps);

        // Step 3 — per-bin angles. The first coupled channel and any channel
        // without param2e have all-zero band angles.
        let band_angles: Vec<f32> = if is_first {
            vec![0.0; nbins_per_bnd.len()]
        } else {
            match params {
                Some(p) if !p.angle.is_empty() => {
                    p.angle.iter().map(|&a| angle_value(a, false)).collect()
                }
                _ => vec![0.0; nbins_per_bnd.len()],
            }
        };
        let mut bin_angle = if curr.coords.angleintrp {
            interpolate_bin_angles(&band_angles, &nbins_per_bnd)
        } else {
            expand_bands_to_bins(begin, end, &strat.bndstrc, &band_angles)
        };

        // Step 3 (closing) — chaos × random de-correlation. The first
        // coupled channel has chaos 0 (no de-correlation); other channels
        // fan their per-band chaos to bins, pick the transient/non-transient
        // random source, and add the term.
        if !is_first {
            let trans = params.map(|p| p.trans).unwrap_or(false);
            let band_chaos: Vec<f32> = match params {
                Some(p) if !p.chaos.is_empty() => {
                    p.chaos.iter().map(|&c| chaos_value(c, false)).collect()
                }
                _ => vec![0.0; nbins_per_bnd.len()],
            };
            let chaos_bin = expand_bands_to_bins(begin, end, &strat.bndstrc, &band_chaos);
            let rand_bin: Vec<f32> = if trans {
                // Transient: one fresh random value per band, fanned to bins.
                let band_rand = gen_rand_trans(&mut state.trans_lfsr, nbins_per_bnd.len());
                expand_bands_to_bins(begin, end, &strat.bndstrc, &band_rand)
            } else {
                // Non-transient: the init-once per-bin array, sliced to the
                // active region.
                let rnt = state.rand_notrans(ch, n);
                (0..bin_angle.len())
                    .map(|off| rnt.get(begin_bin_abs + off))
                    .collect()
            };
            apply_decorrelation(&mut bin_angle, &chaos_bin, &rand_bin);
        }

        // Step 4 — generate this channel's transform coefficients from the
        // carrier and the per-bin amplitude/angle arrays.
        generate_channel_coeffs(
            &carrier.zr,
            &carrier.zi,
            &ampbin,
            &bin_angle,
            begin_bin_abs,
            n,
            &mut out[ch],
        );
    }
}

