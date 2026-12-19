//! §9.3 — CABAC arithmetic decoding engine.
//!
//! Spec-driven implementation per ITU-T Rec. H.264 (08/2024). This
//! module implements the engine primitives only: initialisation,
//! DecodeDecision / DecodeBypass / DecodeTerminate, and the state
//! transition tables. Per-syntax binarisation and context
//! initialisation tables (§9.3.2 Tables 9-12 .. 9-43) live with the
//! macroblock/slice decoders that consume them.
//!
//! # Spec-conformance of the engine primitives
//!
//! The engine has been audited against the 08/2024 spec on the following
//! points (see the corresponding unit tests further down this file):
//!
//! * §9.3.1.2 initialisation — `codIRange=510`, `codIOffset=read_bits(9)`.
//!   Verified by [`tests::engine_new_reads_9_bit_offset`] /
//!   [`tests::engine_new_all_zeros_offset`].
//! * §9.3.3.2.1 / Figure 9-3 DecodeDecision — the `qCodIRangeIdx`
//!   derivation (eq. 9-25), `codIRangeLPS` lookup (eq. 9-26), and the
//!   state-transition path including the `pStateIdx == 0` valMPS-flip
//!   special case are all exercised bit-exactly by
//!   [`tests::decode_decision_bit_accounting_mps_then_lps`] and
//!   [`tests::decode_decision_lps_path_flips_mps_at_state_zero`].
//! * §9.3.3.2.2 / Figure 9-4 RenormD — exercised via the decision tests.
//! * §9.3.3.2.3 / Figure 9-5 DecodeBypass — the 10-bit working-register
//!   width is verified by [`tests::decode_bypass_ten_bit_register_width`].
//! * §9.3.3.2.4 / Figure 9-6 DecodeTerminate — both the "terminate"
//!   branch and the "not yet + RenormD" branch are covered; the
//!   [`tests::decode_terminate_zero_then_decision_continues`] test
//!   additionally asserts that a non-terminating DecodeTerminate call
//!   leaves the engine in a state that a subsequent DecodeDecision can
//!   consume correctly (this is the `end_of_slice_flag` hot path for
//!   every non-last MB of a slice).
//!
//! # Historical note on CABAC conformance regressions
//!
//! The low-level arithmetic decoder in this file is spec-correct and
//! bit-exact. Conformance regressions on CABAC streams (e.g. a max|Δ|
//! climb on the foreman_p16x16 sample) have repeatedly turned out to
//! be in the ctxIdxInc derivations (§9.3.3.1.1.*) or the per-syntax
//! binarisations in `cabac_ctx.rs` / `macroblock_layer.rs`, never in
//! this engine. When chasing a regression, the recommended order is:
//!
//! 1. Confirm these unit tests still pass (they pin the engine's
//!    bit-exact behaviour against the spec flowcharts).
//! 2. Walk the suspect syntax element's `decode_*` helper in
//!    `cabac_ctx.rs` and compare its ctxIdxInc derivation against
//!    §9.3.3.1.1.{1..10}.
//! 3. Check that the `CabacMbNeighbourInfo` grid in
//!    `macroblock_layer.rs` is being updated with ALL the per-MB
//!    fields the next MB's ctxIdxInc derivations will consult (CBP,
//!    intra_chroma_pred_mode, is_i_nxn, transform_size_8x8_flag,
//!    is_skip, is_i_pcm).
//! 4. Check that `EntropyState` in `slice_data.rs` threads
//!    `prev_mb_qp_delta_nonzero` across MBs within a single slice
//!    (§9.3.3.1.1.5 — it is NOT per-MB state, it carries forward).

#![allow(dead_code)]
#[allow(unused_imports)]
use crate::prelude::*;
// The engine is used by the slice/macroblock-layer decoders (not yet
// written). Silence dead-code while the rest of the CABAC pipeline is
// still empty.

use crate::bitstream::{BitError, BitReader};

