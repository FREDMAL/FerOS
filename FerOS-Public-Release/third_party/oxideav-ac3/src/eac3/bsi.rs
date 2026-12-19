//! E-AC-3 (Annex E) Bit Stream Information parser — `bsi()` per
//! §E.2.2.2 / Table E1.2.
//!
//! Unlike base AC-3, the E-AC-3 syncinfo is just a 16-bit syncword
//! (`0x0B77`) — no `crc1`, no `fscod`, no `frmsizecod`. The
//! sample-rate and frame-size codes have moved into the BSI itself,
//! reordered, and joined by a stream-type tag, substream id, and a
//! variable number-of-blocks code (1, 2, 3, or 6 audio blocks per
//! syncframe instead of AC-3's hard-coded 6).
//!
//! This module parses the **entire** Table E1.2 BSI bit-by-bit,
//! including the optional `mixmdate`, `infomdate`, and `addbsi`
//! chains. Fields that the round-1 decoder does not act on are still
//! consumed exactly so the bit cursor lands on byte/bit position
//! `start + bits_consumed = start of audfrm()`.
//!
//! ## Bit-stream order (Table E1.2 verbatim)
//!
//! ```text
//!   strmtyp       2
//!   substreamid   3
//!   frmsiz       11        // size in 16-bit words minus one
//!   fscod         2
//!   if (fscod == 0x3) {
//!     fscod2      2         // numblkscod implicit = 0x3 (6 blocks)
//!   } else {
//!     numblkscod  2
//!   }
//!   acmod         3
//!   lfeon         1
//!   bsid          5         // ≥ 11 for E-AC-3 (16 = canonical)
//!   dialnorm      5
//!   compre        1
//!   if (compre)        compr        8
//!   if (acmod == 0) {
//!     dialnorm2   5
//!     compr2e     1
//!     if (compr2e)     compr2       8
//!   }
//!   if (strmtyp == 0x1) {           // dependent substream
//!     chanmape    1
//!     if (chanmape)    chanmap     16
//!   }
//!   mixmdate      1
//!   if (mixmdate)         /* parses 0..200 bits per Table E1.2 */
//!   infomdate     1
//!   if (infomdate)        /* parses 0..50 bits  per Table E1.2 */
//!   addbsie       1
//!   if (addbsie)     addbsil 6, addbsi (addbsil+1)*8 bits
//! ```
//!
//! Field semantics are described per §E.2.3.1.x in the spec PDF.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::nucleo::bits::BitReader;
use crate::nucleo::{Error, Result};

use crate::bsi::{
    AdConverterType, AdditionalBitStreamInfo, AnnexDMixLevels, AudioProductionInfo,
    CompressionGain, CopyrightInfo, DialNorm, DolbyHeadphoneMode, DolbySurroundExMode,
    DolbySurroundMode, RoomType, StereoDownmixPreference,
};
use crate::tables::acmod_nfchans;

/// Largest `bsid` value still served by the base AC-3 parser. Streams
/// at `bsid` 11..=16 use the E-AC-3 (Annex E) syntax.
pub const BSID_BASE_AC3_MAX: u8 = 10;

/// Canonical Annex E stream identification value (§E.2.3.1.6, "10000").
/// Backwards-compatible variants 11..15 share the same syntax.
pub const EAC3_BSID: u8 = 16;

/// Stream type — Table E2.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamType {
    /// Type 0: independent substream (or sole independent stream).
    Independent,
    /// Type 1: dependent substream (refers back to the immediately
    /// preceding independent substream).
    Dependent,
    /// Type 2: an AC-3 bit-stream wrapped inside an E-AC-3 sync layer
    /// (§E.2.3.1.1 "may not have any dependent substreams associated").
    Ac3Convert,
    /// Type 3: reserved.
    Reserved,
}

impl StreamType {
    fn from_u8(v: u8) -> Self {
        match v & 0x3 {
            0 => StreamType::Independent,
            1 => StreamType::Dependent,
            2 => StreamType::Ac3Convert,
            _ => StreamType::Reserved,
        }
    }

    /// Raw 2-bit value the parser read.
    pub fn raw(self) -> u8 {
        match self {
            StreamType::Independent => 0,
            StreamType::Dependent => 1,
            StreamType::Ac3Convert => 2,
            StreamType::Reserved => 3,
        }
    }
}

/// §E.2.3.1.12-17 program scale factor — the 6-bit gain word an
/// independent substream's mixing-metadata block can attach to its
/// own program (`pgmscl`, §E.2.3.1.13), to the second program of a
/// 1+1 dual-mono stream (`pgmscl2`, §E.2.3.1.15), or to an
/// *external* program carried in a different bit stream /
/// independent substream (`extpgmscl`, §E.2.3.1.17 — "this field
/// shall use the same scale as pgmscl").
///
/// Wire scale per §E.2.3.1.13: the value `0` shall be interpreted
/// as **mute**, and the values `1..=63` as a scale factor of
/// `-50 dB` to `+12 dB` in 1 dB steps — i.e.
/// `decibels() == code - 51`, with the `51` codepoint at 0 dB
/// (unity). When the corresponding exists-flag (`pgmscle` /
/// `pgmscl2e` / `extpgmscle`) is `0`, "the program scale factor
/// shall be 0 dB (no scaling)" per §E.2.3.1.12/.14/.16 — the BSI
/// fields represent that absent state as `None`.
///
/// Per §E.3.10.1-2 the gain is applied "during the mixing process"
/// of a dual-decoder main + associated-service mixer (`pgmscl`
/// attenuates the program carried in the *same* substream;
/// `extpgmscl` attenuates the program carried in a *different*
/// bit stream or independent substream). The single-stream decode
/// path is unchanged — this is pure surfaced metadata for a
/// downstream §E.3.10 mixer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramScaleFactor(u8);

impl ProgramScaleFactor {
    /// Wraps a 6-bit wire codepoint. The upper two bits of `code`
    /// are ignored so a caller can pass a wider word verbatim.
    pub fn from_code(code: u8) -> Self {
        Self(code & 0x3F)
    }

    /// The raw 6-bit codepoint (`0..=63`) for bit-stream round-trip.
    pub fn raw(self) -> u8 {
        self.0
    }

    /// `true` for the `0` codepoint — §E.2.3.1.13 "the value 0 shall
    /// be interpreted as mute".
    pub fn is_mute(self) -> bool {
        self.0 == 0
    }

    /// The scale factor in dB: `Some(code - 51)` spanning `-50..=+12`
    /// for the codepoints `1..=63`; `None` for the mute codepoint,
    /// which has no finite dB value.
    pub fn decibels(self) -> Option<i8> {
        if self.0 == 0 {
            None
        } else {
            Some(self.0 as i8 - 51)
        }
    }

    /// Linear amplitude scale a §E.3.10 mixer multiplies the program
    /// by: `0.0` for the mute codepoint, otherwise `10^(dB / 20)`.
    pub fn linear(self) -> f32 {
        match self.decibels() {
            None => 0.0,
            Some(db) => 10f32.powf(f32::from(db) / 20.0),
        }
    }
}

/// §E.2.3.1.53-58 pan information — the 8-bit mean-direction index
/// (`panmean`, §E.2.3.1.54) plus the 6-bit reserved trailer
/// (`paninfo`, §E.2.3.1.55) an independent mono / 1+1 dual-mono
/// substream's mixing-metadata block can attach so a §E.3.10.8
/// dual-decoder mixer pans the mono associated-audio program across
/// the channels of the main audio service.
///
/// Wire scale per §E.2.3.1.54: index `0` points the panned virtual
/// source toward the **center** speaker location (defined as 0
/// degrees); each step is 1.5 degrees of clockwise rotation, so
/// indices `0..=239` span `0..=358.5` degrees while `240..=255` are
/// reserved. When the exists-flag (`paninfoe` / `paninfo2e`) is `0`
/// "the pan position word is defaulted to center" per
/// §E.2.3.1.53/.56 — the BSI fields represent that absent state as
/// `None` ([`PanInfo::CENTER`] is the equivalent explicit value).
///
/// §E.3.10.8 derives per-output-channel scale factors for the
/// associated program from the index — [`Self::stereo_scale_factors`]
/// implements the stereo-output table and
/// [`Self::surround_scale_factors`] the 5.1-output pair of tables
/// (captioned Tables E3.15-E3.17; the §E.3.10.8 prose cites them
/// off-by-one as E3.16-E3.18 — the captions are followed here). The
/// single-stream decode path is unchanged — this is pure surfaced
/// metadata for a downstream §E.3.10 mixer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanInfo {
    panmean: u8,
    reserved: u8,
}