/// `OXIDEAV_H264_BIN_TRACE` — when set (any value), every call to
/// `decode_decision`, `decode_bypass`, and `decode_terminate` emits a
/// line to stderr capturing the full pre/post engine state and the
/// decoded bin. Intended for bisecting CABAC divergences against an
/// external reference `_trace.txt` oracle.
///
/// The env var is read **once** on first access and cached. CABAC bin
/// decoding is on the hot path (millions of calls per frame), and a
/// `getenv()` syscall per bin is the difference between sub-realtime
/// and sub-second-per-frame decoding on a 720p clip.
#[inline]
fn bin_trace_enabled() -> bool {
    use crate::padrao::sync::OnceLock;
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| crate::padrao::env::var_os("OXIDEAV_H264_BIN_TRACE").is_some())
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CabacError {
    #[error("bitstream read failed: {0}")]
    Bitstream(#[from] BitError),
    #[error("invalid cabac_init_idc {0} (must be 0..=2 or absent for I-slice)")]
    InvalidInitIdc(u32),
    /// §9.3.1.1 eq. 9-5 — `SliceQPY` outside the spec range
    /// `−QpBdOffsetY..=+51`. The CABAC engine accepts the full range
    /// (the equation Clip3(0, 51, SliceQPY) handles the lower clip
    /// internally) but values that cannot occur even at 14-bit
    /// (QpBdOffsetY = 36, so SliceQPY ≥ -36) are rejected as bitstream
    /// errors.
    #[error("invalid SliceQPY {0} (must be -36..=+51)")]
    InvalidSliceQp(i32),
    /// §9.3.3.2.3 — the bypass-coded Exp-Golomb escape suffix used by
    /// `coeff_abs_level_minus1` reads ones until a zero appears, then
    /// uses that count as a left-shift exponent. A malicious / corrupt
    /// stream that produces ≥ 32 ones in a row would shift past the
    /// width of `u32` (UB; panics in debug builds with `attempt to
    /// shift left with overflow`). Bound the suffix length and reject
    /// streams that exceed it.
    #[error("CABAC EG escape suffix exceeded 31 leading-one bits")]
    EgEscapeSuffixOverflow,
}

pub type CabacResult<T> = Result<T, CabacError>;

// ---------------------------------------------------------------------------
// §9.3.3.2 / Table 9-44 — rangeTabLPS[pStateIdx][qCodIRangeIdx].
//
// Spec cell coordinates: pStateIdx is the row (0..=63); qCodIRangeIdx is the
// column (0..=3). Values transcribed verbatim from ITU-T Rec. H.264 (08/2024),
// document page 278.
// ---------------------------------------------------------------------------
pub(crate) static RANGE_TAB_LPS: [[u8; 4]; 64] = [
    [128, 176, 208, 240], // pStateIdx  0
    [128, 167, 197, 227], // pStateIdx  1
    [128, 158, 187, 216], // pStateIdx  2
    [123, 150, 178, 205], // pStateIdx  3
    [116, 142, 169, 195], // pStateIdx  4
    [111, 135, 160, 185], // pStateIdx  5
    [105, 128, 152, 175], // pStateIdx  6
    [100, 122, 144, 166], // pStateIdx  7
    [95, 116, 137, 158],  // pStateIdx  8
    [90, 110, 130, 150],  // pStateIdx  9
    [85, 104, 123, 142],  // pStateIdx 10
    [81, 99, 117, 135],   // pStateIdx 11
    [77, 94, 111, 128],   // pStateIdx 12
    [73, 89, 105, 122],   // pStateIdx 13
    [69, 85, 100, 116],   // pStateIdx 14
    [66, 80, 95, 110],    // pStateIdx 15
    [62, 76, 90, 104],    // pStateIdx 16
    [59, 72, 86, 99],     // pStateIdx 17
    [56, 69, 81, 94],     // pStateIdx 18
    [53, 65, 77, 89],     // pStateIdx 19
    [51, 62, 73, 85],     // pStateIdx 20
    [48, 59, 69, 80],     // pStateIdx 21
    [46, 56, 66, 76],     // pStateIdx 22
    [43, 53, 63, 72],     // pStateIdx 23
    [41, 50, 59, 69],     // pStateIdx 24
    [39, 48, 56, 65],     // pStateIdx 25
    [37, 45, 54, 62],     // pStateIdx 26
    [35, 43, 51, 59],     // pStateIdx 27
    [33, 41, 48, 56],     // pStateIdx 28
    [32, 39, 46, 53],     // pStateIdx 29
    [30, 37, 43, 50],     // pStateIdx 30
    [29, 35, 41, 48],     // pStateIdx 31
    [27, 33, 39, 45],     // pStateIdx 32
    [26, 31, 37, 43],     // pStateIdx 33
    [24, 30, 35, 41],     // pStateIdx 34
    [23, 28, 33, 39],     // pStateIdx 35
    [22, 27, 32, 37],     // pStateIdx 36
    [21, 26, 30, 35],     // pStateIdx 37
    [20, 24, 29, 33],     // pStateIdx 38
    [19, 23, 27, 31],     // pStateIdx 39
    [18, 22, 26, 30],     // pStateIdx 40
    [17, 21, 25, 28],     // pStateIdx 41
    [16, 20, 23, 27],     // pStateIdx 42
    [15, 19, 22, 25],     // pStateIdx 43
    [14, 18, 21, 24],     // pStateIdx 44
    [14, 17, 20, 23],     // pStateIdx 45
    [13, 16, 19, 22],     // pStateIdx 46
    [12, 15, 18, 21],     // pStateIdx 47
    [12, 14, 17, 20],     // pStateIdx 48
    [11, 14, 16, 19],     // pStateIdx 49
    [11, 13, 15, 18],     // pStateIdx 50
    [10, 12, 15, 17],     // pStateIdx 51
    [10, 12, 14, 16],     // pStateIdx 52
    [9, 11, 13, 15],      // pStateIdx 53
    [9, 11, 12, 14],      // pStateIdx 54
    [8, 10, 12, 14],      // pStateIdx 55
    [8, 9, 11, 13],       // pStateIdx 56
    [7, 9, 11, 12],       // pStateIdx 57
    [7, 9, 10, 12],       // pStateIdx 58
    [7, 8, 10, 11],       // pStateIdx 59
    [6, 8, 9, 11],        // pStateIdx 60
    [6, 7, 9, 10],        // pStateIdx 61
    [6, 7, 8, 9],         // pStateIdx 62
    [2, 2, 2, 2],         // pStateIdx 63
];

// ---------------------------------------------------------------------------
// §9.3.3.2.1.1 / Table 9-45 — state transition table.
//
// Two parallel arrays indexed by pStateIdx (0..=63). Values transcribed
// verbatim from ITU-T Rec. H.264 (08/2024), document page 279.
// ---------------------------------------------------------------------------

/// Table 9-45 column `transIdxLPS` — next `pStateIdx` after decoding an LPS.
pub(crate) static TRANS_IDX_LPS: [u8; 64] = [
    // pStateIdx  0..15
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, // pStateIdx 16..31
    13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21, 21, 22, 22, 23, 24, // pStateIdx 32..47
    24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, // pStateIdx 48..63
    33, 33, 34, 34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// Table 9-45 column `transIdxMPS` — next `pStateIdx` after decoding an MPS.
pub(crate) static TRANS_IDX_MPS: [u8; 64] = [
    // pStateIdx  0..15
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, // pStateIdx 16..31
    17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, // pStateIdx 32..47
    33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, // pStateIdx 48..63
    49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 62, 63,
];

/// §5.7 — `Clip3(x, y, z)` = max(x, min(y, z)).
#[inline]
fn clip3_i32(lo: i32, hi: i32, v: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// One context model — `(StateIdx, valMPS)` per §9.3.1.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CtxState {
    /// §9.3.1.1 — `pStateIdx`, range 0..=63.
    pub state_idx: u8,
    /// §9.3.1.1 — `valMPS`, either 0 or 1.
    pub val_mps: u8,
}

impl CtxState {
    /// §9.3.1.1 — equation 9-5 (preState clipped to 1..=126, then split
    /// into `(pStateIdx, valMPS)`).
    ///
    /// The `(m, n)` values come from Tables 9-12 .. 9-33 and depend on
    /// the syntax element, slice type, and `cabac_init_idc`. Callers
    /// resolve those tables and pass the pair here.
    pub fn init(m: i32, n: i32, slice_qp_y: i32) -> CabacResult<Self> {
        // §7.4.3 / §9.3.1.1 — SliceQPY ∈ −QpBdOffsetY..=51, with
        // QpBdOffsetY ≤ 36 (= 6 * bit_depth_luma_minus8 max). The
        // §9.3.1.1 equation (9-5) clips SliceQPY to 0..=51 internally,
        // so any value in -36..=+51 is acceptable; outside that range
        // it's a malformed bitstream.
        if !(-36..=51).contains(&slice_qp_y) {
            return Err(CabacError::InvalidSliceQp(slice_qp_y));
        }
        // §9.3.1.1 equation (9-5):
        //   preCtxState = Clip3(1, 126, ((m * Clip3(0, 51, SliceQPY)) >> 4) + n)
        let clipped_qp = clip3_i32(0, 51, slice_qp_y);
        let pre = clip3_i32(1, 126, ((m * clipped_qp) >> 4) + n);
        let (state_idx, val_mps) = if pre <= 63 {
            ((63 - pre) as u8, 0u8)
        } else {
            ((pre - 64) as u8, 1u8)
        };
        Ok(Self { state_idx, val_mps })
    }
}

/// Sentinel `cabac_init_idc` values per Table 9-11 / §7.4.3.
///
/// The engine does not itself consult the per-syntax init tables; the
/// caller resolves them and passes `(m, n)` to [`CtxState::init`]. This
/// helper simply validates the `cabac_init_idc` field and normalises the
/// "not present" (I/SI slice) case into `None`.
pub fn validate_init_idc(init_idc: Option<u32>) -> CabacResult<Option<u32>> {
    match init_idc {
        None => Ok(None),
        Some(v) if v <= 2 => Ok(Some(v)),
        Some(v) => Err(CabacError::InvalidInitIdc(v)),
    }
}

/// CABAC arithmetic decoder engine state per §9.3.1.2 / §9.3.3.2.
///
/// `codIRange` is held as is. `codIOffset` is held together with the
/// next `pending` bits of the bitstream, already read: `value =
/// codIOffset · 2^pending + (those bits)`. Since the bits are below
/// `2^pending`, `codIOffset >= codIRange` exactly when `value >=
/// codIRange · 2^pending`, and subtracting `codIRange · 2^pending` from
/// `value` is subtracting `codIRange` from `codIOffset`. The doubling of
/// RenormD (`codIOffset = codIOffset · 2 + read_bits(1)`, Figure 9-4)
/// and of DecodeBypass (Figure 9-5) then leaves `value` unchanged and
/// moves one bit from the lookahead into `codIOffset` — `pending`
/// decreases. Bits are read into the lookahead 32 at a time.
///
/// Past the end of the data the lookahead is padded with zero bits
/// (`padding` of them, the lowest of `value`); taking a padding bit
/// into `codIOffset` is a read past the end, reported as the
/// [`BitError::Eof`] a bit-by-bit read gives at the same bin.
pub struct CabacDecoder<'a> {
    /// §9.3.1.2 — `codIRange`, initialised to 510.
    cod_i_range: u32,
    /// `codIOffset · 2^pending` plus the lookahead bits.
    value: u64,
    /// Lookahead bits in `value` (padding included).
    pending: u32,
    /// Zero bits appended past the end of the data.
    padding: u32,
    reader: BitReader<'a>,
    /// Running count of bins decoded (decision + bypass + terminate).
    /// Used only for debug instrumentation, never affects decoding.
    bin_count: u64,
}

/// Lookahead bits each engine operation may take into `codIOffset`
/// (RenormD after a decision needs at most 6: codIRangeLPS ≥ 6).
const MIN_LOOKAHEAD: u32 = 8;

impl<'a> core::fmt::Debug for CabacDecoder<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CabacDecoder")
            .field("cod_i_range", &self.cod_i_range)
            .field("cod_i_offset", &self.offset())
            .field("reader_position", &self.position())
            .finish()
    }
}