impl PanInfo {
    /// The §E.2.3.1.53/.56 default when the exists-flag is `0`: pan
    /// position "center" (index 0 → the center speaker location).
    pub const CENTER: Self = Self {
        panmean: 0,
        reserved: 0,
    };

    /// Wraps the raw wire fields: the 8-bit `panmean` index and the
    /// 6-bit reserved `paninfo` word (upper bits of `reserved` are
    /// masked so a caller can pass a wider word verbatim).
    pub fn from_fields(panmean: u8, reserved: u8) -> Self {
        Self {
            panmean,
            reserved: reserved & 0x3F,
        }
    }

    /// The raw 8-bit `panmean` index (`0..=255`) for bit-stream
    /// round-trip.
    pub fn panmean(self) -> u8 {
        self.panmean
    }

    /// The raw 6-bit reserved `paninfo` field (§E.2.3.1.55 "reserved
    /// for future mixing applications"), preserved verbatim for
    /// bit-stream round-trip.
    pub fn reserved(self) -> u8 {
        self.reserved
    }

    /// `true` for the reserved index codepoints `240..=255`
    /// (§E.2.3.1.54 "values 240 to 255 are reserved").
    pub fn is_reserved_index(self) -> bool {
        self.panmean >= 240
    }

    /// Mean angle of rotation relative to the center position,
    /// clockwise, in degrees: `Some(panmean × 1.5)` spanning
    /// `0.0..=358.5` for indices `0..=239`; `None` for the reserved
    /// indices.
    pub fn degrees(self) -> Option<f32> {
        if self.is_reserved_index() {
            None
        } else {
            Some(f32::from(self.panmean) * 1.5)
        }
    }

    /// Table E3.15 — associated-audio scale factors `(AL, AR)` for
    /// stereo-output panning: the mono associated program is split
    /// into two channels mixed with the main service's Left / Right
    /// respectively. `None` for the reserved indices. Every
    /// non-reserved index is power-preserving (`AL² + AR² == 1`).
    pub fn stereo_scale_factors(self) -> Option<(f32, f32)> {
        use crate::padrao::f32::consts::FRAC_PI_2;
        let p = f32::from(self.panmean);
        match self.panmean {
            0..=19 => {
                let a = FRAC_PI_2 * ((p + 20.0) / 40.0);
                Some((a.cos(), a.sin()))
            }
            20..=99 => Some((0.0, 1.0)),
            100..=139 => {
                let a = FRAC_PI_2 * ((p - 100.0) / 40.0);
                Some((a.sin(), a.cos()))
            }
            140..=219 => Some((1.0, 0.0)),
            220..=239 => {
                let a = FRAC_PI_2 * ((p - 220.0) / 40.0);
                Some((a.cos(), a.sin()))
            }
            _ => None,
        }
    }

    /// Tables E3.16 + E3.17 — associated-audio scale factors
    /// `[AL, AC, AR, ALS, ARS]` for 5.1-channel-output panning: the
    /// mono associated program is split into five channels mixed
    /// with the main service's Left / Center / Right / Left Surround
    /// / Right Surround respectively (the LFE channel is not
    /// included per §E.3.10.8). `None` for the reserved indices.
    /// Every non-reserved index is power-preserving (the five
    /// squares sum to 1 — each range is a single sin/cos pair across
    /// two adjacent speakers).
    pub fn surround_scale_factors(self) -> Option<[f32; 5]> {
        use crate::padrao::f32::consts::FRAC_PI_2;
        let p = f32::from(self.panmean);
        match self.panmean {
            0..=19 => {
                let a = FRAC_PI_2 * (p / 20.0);
                Some([0.0, a.cos(), a.sin(), 0.0, 0.0])
            }
            20..=72 => {
                let a = FRAC_PI_2 * ((p - 20.0) / 53.0);
                Some([0.0, 0.0, a.cos(), 0.0, a.sin()])
            }
            73..=166 => {
                let a = FRAC_PI_2 * ((p - 73.0) / 94.0);
                Some([0.0, 0.0, 0.0, a.sin(), a.cos()])
            }
            167..=219 => {
                let a = FRAC_PI_2 * ((p - 167.0) / 53.0);
                Some([a.sin(), 0.0, 0.0, a.cos(), 0.0])
            }
            220..=239 => {
                let a = FRAC_PI_2 * ((p - 220.0) / 20.0);
                Some([a.cos(), a.sin(), 0.0, 0.0, 0.0])
            }
            _ => None,
        }
    }
}

/// §E.2.3.1.19-21 premix-compression control — the three fields the
/// `mixdef == 0x1` ("mixing option 2") body of an independent
/// substream's mixing-metadata block carries to steer a §E.3.10
/// dual-decoder mixer's *premix compression* process (the dynamic-
/// range / gain adjustment applied to the main audio service before
/// the associated program is mixed in):
///
/// * `premixcmpsel` (§E.2.3.1.19, 1 bit) — *premix compression word
///   select*. `false` ⇒ the `dynrng` field is used in the premix
///   compression process; `true` ⇒ the `compr` field is used.
/// * `drcsrc` (§E.2.3.1.20, 1 bit) — *dynamic-range-control word
///   source*. `false` ⇒ the `dynrng` / `compr` fields of the
///   **external** program (the one in a separate bit stream /
///   independent substream) control the mix; `true` ⇒ the fields of
///   the **current** substream are used. Recommended `false`.
/// * `premixcmpscl` (§E.2.3.1.21, 3 bits) — *premix compression word
///   scale factor*. Table E2.7 maps the code to a compression
///   gain-reduction ratio applied before the main-service / external
///   mix. Recommended `0b000` (no compression).
///
/// Per §E.2.3.1.21 all three fields "shall be present in the
/// bitstream. However they should be set to the recommended values,
/// as decoders are not required to use them." The single-stream
/// decode path is unchanged — this is pure surfaced metadata for a
/// downstream §E.3.10 mixer. The same three fields also appear inside
/// the `mixdef == 0x3` ("mixing option 4") `mixdata` body; this
/// surface covers the `mixdef == 0x1` carriage only (the variable
/// option-4 body stays an opaque skip).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PremixCompression {
    premixcmpsel: bool,
    drcsrc: bool,
    premixcmpscl: u8,
}

/// The compression word a §E.3.10 premix process draws on, selected
/// by `premixcmpsel` (§E.2.3.1.19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PremixCompressionWord {
    /// `premixcmpsel == 0` — the §5.4.3.x `dynrng` dynamic-range word.
    DynRng,
    /// `premixcmpsel == 1` — the §5.4.2.10 `compr` heavy-compression
    /// word.
    Compr,
}

/// Which program's dynamic-range-control words drive the mix, selected
/// by `drcsrc` (§E.2.3.1.20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrcSource {
    /// `drcsrc == 0` — the **external** program's `dynrng` / `compr`
    /// fields (the recommended setting).
    ExternalProgram,
    /// `drcsrc == 1` — the **current** substream's `dynrng` / `compr`
    /// fields.
    CurrentSubstream,
}

impl PremixCompression {
    /// Wraps the raw `mixdef == 0x1` body: `premixcmpsel` (1 bit),
    /// `drcsrc` (1 bit), and the 3-bit `premixcmpscl` code (upper bits
    /// masked so a caller can pass a wider word verbatim).
    pub fn from_fields(premixcmpsel: bool, drcsrc: bool, premixcmpscl: u8) -> Self {
        Self {
            premixcmpsel,
            drcsrc,
            premixcmpscl: premixcmpscl & 0x7,
        }
    }

    /// Raw `premixcmpsel` bit (§E.2.3.1.19) for bit-stream round-trip.
    pub fn premixcmpsel(self) -> bool {
        self.premixcmpsel
    }

    /// Raw `drcsrc` bit (§E.2.3.1.20) for bit-stream round-trip.
    pub fn drcsrc(self) -> bool {
        self.drcsrc
    }

    /// Raw 3-bit `premixcmpscl` code (§E.2.3.1.21) for bit-stream
    /// round-trip.
    pub fn premixcmpscl(self) -> u8 {
        self.premixcmpscl
    }

    /// Typed view of `premixcmpsel` — which compression word the
    /// premix process uses (§E.2.3.1.19).
    pub fn compression_word(self) -> PremixCompressionWord {
        if self.premixcmpsel {
            PremixCompressionWord::Compr
        } else {
            PremixCompressionWord::DynRng
        }
    }

    /// Typed view of `drcsrc` — which program's DRC words drive the
    /// mix (§E.2.3.1.20).
    pub fn drc_source(self) -> DrcSource {
        if self.drcsrc {
            DrcSource::CurrentSubstream
        } else {
            DrcSource::ExternalProgram
        }
    }

    /// `true` for the `0b110` `premixcmpscl` codepoint, which has no
    /// row in Table E2.7 (the table lists `000,001,010,011,100,101,111`
    /// only). Reserved / undefined; [`Self::scale_ratio`] returns
    /// `None` for it.
    pub fn is_premixcmpscl_reserved(self) -> bool {
        self.premixcmpscl == 0b110
    }

    /// Table E2.7 compression gain-reduction ratio for `premixcmpscl`:
    /// the seven listed codes map to `code / 6` (`0b000` ⇒ 0% / no
    /// compression, ascending in `1/6` steps to `0b111` ⇒ 100% /
    /// maximum compression). `None` for the unlisted `0b110`
    /// codepoint. The spec captions the column "Scale Factor" with
    /// percentage values (16.7%, 33.3%, …) that are exactly the
    /// `n/6` ratios rounded to one decimal.
    pub fn scale_ratio(self) -> Option<f32> {
        let sixth = match self.premixcmpscl {
            0b000 => 0,
            0b001 => 1,
            0b010 => 2,
            0b011 => 3,
            0b100 => 4,
            0b101 => 5,
            0b111 => 6,
            _ => return None, // 0b110: not in Table E2.7
        };
        Some(sixth as f32 / 6.0)
    }

    /// `true` for the recommended default configuration
    /// (§E.2.3.1.19-21): `premixcmpsel == 0`, `drcsrc == 0`,
    /// `premixcmpscl == 0b000` (no compression). An encoder writing a
    /// `mixdef == 0x1` block "should" set this; a decoder seeing a
    /// non-default configuration is the signal that the encoder
    /// actually intends premix compression to take effect.
    pub fn is_recommended_default(self) -> bool {
        !self.premixcmpsel && !self.drcsrc && self.premixcmpscl == 0
    }
}