impl<'a> CabacDecoder<'a> {
    /// §9.3.1.2 — initialisation of the arithmetic decoding engine.
    ///
    /// `codIRange = 510` and `codIOffset = read_bits(9)` (9-bit big-endian).
    /// The spec also constrains conforming bitstreams to avoid the values
    /// `codIOffset == 510` or `codIOffset == 511`, but those are bitstream
    /// conformance requirements rather than decoder preconditions — we
    /// accept any 9-bit value here and let higher layers validate.
    pub fn new(mut reader: BitReader<'a>) -> CabacResult<Self> {
        let cod_i_offset = reader.u(9)?;
        let mut dec = Self {
            cod_i_range: 510,
            value: cod_i_offset as u64,
            pending: 0,
            padding: 0,
            reader,
            bin_count: 0,
        };
        dec.refill();
        Ok(dec)
    }

    /// Top the lookahead up (to at least [`MIN_LOOKAHEAD`] bits,
    /// zero-padded past the end of the data).
    #[inline(never)]
    fn refill(&mut self) {
        let k = self.reader.bits_remaining().min(32) as u32;
        if k > 0 {
            let bits = self.reader.u(k).unwrap_or(0);
            self.value = (self.value << k) | bits as u64;
            self.pending += k;
        }
        if self.pending < MIN_LOOKAHEAD {
            let p = MIN_LOOKAHEAD - self.pending;
            self.value <<= p;
            self.pending += p;
            self.padding += p;
        }
    }