/// Parsed E-AC-3 BSI — the subset actually needed by the round-1
/// decoder + dispatcher. Fields not surfaced are still parsed (the
/// bit cursor walk has to land at the start of `audfrm()`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Bsi {
    pub strmtyp: StreamType,
    pub substreamid: u8,
    /// `frmsiz` raw value. Frame size in bytes = `(frmsiz + 1) * 2`.
    pub frmsiz: u16,
    /// `fscod` raw value (2 bits). 0x3 indicates a reduced-rate stream
    /// (use `fscod2` for the actual rate).
    pub fscod: u8,
    /// `fscod2` (2 bits). Only valid when `fscod == 0x3`; 0xFF
    /// otherwise.
    pub fscod2: u8,
    /// Sample rate in Hz, derived from `(fscod, fscod2)`.
    pub sample_rate: u32,
    /// `numblkscod` raw value (2 bits). 0x3 = 6 blocks. 0/1/2 = 1/2/3
    /// blocks. When `fscod == 0x3` it is implicitly 0x3.
    pub numblkscod: u8,
    /// Number of audio blocks per syncframe (= 256 PCM samples each).
    /// Derived from `numblkscod`. Always 6 on reduced-rate streams.
    pub num_blocks: u8,
    /// §E.2.3.1.64 `convsync` — Converter Synchronization Flag.
    /// Present only on independent substreams with fractional frames
    /// (`strmtyp == 0 && numblkscod != 0x3`), where it marks the
    /// syncframe that starts a 6-block AC-3 conversion group; `None`
    /// when the field is absent from the syntax.
    pub convsync: Option<bool>,
    /// AC-3 audio coding mode (Table 5.8, §5.4.2.3) — channel layout.
    pub acmod: u8,
    /// Number of full-bandwidth channels (`acmod_nfchans(acmod)`).
    pub nfchans: u8,
    /// Whether the LFE channel is coded in this substream.
    pub lfeon: bool,
    /// Total channel count = `nfchans + lfeon`.
    pub nchans: u8,
    /// `bsid` (5 bits). 16 = canonical Annex E; 11..15 = backward-
    /// compatible Annex E variants.
    pub bsid: u8,
    /// Dialogue normalization, 1..=31 dB below reference. 0 in the
    /// stream is reserved → mapped to 31 per §5.4.2.8 (Annex E reuses
    /// the base spec semantics). For a typed surface exposing the
    /// §7.6 reproduction-gain derivation, use
    /// [`Self::dialogue_normalization`].
    pub dialnorm: u8,
    /// §5.4.2.16 dialogue normalization for Ch2 in 1+1 dual-mono
    /// Annex E streams (`acmod == 0`). `None` outside `acmod == 0`.
    /// Same post-remap `1..=31` semantics as
    /// [`Self::dialnorm`] (the `0` wire codepoint maps to `31`).
    ///
    /// For the typed surface, see
    /// [`Self::dialogue_normalization_ch2`].
    pub dialnorm_ch2: Option<u8>,
    /// `chanmap` field (16 bits, dependent substream only). `None`
    /// when `strmtyp != Dependent` or `chanmape == 0`.
    ///
    /// Per Table E2.5, bit *i* (counted from the field's MSB → bit 0
    /// = MSB) flags channel location *i* — see the table for the
    /// label assignment.
    pub chanmap: Option<u16>,
    /// Annex E mixmdata mix levels (Table E1.2 §E.1.2.2). `Some` when
    /// `mixmdate == 1` AND the per-channel-presence guards in
    /// `parse_mixing_metadata` fire (3 front channels for the LtRt/LoRo
    /// **center** codes, a surround channel for the **surround** codes);
    /// fields that the guard skips read back as `0xFF` so callers can
    /// distinguish "spec-absent" from a legitimate 0b000 code.
    ///
    /// The 3-bit codewords map to linear gains via the same Tables
    /// D2.3-D2.6 used by base AC-3's Annex D xbsi1 — Annex E §E.2.3.1.3-6
    /// states "the value of \[field\] is the same as defined for AC-3
    /// in Annex D, §2.3.1.3 [-6]". Reuse of [`AnnexDMixLevels`] keeps a
    /// single source of truth.
    pub annex_e_mix_levels: Option<AnnexDMixLevels>,
    /// Annex E mixmdata preferred-stereo-downmix advisory (`dmixmod`,
    /// 2 bits) — Table E1.2 §E.1.2.2 reuses Annex D §2.3.1.2 semantics
    /// (`00` = not indicated, `01` = LtRt preferred, `10` = LoRo
    /// preferred, `11` = reserved). `0xFF` when `mixmdate == 0` or the
    /// `acmod > 2` guard fires.
    pub dmixmod: u8,
    /// Annex E mixmdata preferred stereo downmix mode (Table E1.2
    /// §E.1.2.2 reusing Annex D §2.3.1.2 / Table D2.2), surfaced as a
    /// typed [`StereoDownmixPreference`]. `Some` only when
    /// `mixmdate == 1` AND `acmod > 2`; `None` otherwise (the
    /// per-Table-E1.2 guard skips the 2-bit slot for mono / 2/0
    /// streams, and a `mixmdate == 0` syncframe skips the entire
    /// mixing-metadata block). Equivalent to the typed view of
    /// [`Bsi::dmixmod`] where the `0xFF` "absent" sentinel becomes
    /// `None`; the raw field stays authoritative for bit-stream
    /// round-trip and the typed surface is a thin convenience over
    /// it. Lets a §3.1.1 auto-mode two-channel-downmix router pick
    /// LtRt vs LoRo without consulting a magic-number sentinel —
    /// shared with the base-syntax [`crate::bsi::Bsi::dmixmod_preference`]
    /// so a single chain consumer can handle both syntaxes.
    pub dmixmod_preference: Option<StereoDownmixPreference>,
    /// Annex E mixmdata LFE mix level (`lfemixlevcod`, 5 bits, §E.1.2.2).
    /// `Some` when `lfeon == 1`, `mixmdate == 1`, and `lfemixlevcode == 1`;
    /// `None` otherwise. The 5-bit code is **not** consulted by the
    /// round-129 downmix (LFE stays muted per §7.8) but is surfaced so
    /// downstream tooling and a future LFE-into-stereo bass-route can
    /// honour it without re-parsing the BSI.
    pub lfemixlevcod: Option<u8>,
    /// §E.2.3.1.12-13 program scale factor (`pgmscl`) — the gain a
    /// §E.3.10 dual-decoder mixer applies to the program carried in
    /// *this* substream while mixing it with an associated service.
    /// `Some` only when `mixmdate == 1`, the substream is independent
    /// (Table E1.2 emits the `pgmscle` chain under
    /// `strmtyp == 0x0` only), AND `pgmscle == 1`; `None` otherwise —
    /// per §E.2.3.1.12 the absent state means "0 dB (no scaling)".
    /// See [`ProgramScaleFactor`] for the mute / `-50..=+12 dB` wire
    /// scale. The single-stream decode path does not consult it.
    pub pgmscl: Option<ProgramScaleFactor>,
    /// §E.2.3.1.14-15 program scale factor #2 (`pgmscl2`) — same
    /// scale as [`Bsi::pgmscl`] but applying to the second audio
    /// channel when `acmod` indicates two independent channels (1+1
    /// dual mono). `Some` only when `mixmdate == 1`, the substream is
    /// independent, `acmod == 0`, AND `pgmscl2e == 1`.
    pub pgmscl2: Option<ProgramScaleFactor>,
    /// §E.2.3.1.16-17 external program scale factor (`extpgmscl`) —
    /// the gain a §E.3.10 mixer applies to an *external* program (one
    /// carried in a separate bit stream or independent substream from
    /// the one carrying this instance). Same wire scale as
    /// [`Bsi::pgmscl`] per §E.2.3.1.17. `Some` only when
    /// `mixmdate == 1`, the substream is independent, AND
    /// `extpgmscle == 1`.
    pub extpgmscl: Option<ProgramScaleFactor>,
    /// §E.2.3.1.53-55 pan information (`panmean` + the reserved
    /// `paninfo` trailer) — the mean-direction index a §E.3.10.8
    /// mixer uses to pan this mono associated-audio program across
    /// the channels of the main audio service. `Some` only when
    /// `mixmdate == 1`, the substream is independent (Table E1.2
    /// emits the chain under `strmtyp == 0x0` only),
    /// `acmod < 0x2` (mono or 1+1 dual-mono source), AND
    /// `paninfoe == 1`; `None` otherwise — per §E.2.3.1.53 the
    /// absent state defaults the pan position word to "center"
    /// ([`PanInfo::CENTER`]). See [`PanInfo`] for the 1.5-degree
    /// index scale and the Table E3.15-E3.17 output scale factors.
    /// The single-stream decode path does not consult it.
    pub paninfo: Option<PanInfo>,
    /// §E.2.3.1.56-58 pan information #2 (`panmean2` + `paninfo2`)
    /// — same meaning as [`Bsi::paninfo`] but applying to the second
    /// audio channel when `acmod` indicates two independent channels
    /// (1+1 dual mono). `Some` only when `mixmdate == 1`, the
    /// substream is independent, `acmod == 0`, AND `paninfo2e == 1`.
    pub paninfo2: Option<PanInfo>,
    /// §E.2.3.1.19-21 premix-compression control (`premixcmpsel` /
    /// `drcsrc` / `premixcmpscl`) — the three fields that steer a
    /// §E.3.10 mixer's premix compression process. `Some` only when
    /// `mixmdate == 1`, the substream is independent, AND the
    /// mixing-metadata block selects `mixdef == 0x1` ("mixing option
    /// 2"); `None` otherwise (a `mixdef ∈ {0, 2, 3}` block does not
    /// carry the three fields as a standalone 5-bit group, and a
    /// `mixmdate == 0` syncframe skips the whole block). See
    /// [`PremixCompression`] for the field semantics + Table E2.7
    /// scale lookup. The single-stream decode path does not consult
    /// it.
    pub premix_compression: Option<PremixCompression>,
    /// Heavy compression gain word (`compr`, §E.2.3.1.x / §5.4.2.10 +
    /// §7.7.2.2 reused per Annex E). Identical semantics + wire format
    /// to base AC-3 — see [`CompressionGain`] for the X/Y decode. For
    /// 1+1 dual-mono (`acmod == 0`) this is the Ch1 word; Ch2 is
    /// surfaced separately as [`Bsi::compr_ch2`]. `Some` when
    /// `compre == 1`; `None` otherwise.
    pub compr: Option<CompressionGain>,
    /// Ch2 heavy compression gain word for 1+1 dual-mono only. `None`
    /// outside `acmod == 0`, or inside `acmod == 0` when `compr2e == 0`.
    pub compr_ch2: Option<CompressionGain>,
    /// Bit-stream mode (`bsmod`, 3 bits, Table 5.7 semantics). In the
    /// Annex E syntax this word lives inside the informational-metadata
    /// block, so it is `Some` only when `infomdate == 1`; `None` means
    /// "not transmitted" (treat as `0` = complete main).
    pub bsmod: Option<u8>,
    /// Dolby Surround EX mode (§E.2.3.1.x informational metadata, gated
    /// by `infomdate==1` AND `acmod >= 6`). Carries the same semantics
    /// as Annex D §2.3.1.8 / Table D2.7 — see
    /// [`crate::bsi::DolbySurroundExMode`]. `None` when the informational
    /// metadata block was absent or when `acmod < 6` (no stereo
    /// surround pair to drive the EX matrix).
    pub dsurexmod: Option<DolbySurroundExMode>,
    /// Dolby Headphone mode (§E.2.3.1.x informational metadata, gated
    /// by `infomdate==1` AND `acmod == 2`). Same semantics as Annex D
    /// §2.3.1.9 / Table D2.8 — see
    /// [`crate::bsi::DolbyHeadphoneMode`]. `None` when the
    /// informational metadata block was absent or when `acmod != 2`.
    pub dheadphonmod: Option<DolbyHeadphoneMode>,
    /// Base-syntax Dolby Surround mode reused inside the Annex E
    /// informational-metadata block. `Some` only when `infomdate == 1`
    /// AND `acmod == 2` (2/0 stereo — the only channel layout that
    /// carries the codeword on the wire per Table 5.11 / §5.4.2.6,
    /// reused verbatim by Annex E §E.2.3.1.x); `None` otherwise. Same
    /// semantics as [`crate::bsi::Bsi::dolby_surround_mode`] — see
    /// [`crate::bsi::DolbySurroundMode`] for the typed surface. Single
    /// source of truth across base + Annex E so a chain consumer can
    /// route both syntaxes through one branch on
    /// [`Bsi::dolby_surround_mode`].
    pub dolby_surround_mode: Option<DolbySurroundMode>,
    /// A/D converter type for the Ch1 audio production (§E.2.3.1.x
    /// informational metadata, gated by `infomdate==1` AND
    /// `audprodie==1`). Same semantics as Annex D §2.3.1.10 / Table
    /// D2.9 — see [`crate::bsi::AdConverterType`]. `None` when the
    /// audio-production block was absent.
    pub adconvtyp: Option<AdConverterType>,
    /// A/D converter type for the Ch2 audio production in 1+1
    /// dual-mono (`acmod == 0` AND `audprodi2e == 1`). `None` outside
    /// 1+1 mode or when `audprodi2e == 0`.
    pub adconvtyp_ch2: Option<AdConverterType>,
    /// §E.2.3.1.x audio production information (`mixlevel` + `roomtyp`)
    /// for the main channel, gated by `infomdate == 1` AND
    /// `audprodie == 1`. Same semantics as base AC-3 §5.4.2.13-15 — see
    /// [`AudioProductionInfo`]. `None` when the informational metadata
    /// block was absent or when the encoder did not emit the production
    /// chain.
    pub audio_production: Option<AudioProductionInfo>,
    /// §E.2.3.1.x Ch2 audio production information for 1+1 dual-mono
    /// streams (`acmod == 0` AND `audprodi2e == 1`). `None` outside
    /// 1+1 mode or when the Ch2 production chain was absent.
    pub audio_production_ch2: Option<AudioProductionInfo>,
    /// §E.2.3.1.62-65 distribution-control hint pair — same
    /// `copyrightb` (§5.4.2.24) + `origbs` (§5.4.2.25) semantics as
    /// base AC-3, sitting inside the informational-metadata block
    /// gated by `infomdate == 1`. `None` when the encoder set
    /// `infomdate == 0`. The decoder does not act on either bit; a
    /// chain consumer can enforce a distribution / archival policy
    /// without re-parsing the BSI. See [`crate::bsi::CopyrightInfo`]
    /// for the typed surface.
    pub copyright_info: Option<CopyrightInfo>,
    /// §5.4.2.29-31 additional bit-stream information payload reused
    /// verbatim by Annex E (Table E1.2 closes the BSI walk with
    /// `addbsie + addbsil + addbsi` exactly as base AC-3 does at
    /// §5.3.2). `Some` when `addbsie == 1`; `None` when the encoder
    /// did not emit the trailer. Same semantics as
    /// [`crate::bsi::Bsi::addbsi`] — see [`AdditionalBitStreamInfo`].
    pub addbsi: Option<AdditionalBitStreamInfo>,
    /// Frame size in bytes — `(frmsiz + 1) * 2`. Cached so the
    /// dispatcher can range-check the packet without re-doing
    /// arithmetic.
    pub frame_bytes: u32,
    /// Total number of bits the parser consumed out of the input
    /// slice. Callers seek the audfrm parser to exactly this offset.
    pub bits_consumed: u64,
}