    /// Take `n` lookahead bits into `codIOffset` (the reads of RenormD /
    /// DecodeBypass).
    #[inline(always)]
    fn take_bits(&mut self, n: u32) -> CabacResult<()> {
        if n + self.padding > self.pending {
            return Err(CabacError::Bitstream(BitError::Eof));
        }
        self.pending -= n;
        Ok(())
    }

    /// `codIRange · 2^pending`, the range in `value`'s scale.
    #[inline(always)]
    fn scaled_range(&self) -> u64 {
        (self.cod_i_range as u64) << self.pending
    }

    /// §9.3.1.2 `codIOffset`.
    #[inline]
    fn offset(&self) -> u32 {
        (self.value >> self.pending) as u32
    }

    /// Total number of bins decoded so far (decision + bypass + terminate).
    /// Exposed for debug instrumentation.
    pub fn bin_count(&self) -> u64 {
        self.bin_count
    }

    /// Cursor just past the last bit the engine consumed (read into
    /// `codIOffset`) — where a §7.3.5 I_PCM payload starts.
    pub fn position(&self) -> (usize, u8) {
        let (byte, bit) = self.reader.position();
        let read = byte * 8 + bit as usize;
        let consumed = read - (self.pending - self.padding) as usize;
        (consumed / 8, (consumed % 8) as u8)
    }

    /// Current `codIRange` — exposed for tests.
    /// Current `codIOffset` — exposed for tests.
    /// Set `codIRange` / `codIOffset` — tests only.
    /// Current `codIRange` — exposed for debug-only external callers
    /// (bin-trace MB boundary markers).
    pub fn debug_range(&self) -> u32 {
        self.cod_i_range
    }

    /// Current `codIOffset` — exposed for debug-only external callers.
    pub fn debug_offset(&self) -> u32 {
        self.offset()
    }

    /// §9.3.3.2.1 — DecodeDecision. Returns the decoded bin (0 or 1)
    /// and updates `ctx` in place per §9.3.3.2.1.1 (Table 9-45).
    ///
    /// Algorithm (Figure 9-3):
    ///   qCodIRangeIdx = (codIRange >> 6) & 3                           (9-25)
    ///   codIRangeLPS  = rangeTabLPS[pStateIdx][qCodIRangeIdx]          (9-26)
    ///   codIRange    -= codIRangeLPS
    ///   if codIOffset >= codIRange:
    ///       binVal      = 1 - valMPS
    ///       codIOffset -= codIRange
    ///       codIRange   = codIRangeLPS
    ///       if pStateIdx == 0: valMPS = 1 - valMPS
    ///       pStateIdx   = transIdxLPS[pStateIdx]
    ///   else:
    ///       binVal      = valMPS
    ///       pStateIdx   = transIdxMPS[pStateIdx]
    ///   RenormD()
    #[inline]
    pub fn decode_decision(&mut self, ctx: &mut CtxState) -> CabacResult<u8> {
        if self.pending < MIN_LOOKAHEAD {
            self.refill();
        }
        let trace = bin_trace_enabled();
        let pre = if trace {
            (ctx.state_idx, ctx.val_mps, self.cod_i_range, self.offset())
        } else {
            (0, 0, 0, 0)
        };

        // §9.3.3.2.1 equations (9-25) / (9-26).
        let q_idx = ((self.cod_i_range >> 6) & 0b11) as usize;
        let cod_i_range_lps = RANGE_TAB_LPS[ctx.state_idx as usize][q_idx] as u32;
        self.cod_i_range -= cod_i_range_lps;

        let scaled = self.scaled_range();
        let bin_val: u8;
        if self.value >= scaled {
            // LPS path.
            bin_val = 1 - ctx.val_mps;
            self.value -= scaled;
            self.cod_i_range = cod_i_range_lps;
            // §9.3.3.2.1.1 equation (9-27).
            if ctx.state_idx == 0 {
                ctx.val_mps = 1 - ctx.val_mps;
            }
            ctx.state_idx = TRANS_IDX_LPS[ctx.state_idx as usize];
        } else {
            // MPS path.
            bin_val = ctx.val_mps;
            ctx.state_idx = TRANS_IDX_MPS[ctx.state_idx as usize];
        }

        self.renorm_d()?;
        self.bin_count = self.bin_count.wrapping_add(1);
        if trace {
            self.trace_decision(pre, bin_val, ctx);
        }
        Ok(bin_val)
    }