impl Bsi {
    /// Typed view over [`Bsi::dialnorm`] per §5.4.2.8 (reused by
    /// Annex E). Identical surface to
    /// [`crate::bsi::Bsi::dialogue_normalization`] — see that
    /// accessor for the §7.6 reproduction-gain derivation.
    pub fn dialogue_normalization(&self) -> DialNorm {
        DialNorm::from_wire(self.dialnorm)
    }

    /// Typed view over [`Bsi::dialnorm_ch2`] per §5.4.2.16 — the
    /// Ch2 mirror in Annex E 1+1 dual-mono streams. `None` outside
    /// `acmod == 0`.
    pub fn dialogue_normalization_ch2(&self) -> Option<DialNorm> {
        self.dialnorm_ch2.map(DialNorm::from_wire)
    }

    /// Typed view over [`Bsi::dmixmod_preference`] — the Annex E
    /// mixmdata preferred stereo downmix mode (Table E1.2 §E.1.2.2
    /// reusing Annex D §2.3.1.2 / Table D2.2). `Some` only when
    /// `mixmdate == 1` AND `acmod > 2`; `None` otherwise. Identical
    /// surface to [`crate::bsi::Bsi::stereo_downmix_preference`] so
    /// a §3.1.1 auto-mode two-channel-downmix router can be shared
    /// between the base AC-3 and Annex E paths.
    pub fn stereo_downmix_preference(&self) -> Option<StereoDownmixPreference> {
        self.dmixmod_preference
    }

    /// Typed view over [`Bsi::dolby_surround_mode`] — the §E.2.3.1.x
    /// Dolby Surround mode reused verbatim from base AC-3 Table 5.11.
    /// `Some` only when `infomdate == 1` AND `acmod == 2` (2/0 stereo
    /// — the only channel layout that carries the codeword on the
    /// wire); `None` otherwise. Identical surface to
    /// [`crate::bsi::Bsi::dolby_surround_mode`] so a chain consumer
    /// can route both base and Annex E syntaxes through one branch.
    pub fn dolby_surround_mode(&self) -> Option<DolbySurroundMode> {
        self.dolby_surround_mode
    }
}

/// Parse the E-AC-3 BSI starting at byte 0 of `data` (the byte *just
/// after* the 16-bit syncword — i.e. the third byte of the syncframe).
///
/// Returns `Err(Error::Invalid)` for reserved / illegal field
/// combinations (`fscod2 == 0x3`, `bsid == 9 || bsid == 10` per
/// §E.2.3.1.6, or a malformed `addbsi` length).
pub fn parse(data: &[u8]) -> Result<Bsi> {
    let mut br = BitReader::new(data);
    parse_with(&mut br)
}