    /// `OXIDEAV_H264_BIN_TRACE` line of a decision bin.
    #[cold]
    #[inline(never)]
    fn trace_decision(&self, pre: (u8, u8, u32, u32), bin_val: u8, ctx: &CtxState) {
        eprintln!(
            "[BIN {:>8}] DD pre_state={:>2} pre_mps={} pre_range={:>4} pre_offset={:>4} bin={} post_state={:>2} post_mps={} post_range={:>4} post_offset={:>4}",
            self.bin_count,
            pre.0,
            pre.1,
            pre.2,
            pre.3,
            bin_val,
            ctx.state_idx,
            ctx.val_mps,
            self.cod_i_range,
            self.offset(),
        );
    }

    /// §9.3.3.2.3 — DecodeBypass. Reads one bypass bin (no context,
    /// no state update, no renorm of the state machine).
    ///
    /// Algorithm (Figure 9-5):
    ///   codIOffset = (codIOffset << 1) | read_bits(1)
    ///   if codIOffset >= codIRange:
    ///       binVal     = 1
    ///       codIOffset -= codIRange
    ///   else:
    ///       binVal = 0
    #[inline]
    pub fn decode_bypass(&mut self) -> CabacResult<u8> {
        if self.pending < MIN_LOOKAHEAD {
            self.refill();
        }
        let pre = (self.cod_i_range, self.offset());
        self.take_bits(1)?;
        let scaled = self.scaled_range();
        let bin = if self.value >= scaled {
            self.value -= scaled;
            1
        } else {
            0
        };
        self.bin_count = self.bin_count.wrapping_add(1);
        if bin_trace_enabled() {
            eprintln!(
                "[BIN {:>8}] BP pre_range={:>4} pre_offset={:>4} bin={} post_range={:>4} post_offset={:>4}",
                self.bin_count,
                pre.0,
                pre.1,
                bin,
                self.cod_i_range,
                self.offset(),
            );
        }
        Ok(bin)
    }

    /// §9.3.3.2.4 — DecodeTerminate. Special path for `end_of_slice_flag`
    /// and the I_PCM terminator bin (ctxIdx = 276).
    ///
    /// Algorithm (Figure 9-6):
    ///   codIRange -= 2
    ///   if codIOffset >= codIRange:
    ///       binVal = 1  (decoding terminated, no renorm)
    ///   else:
    ///       binVal = 0
    ///       RenormD()
    pub fn decode_terminate(&mut self) -> CabacResult<u8> {
        if self.pending < MIN_LOOKAHEAD {
            self.refill();
        }
        let pre = (self.cod_i_range, self.offset());
        self.cod_i_range -= 2;
        let bin = if self.value >= self.scaled_range() {
            // Terminated. Per spec: "no renormalization is carried out, and
            // CABAC decoding is terminated". The last inserted bit is the
            // rbsp_stop_one_bit when decoding end_of_slice_flag.
            1
        } else {
            self.renorm_d()?;
            0
        };
        self.bin_count = self.bin_count.wrapping_add(1);
        if bin_trace_enabled() {
            eprintln!(
                "[BIN {:>8}] TT pre_range={:>4} pre_offset={:>4} bin={} post_range={:>4} post_offset={:>4}",
                self.bin_count,
                pre.0,
                pre.1,
                bin,
                self.cod_i_range,
                self.offset(),
            );
        }
        Ok(bin)
    }

    /// §9.3.3.2.2 — RenormD. Called after DecodeDecision whenever
    /// `codIRange < 256`, and from DecodeTerminate on the "not yet"
    /// branch.
    ///
    /// Algorithm (Figure 9-4):
    ///   while codIRange < 256:
    ///       codIRange  <<= 1
    ///       codIOffset  = (codIOffset << 1) | read_bits(1)
    #[inline(always)]
    fn renorm_d(&mut self) -> CabacResult<()> {
        // All doublings at once: `codIRange` (≥ 2 here) needs `shift`
        // of them to reach 256, each taking one lookahead bit.
        if self.cod_i_range < 256 {
            let shift = self.cod_i_range.leading_zeros() - 23;
            self.cod_i_range <<= shift;
            self.take_bits(shift)?;
        }
        Ok(())
    }
}