/// Variant that reads from an externally-managed [`BitReader`] so a
/// caller already positioned past the syncword can share its cursor.
pub fn parse_with(br: &mut BitReader<'_>) -> Result<Bsi> {
    let start_bits = br.bit_position();

    // §E.2.3.1.1
    let strmtyp_raw = br.read_u32(2)? as u8;
    let strmtyp = StreamType::from_u8(strmtyp_raw);
    if matches!(strmtyp, StreamType::Reserved) {
        return Err(Error::invalid("eac3 bsi: strmtyp '11' is reserved"));
    }

    // §E.2.3.1.2
    let substreamid = br.read_u32(3)? as u8;

    // §E.2.3.1.3 — 11-bit value, frame_size_in_words = frmsiz + 1.
    let frmsiz = br.read_u32(11)? as u16;
    let frame_words = (frmsiz as u32) + 1;
    let frame_bytes = frame_words * 2;
    if !(64..=4096).contains(&frame_bytes) {
        // Spec note in §E.2.3.1.3: "values at the lower end of this
        // range do not occur as they do not represent enough words to
        // convey a complete syncframe". We still accept anything that
        // can plausibly fit a syncinfo + bsi + crc2; downstream sanity
        // checks reject runts.
        if frame_bytes < 8 {
            return Err(Error::invalid(format!(
                "eac3 bsi: frmsiz {frmsiz} → frame {frame_bytes} bytes is too small"
            )));
        }
    }

    // §E.2.3.1.4
    let fscod = br.read_u32(2)? as u8;
    // §E.2.3.1.5 — fscod2 OR numblkscod
    let (fscod2, numblkscod) = if fscod == 0x3 {
        let f2 = br.read_u32(2)? as u8;
        if f2 == 0x3 {
            return Err(Error::invalid(
                "eac3 bsi: fscod2 '11' is reserved (Table E2.3)",
            ));
        }
        // numblkscod is implicitly 0x3 (six blocks per syncframe) when
        // fscod indicates a reduced-rate stream.
        (f2, 0x3u8)
    } else {
        (0xFFu8, br.read_u32(2)? as u8)
    };
    let num_blocks = match numblkscod {
        0 => 1u8,
        1 => 2,
        2 => 3,
        _ => 6,
    };
    let sample_rate = match (fscod, fscod2) {
        (0, _) => 48_000,
        (1, _) => 44_100,
        (2, _) => 32_000,
        (3, 0) => 24_000,
        (3, 1) => 22_050,
        (3, 2) => 16_000,
        _ => unreachable!("fscod/fscod2 combos covered above"),
    };

    // §E.2.3.1.x acmod / lfeon
    let acmod = br.read_u32(3)? as u8;
    let lfeon = br.read_u32(1)? != 0;
    let nfchans = acmod_nfchans(acmod);
    let nchans = nfchans + u8::from(lfeon);

    // §E.2.3.1.6
    let bsid = br.read_u32(5)? as u8;
    if bsid == 9 || bsid == 10 || bsid > 16 {
        return Err(Error::Unsupported(format!(
            "eac3 bsi: bsid {bsid} is reserved/illegal per §E.2.3.1.6"
        )));
    }
    if bsid <= BSID_BASE_AC3_MAX {
        // Caller should have routed this packet to the base AC-3
        // parser (which itself handles bsid ≤ 8 + the tolerated 9..=10
        // safety margin we permit elsewhere). Surfacing a clear error
        // protects against double-dispatch bugs in the decoder loop.
        return Err(Error::Unsupported(format!(
            "eac3 bsi: bsid {bsid} routes through the base AC-3 parser, not Annex E"
        )));
    }

    // §5.4.2.8 (reused) — dialnorm 0 maps to 31.
    let dialnorm_raw = br.read_u32(5)? as u8;
    let dialnorm = if dialnorm_raw == 0 { 31 } else { dialnorm_raw };

    let compre = br.read_u32(1)? != 0;
    let compr = if compre {
        Some(CompressionGain::from_byte(br.read_u32(8)? as u8))
    } else {
        None
    };

    // 1+1 dual-mono (acmod == 0): second copy of dialnorm + compr.
    let (dialnorm_ch2, compr_ch2) = if acmod == 0 {
        // §5.4.2.16 (reused by Annex E) — dialnorm2 has the same
        // meaning as dialnorm; the `0` codepoint is reserved and
        // remaps to `31` per §5.4.2.8.
        let dialnorm2_raw = br.read_u32(5)? as u8;
        let dialnorm2 = if dialnorm2_raw == 0 {
            31
        } else {
            dialnorm2_raw
        };
        let compr2e = br.read_u32(1)? != 0;
        let c2 = if compr2e {
            Some(CompressionGain::from_byte(br.read_u32(8)? as u8))
        } else {
            None
        };
        (Some(dialnorm2), c2)
    } else {
        (None, None)
    };

    // §E.2.3.1.7-8 — chanmape / chanmap, dependent substream only.
    let chanmap = if matches!(strmtyp, StreamType::Dependent) {
        let chanmape = br.read_u32(1)? != 0;
        if chanmape {
            Some(br.read_u32(16)? as u16)
        } else {
            None
        }
    } else {
        None
    };

    // §E.2.3.1.9-61 — mixing meta-data block.
    let mixmdate = br.read_u32(1)? != 0;
    let MixingMetadata {
        annex_e_mix_levels,
        dmixmod,
        dmixmod_preference,
        lfemixlevcod,
        pgmscl,
        pgmscl2,
        extpgmscl,
        paninfo,
        paninfo2,
        premix_compression,
    } = if mixmdate {
        parse_mixing_metadata(br, acmod, lfeon, strmtyp, numblkscod)?
    } else {
        MixingMetadata::ABSENT
    };

    // §E.2.3.1.62 ff — informational meta-data.
    let infomdate = br.read_u32(1)? != 0;
    let (
        bsmod,
        dsurexmod,
        dheadphonmod,
        dolby_surround_mode,
        adconvtyp,
        adconvtyp_ch2,
        audio_production,
        audio_production_ch2,
        copyright_info,
    ) = if infomdate {
        let info = parse_informational_metadata(br, acmod, fscod)?;
        (
            Some(info.bsmod),
            info.dsurexmod,
            info.dheadphonmod,
            info.dolby_surround_mode,
            info.adconvtyp,
            info.adconvtyp_ch2,
            info.audio_production,
            info.audio_production_ch2,
            Some(info.copyright_info),
        )
    } else {
        (None, None, None, None, None, None, None, None, None)
    };

    // §E.2.3.1.64-65 — convsync (independent substream, fractional
    // frames) and the strmtyp == 2 blkid / frmsizecod tail sit
    // OUTSIDE the if(infomdate) block (Table E1.2): they are present
    // whether or not the informational block is. (They were
    // previously read inside parse_informational_metadata, desyncing
    // the BSI tail of every fractional-frame stream without an
    // informational block by 1 bit.)
    let convsync = if matches!(strmtyp, StreamType::Independent) && numblkscod != 0x3 {
        Some(br.read_u32(1)? != 0)
    } else {
        None
    };
    if matches!(strmtyp, StreamType::Ac3Convert) {
        // §E.2.3.1.65: blkid = 1 implicit on 6-block frames;
        // frmsizecod follows only when blkid is set.
        let blkid = if numblkscod != 0x3 {
            br.read_u32(1)? != 0
        } else {
            true
        };
        if blkid {
            let _frmsizecod = br.read_u32(6)?;
        }
    }

    // addbsi — §5.4.2.29-31 trailer of 1..=64 encoder-defined bytes
    // (Table E1.2 reuses base AC-3's syntax). Per §5.4.2.30 the
    // decoder PCM path does not consult the payload, but it is
    // surfaced verbatim for chain consumers (encoder-private
    // metadata, OAMD packetisation) and the cursor is advanced
    // exactly `7 + 8 × (addbsil + 1)` bits.
    let addbsie = br.read_u32(1)? != 0;
    let addbsi = if addbsie {
        let addbsil = br.read_u32(6)? as u8;
        let nbytes = addbsil as usize + 1;
        let mut payload = Vec::with_capacity(nbytes);
        for _ in 0..nbytes {
            payload.push(br.read_u32(8)? as u8);
        }
        AdditionalBitStreamInfo::from_addbsil_and_payload(addbsil, payload)
    } else {
        None
    };

    let bits_consumed = br.bit_position() - start_bits;

    Ok(Bsi {
        strmtyp,
        substreamid,
        frmsiz,
        fscod,
        fscod2,
        sample_rate,
        numblkscod,
        num_blocks,
        convsync,
        acmod,
        nfchans,
        lfeon,
        nchans,
        bsid,
        dialnorm,
        dialnorm_ch2,
        chanmap,
        annex_e_mix_levels,
        dmixmod,
        dmixmod_preference,
        lfemixlevcod,
        pgmscl,
        pgmscl2,
        extpgmscl,
        paninfo,
        paninfo2,
        premix_compression,
        compr,
        compr_ch2,
        bsmod,
        dsurexmod,
        dheadphonmod,
        dolby_surround_mode,
        adconvtyp,
        adconvtyp_ch2,
        audio_production,
        audio_production_ch2,
        copyright_info,
        addbsi,
        frame_bytes,
        bits_consumed,
    })
}

/// Fields the §E.2.3.1.9-61 mixing-metadata walk surfaces to the
/// public [`Bsi`]. Per the spec's guards (Table E1.2):
///  * `dmixmod` is only present when `acmod > 2` (more than 2 channels).
///  * `ltrtcmixlev` / `lorocmixlev` only when 3 front channels exist
///    (`acmod & 0x1 != 0 && acmod > 2`).
///  * `ltrtsurmixlev` / `lorosurmixlev` only when a surround channel
///    exists (`acmod & 0x4 != 0`).
///  * `lfemixlevcod` only when `lfeon && lfemixlevcode == 1`.
///  * `pgmscl` / `pgmscl2` / `extpgmscl` only on independent
///    substreams (`strmtyp == 0x0`) when the respective exists-flag
///    is set (`pgmscl2` additionally requires `acmod == 0`).
///  * `paninfo` / `paninfo2` only on independent substreams with
///    `acmod < 0x2` (mono or 1+1 dual-mono source) when the
///    respective exists-flag is set (`paninfo2` additionally
///    requires `acmod == 0`).
///
/// Codewords whose guards fail read back as `0xFF` inside
/// [`AnnexDMixLevels`] so callers can distinguish "spec-absent" from a
/// legitimate `0b000` (1.414×) code. The `annex_e_mix_levels` `Option`
/// itself is `None` only when none of the four center/surround fields
/// were present (mono / 2/0 stereo with no surrounds) — those layouts
/// have no downmix to refine.
struct MixingMetadata {
    annex_e_mix_levels: Option<AnnexDMixLevels>,
    dmixmod: u8,
    dmixmod_preference: Option<StereoDownmixPreference>,
    lfemixlevcod: Option<u8>,
    pgmscl: Option<ProgramScaleFactor>,
    pgmscl2: Option<ProgramScaleFactor>,
    extpgmscl: Option<ProgramScaleFactor>,
    paninfo: Option<PanInfo>,
    paninfo2: Option<PanInfo>,
    premix_compression: Option<PremixCompression>,
}

impl MixingMetadata {
    /// The `mixmdate == 0` state — every surfaced field absent (the
    /// program scale factors default to "0 dB, no scaling" per
    /// §E.2.3.1.12/.14/.16, and the pan position words default to
    /// "center" per §E.2.3.1.53/.56, all represented as `None`).
    const ABSENT: Self = Self {
        annex_e_mix_levels: None,
        dmixmod: 0xFF,
        dmixmod_preference: None,
        lfemixlevcod: None,
        pgmscl: None,
        pgmscl2: None,
        extpgmscl: None,
        paninfo: None,
        paninfo2: None,
        premix_compression: None,
    };
}

fn parse_mixing_metadata(
    br: &mut BitReader<'_>,
    acmod: u8,
    lfeon: bool,
    strmtyp: StreamType,
    numblkscod: u8,
) -> Result<MixingMetadata> {
    // §E.2.3.1 mixing metadata — Table E1.2.
    // dmixmod (2) when acmod > 0x2 (more than 2 channels).
    let (dmixmod, dmixmod_preference) = if acmod > 0x2 {
        let raw = br.read_u32(2)? as u8;
        (raw, Some(StereoDownmixPreference::from_code(raw)))
    } else {
        (0xFFu8, None)
    };
    // ltrtcmixlev (3) + lorocmixlev (3) when 3 front channels exist.
    let (ltrtcmixlev, lorocmixlev) = if (acmod & 0x1) != 0 && acmod > 0x2 {
        (br.read_u32(3)? as u8, br.read_u32(3)? as u8)
    } else {
        (0xFFu8, 0xFFu8)
    };
    // ltrtsurmixlev (3) + lorosurmixlev (3) when a surround channel exists.
    let (ltrtsurmixlev, lorosurmixlev) = if (acmod & 0x4) != 0 {
        (br.read_u32(3)? as u8, br.read_u32(3)? as u8)
    } else {
        (0xFFu8, 0xFFu8)
    };
    let annex_e_mix_levels = if ltrtcmixlev != 0xFF
        || lorocmixlev != 0xFF
        || ltrtsurmixlev != 0xFF
        || lorosurmixlev != 0xFF
    {
        Some(AnnexDMixLevels {
            ltrtcmixlev,
            ltrtsurmixlev,
            lorocmixlev,
            lorosurmixlev,
        })
    } else {
        None
    };
    // lfemixlevcode (1) + lfemixlevcod (5) when LFE on.
    let lfemixlevcod = if lfeon {
        let lfemixlevcode = br.read_u32(1)? != 0;
        if lfemixlevcode {
            Some(br.read_u32(5)? as u8)
        } else {
            None
        }
    } else {
        None
    };
    // strmtyp == 0x0 (independent) emits pgmscle/pgmscl + extpgmscle/
    // extpgmscl + mixdef + (mixdef-dependent body).
    let mut pgmscl = None;
    let mut pgmscl2 = None;
    let mut extpgmscl = None;
    let mut paninfo = None;
    let mut paninfo2 = None;
    let mut premix_compression = None;
    if matches!(strmtyp, StreamType::Independent) {
        // §E.2.3.1.12-13 — program scale factor for this substream's
        // own program. Absent ⇒ 0 dB (no scaling).
        let pgmscle = br.read_u32(1)? != 0;
        if pgmscle {
            pgmscl = Some(ProgramScaleFactor::from_code(br.read_u32(6)? as u8));
        }
        if acmod == 0 {
            // §E.2.3.1.14-15 — same meaning as pgmscl, applied to the
            // second channel of a 1+1 dual-mono program.
            let pgmscl2e = br.read_u32(1)? != 0;
            if pgmscl2e {
                pgmscl2 = Some(ProgramScaleFactor::from_code(br.read_u32(6)? as u8));
            }
        }
        // §E.2.3.1.16-17 — scale factor for an *external* program
        // (carried in a different bit stream / independent substream),
        // same wire scale as pgmscl.
        let extpgmscle = br.read_u32(1)? != 0;
        if extpgmscle {
            extpgmscl = Some(ProgramScaleFactor::from_code(br.read_u32(6)? as u8));
        }
        let mixdef = br.read_u32(2)?;
        match mixdef {
            0 => { /* no additional bits */ }
            1 => {
                // §E.2.3.1.19-21 — premixcmpsel(1) + drcsrc(1) +
                // premixcmpscl(3) = 5 bits ("mixing option 2").
                let premixcmpsel = br.read_u32(1)? != 0;
                let drcsrc = br.read_u32(1)? != 0;
                let premixcmpscl = br.read_u32(3)? as u8;
                premix_compression = Some(PremixCompression::from_fields(
                    premixcmpsel,
                    drcsrc,
                    premixcmpscl,
                ));
            }
            2 => {
                // mixdata = 12 bits (Table E1.2 — "mixing option 3, 12 bits reserved").
                let _ = br.read_u32(12)?;
            }
            _ => {
                // mixdef == 3: variable-length mixing parameter block.
                // mixdeflen(5), mixdata2e(1), if mixdata2e {…}, mixdata3e(1),
                // if mixdata3e {…}, mixdata field (8*(mixdeflen+2) - num_mixdata_bits),
                // mixdatafill (0..7 bits to round to a byte).
                let mixdeflen = br.read_u32(5)?;
                let mut bits_used: u32 = 5; // mixdeflen itself
                let mixdata2e = br.read_u32(1)? != 0;
                bits_used += 1;
                if mixdata2e {
                    bits_used += parse_mixdata2_block(br, acmod, lfeon)?;
                }
                let mixdata3e = br.read_u32(1)? != 0;
                bits_used += 1;
                if mixdata3e {
                    bits_used += parse_mixdata3_block(br)?;
                }
                let mixdata_bits_total = 8 * (mixdeflen + 2);
                if bits_used >= mixdata_bits_total {
                    // Spec note: bits_used must be ≤ mixdata_bits_total.
                    // If we've already consumed more than the budget,
                    // the bit stream is malformed — bail.
                    return Err(Error::invalid(format!(
                        "eac3 bsi: mixdata overrun (used {bits_used} bits, budget {mixdata_bits_total})"
                    )));
                }
                let pad = mixdata_bits_total - bits_used;
                br.skip(pad)?;
                // mixdatafill rounds the field to a whole byte. After
                // the fixed 8*(mixdeflen+2) bits the field is byte-aligned
                // by construction; nothing more to do.
            }
        }
        // §E.2.3.1.53-58 — paninfoe / panmean / paninfo (+ the #2
        // copies in 1+1 dual mono) — only when acmod < 2 (a §E.3.10.8
        // mixer pans a *mono* associated program across the main
        // service's channels). Note the Table E1.2 row prints the
        // 6-bit reserved field as "paninfoe"; the §E.2.3.1.55 heading
        // names it `paninfo`.
        if acmod < 0x2 {
            let paninfoe = br.read_u32(1)? != 0;
            if paninfoe {
                let panmean = br.read_u32(8)? as u8;
                let reserved = br.read_u32(6)? as u8;
                paninfo = Some(PanInfo::from_fields(panmean, reserved));
            }
            if acmod == 0 {
                let paninfo2e = br.read_u32(1)? != 0;
                if paninfo2e {
                    let panmean2 = br.read_u32(8)? as u8;
                    let reserved2 = br.read_u32(6)? as u8;
                    paninfo2 = Some(PanInfo::from_fields(panmean2, reserved2));
                }
            }
        }
        // frmmixcfginfoe — and per-block blkmixcfginfo.
        let frmmixcfginfoe = br.read_u32(1)? != 0;
        if frmmixcfginfoe {
            if numblkscod == 0 {
                let _blkmixcfginfo0 = br.read_u32(5)?;
            } else {
                let nblks = match numblkscod {
                    1 => 2u32,
                    2 => 3,
                    _ => 6,
                };
                for _ in 0..nblks {
                    let blkmixcfginfoe = br.read_u32(1)? != 0;
                    if blkmixcfginfoe {
                        let _blkmixcfginfo = br.read_u32(5)?;
                    }
                }
            }
        }
    }
    Ok(MixingMetadata {
        annex_e_mix_levels,
        dmixmod,
        dmixmod_preference,
        lfemixlevcod,
        pgmscl,
        pgmscl2,
        extpgmscl,
        paninfo,
        paninfo2,
        premix_compression,
    })
}

/// Parses the body of `mixdata2e` (mixing option 4 with extra channel
/// scale factors). Returns the number of bits consumed.
fn parse_mixdata2_block(br: &mut BitReader<'_>, _acmod: u8, _lfeon: bool) -> Result<u32> {
    let mut bits = 0u32;
    // premixcmpsel(1) + drcsrc(1) + premixcmpscl(3) = 5 bits.
    let _ = br.read_u32(5)?;
    bits += 5;
    // For each of L/C/R/Ls/Rs/LFE: presence(1) + (if set) scale(4) = 5 bits.
    // Plus dmixscle(1) + (if set) dmixscl(4).
    // Plus addche(1) + (if set) extpgmaux1scle(1)+(...4) + extpgmaux2scle(1)+(...4).
    for _ in 0..6 {
        let p = br.read_u32(1)? != 0;
        bits += 1;
        if p {
            let _ = br.read_u32(4)?;
            bits += 4;
        }
    }
    let dmixscle = br.read_u32(1)? != 0;
    bits += 1;
    if dmixscle {
        let _ = br.read_u32(4)?;
        bits += 4;
    }
    let addche = br.read_u32(1)? != 0;
    bits += 1;
    if addche {
        let p1 = br.read_u32(1)? != 0;
        bits += 1;
        if p1 {
            let _ = br.read_u32(4)?;
            bits += 4;
        }
        let p2 = br.read_u32(1)? != 0;
        bits += 1;
        if p2 {
            let _ = br.read_u32(4)?;
            bits += 4;
        }
    }
    Ok(bits)
}

/// Parses the body of `mixdata3e` (speech enhancement processing).
/// Returns the number of bits consumed.
fn parse_mixdata3_block(br: &mut BitReader<'_>) -> Result<u32> {
    let mut bits = 0u32;
    // spchdat(5) + addspchdate(1) + (if set) spchdat1(5) + spchan1att(2) +
    //   addspchdat1e(1) + (if set) spchdat2(5) + spchan2att(3).
    let _ = br.read_u32(5)?;
    bits += 5;
    let addspchdate = br.read_u32(1)? != 0;
    bits += 1;
    if addspchdate {
        let _ = br.read_u32(5)?;
        let _ = br.read_u32(2)?;
        bits += 7;
        let addspchdat1e = br.read_u32(1)? != 0;
        bits += 1;
        if addspchdat1e {
            let _ = br.read_u32(5)?;
            let _ = br.read_u32(3)?;
            bits += 8;
        }
    }
    Ok(bits)
}

/// Decoded informational metadata fields surfaced to the public BSI.
/// Layout mirrors §E.2.3.1.62 ff one-for-one — every field is `None`
/// when the spec's per-acmod / per-audprodie guard kept its codepoint
/// off the wire.
struct InformationalMetadata {
    bsmod: u8,
    dsurexmod: Option<DolbySurroundExMode>,
    dheadphonmod: Option<DolbyHeadphoneMode>,
    dolby_surround_mode: Option<DolbySurroundMode>,
    adconvtyp: Option<AdConverterType>,
    adconvtyp_ch2: Option<AdConverterType>,
    audio_production: Option<AudioProductionInfo>,
    audio_production_ch2: Option<AudioProductionInfo>,
    copyright_info: CopyrightInfo,
}

/// Walk the §E.2.3.1.62 ff informational metadata block. The body is
/// the same structural shape as base AC-3's `bsmod`/`copyrightb`/
/// `origbs`/`audprodie` chain plus a few Annex E additions
/// (`sourcefscod`, `convsync`, `blkid`/`frmsizecod` for AC-3-converted
/// streams).
///
/// Surfaces `dsurexmod` (§E.2.3.1.x, acmod ∈ {6, 7} guard),
/// `dheadphonmod` (acmod == 2 guard), per-channel `adconvtyp` /
/// `adconvtyp_ch2` (inside the `audprodie` / `audprodi2e` chain), and
/// the §5.4.2.13-15 audio-production info (`mixlevel` + `roomtyp`,
/// reused verbatim per §E.2.3.1.x) for the main channel and the Ch2
/// 1+1 dual-mono mirror. `sourcefscod` is still parsed bit-accurately
/// and discarded — it does not drive playback policy. (`convsync` and
/// the AC-3-convert `blkid` / `frmsizecod` tail live OUTSIDE the
/// `if (infomdate)` block per Table E1.2 and are handled by the main
/// parse.)
fn parse_informational_metadata(
    br: &mut BitReader<'_>,
    acmod: u8,
    fscod: u8,
) -> Result<InformationalMetadata> {
    let bsmod = br.read_u32(3)? as u8;
    let copyrightb = br.read_u32(1)? != 0;
    let origbs = br.read_u32(1)? != 0;
    let copyright_info = CopyrightInfo::from_bits(copyrightb, origbs);
    let (dolby_surround_mode, dheadphonmod) = if acmod == 0x2 {
        let dsm_raw = br.read_u32(2)? as u8;
        let dhpm_raw = br.read_u32(2)? as u8;
        (
            Some(DolbySurroundMode::from_code(dsm_raw)),
            Some(DolbyHeadphoneMode::from_code(dhpm_raw)),
        )
    } else {
        (None, None)
    };
    let dsurexmod = if acmod >= 0x6 {
        let dsex_raw = br.read_u32(2)? as u8;
        Some(DolbySurroundExMode::from_code(dsex_raw))
    } else {
        None
    };
    let audprodie = br.read_u32(1)? != 0;
    let (audio_production, adconvtyp) = if audprodie {
        let mixlevel = br.read_u32(5)? as u8;
        let roomtyp_raw = br.read_u32(2)? as u8;
        let adcv_raw = br.read_u32(1)? as u8;
        (
            Some(AudioProductionInfo {
                mixlevel,
                roomtyp: RoomType::from_code(roomtyp_raw),
            }),
            Some(AdConverterType::from_code(adcv_raw)),
        )
    } else {
        (None, None)
    };
    let (audio_production_ch2, adconvtyp_ch2) = if acmod == 0 {
        let audprodi2e = br.read_u32(1)? != 0;
        if audprodi2e {
            let mixlevel2 = br.read_u32(5)? as u8;
            let roomtyp2_raw = br.read_u32(2)? as u8;
            let adcv2_raw = br.read_u32(1)? as u8;
            (
                Some(AudioProductionInfo {
                    mixlevel: mixlevel2,
                    roomtyp: RoomType::from_code(roomtyp2_raw),
                }),
                Some(AdConverterType::from_code(adcv2_raw)),
            )
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    if fscod < 0x3 {
        let _sourcefscod = br.read_u32(1)?;
    }
    Ok(InformationalMetadata {
        bsmod,
        dsurexmod,
        dheadphonmod,
        dolby_surround_mode,
        adconvtyp,
        adconvtyp_ch2,
        audio_production,
        audio_production_ch2,
        copyright_info,
    })
}

