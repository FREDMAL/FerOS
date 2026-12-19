//! Custom Channel Map (Table E2.5 — `chanmap` field) decoder.
//!
//! The 16-bit `chanmap` field is emitted on dependent substreams when
//! `chanmape == 1` (§E.2.3.1.7-8). It assigns each coded channel of
//! the dep substream to a fixed channel location drawn from a 16-slot
//! reference grid (Table E2.5). The MSB of the field is bit 0
//! ("Left") and the LSB is bit 15 ("LFE").
//!
//! Per spec (§E.2.3.1.8):
//!
//! > Bit 0, which indicates the presence of the left channel, is
//! > stored in the most significant bit of the chanmap field. For
//! > each channel present in the dependent substream, the
//! > corresponding location bit in the chanmap is set to '1'. The
//! > order of the coded channels in the dependent substream is the
//! > same as the order of the enabled location bits in the chanmap.
//! > […] When the enabled location bit in the chanmap field refers
//! > to a pair of channels, this defines the channel location of two
//! > adjacent channels in the dependent substream.
//!
//! The pair-bits (Table E2.5 entries that expand to **two** adjacent
//! channels) are bits 5, 6, 9, 10, 11, and 13.
//!
//! The spec constraint "the number of channel locations indicated by
//! the chanmap field must equal the total number of coded channels
//! present in the dependent substream, as indicated by the acmod and
//! lfeon bit stream parameters" is enforced by
//! [`expand_chanmap_locations`] returning [`ChanmapError::CountMismatch`]
//! when the expanded count does not match `dep_nchans`.
//!
//! This module is consumed by [`crate::eac3::decoder`] when splicing a
//! dependent substream's PCM into the independent substream's program.

#[allow(unused_imports)]
use crate::prelude::*;
/// One physical channel-location slot per Table E2.5.
///
/// The numeric value is the bit index in the 16-bit `chanmap` field
/// (NOT the bit weight); pair-bits expand to two distinct enum
/// variants in the order specified by the spec text ("first coded
/// channel is the Left Surround channel, the second coded channel
/// is the Right Surround channel"). For pair bit 6 ("Lrs/Rrs pair")
/// this yields [`ChannelLocation::LeftRearSurround`] then
/// [`ChannelLocation::RightRearSurround`]; for bit 9 ("Lsd/Rsd
/// pair") this yields [`ChannelLocation::LeftSurroundDirect`] then
/// [`ChannelLocation::RightSurroundDirect`]; etc.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelLocation {
    /// Bit 0 — Left.
    Left,
    /// Bit 1 — Center.
    Center,
    /// Bit 2 — Right.
    Right,
    /// Bit 3 — Left Surround.
    LeftSurround,
    /// Bit 4 — Right Surround.
    RightSurround,
    /// Bit 5 (pair) — left half of Lc/Rc.
    LeftCenter,
    /// Bit 5 (pair) — right half of Lc/Rc.
    RightCenter,
    /// Bit 6 (pair) — left half of Lrs/Rrs (left rear surround).
    LeftRearSurround,
    /// Bit 6 (pair) — right half of Lrs/Rrs (right rear surround).
    RightRearSurround,
    /// Bit 7 — Cs (center surround).
    CenterSurround,
    /// Bit 8 — Ts (top surround).
    TopSurround,
    /// Bit 9 (pair) — left half of Lsd/Rsd (left surround direct).
    LeftSurroundDirect,
    /// Bit 9 (pair) — right half of Lsd/Rsd (right surround direct).
    RightSurroundDirect,
    /// Bit 10 (pair) — left half of Lw/Rw.
    LeftWide,
    /// Bit 10 (pair) — right half of Lw/Rw.
    RightWide,
    /// Bit 11 (pair) — left half of Vhl/Vhr (vertical-height left).
    VerticalHeightLeft,
    /// Bit 11 (pair) — right half of Vhl/Vhr.
    VerticalHeightRight,
    /// Bit 12 — Vhc (vertical-height center).
    VerticalHeightCenter,
    /// Bit 13 (pair) — left half of Lts/Rts (top surround left).
    TopSurroundLeft,
    /// Bit 13 (pair) — right half of Lts/Rts.
    TopSurroundRight,
    /// Bit 14 — LFE2 (second low-frequency effect).
    Lfe2,
    /// Bit 15 — LFE.
    Lfe,
}

impl ChannelLocation {
    /// Every [`ChannelLocation`] variant, in Table E2.5 bit order
    /// (bit 0 → bit 15) with each pair-bit expanded to its two halves
    /// in the spec's documented left-then-right order. Lets a consumer
    /// iterate the full reference grid without re-deriving the variant
    /// list (e.g. building a lookup from a physical speaker position
    /// back to its [`ChannelLocation`]).
    pub const ALL: [ChannelLocation; 22] = [
        ChannelLocation::Left,
        ChannelLocation::Center,
        ChannelLocation::Right,
        ChannelLocation::LeftSurround,
        ChannelLocation::RightSurround,
        ChannelLocation::LeftCenter,
        ChannelLocation::RightCenter,
        ChannelLocation::LeftRearSurround,
        ChannelLocation::RightRearSurround,
        ChannelLocation::CenterSurround,
        ChannelLocation::TopSurround,
        ChannelLocation::LeftSurroundDirect,
        ChannelLocation::RightSurroundDirect,
        ChannelLocation::LeftWide,
        ChannelLocation::RightWide,
        ChannelLocation::VerticalHeightLeft,
        ChannelLocation::VerticalHeightRight,
        ChannelLocation::VerticalHeightCenter,
        ChannelLocation::TopSurroundLeft,
        ChannelLocation::TopSurroundRight,
        ChannelLocation::Lfe2,
        ChannelLocation::Lfe,
    ];

    /// The Table E2.5 location bit (`0..=15`) this variant was decoded
    /// from. Each of the six pair-bits (5, 6, 9, 10, 11, 13) maps both
    /// of its expanded halves to the same shared bit — e.g. both
    /// [`Self::LeftRearSurround`] and [`Self::RightRearSurround`] return
    /// `6` (the "Lrs/Rrs pair" row). This is the inverse of the
    /// [`expand_chanmap_locations`] decode: a consumer that wants to
    /// re-emit a `chanmap` field can OR together
    /// `1 << (15 - loc.table_e2_5_bit())` over the location list.
    pub fn table_e2_5_bit(self) -> u8 {
        match self {
            ChannelLocation::Left => 0,
            ChannelLocation::Center => 1,
            ChannelLocation::Right => 2,
            ChannelLocation::LeftSurround => 3,
            ChannelLocation::RightSurround => 4,
            ChannelLocation::LeftCenter | ChannelLocation::RightCenter => 5,
            ChannelLocation::LeftRearSurround | ChannelLocation::RightRearSurround => 6,
            ChannelLocation::CenterSurround => 7,
            ChannelLocation::TopSurround => 8,
            ChannelLocation::LeftSurroundDirect | ChannelLocation::RightSurroundDirect => 9,
            ChannelLocation::LeftWide | ChannelLocation::RightWide => 10,
            ChannelLocation::VerticalHeightLeft | ChannelLocation::VerticalHeightRight => 11,
            ChannelLocation::VerticalHeightCenter => 12,
            ChannelLocation::TopSurroundLeft | ChannelLocation::TopSurroundRight => 13,
            ChannelLocation::Lfe2 => 14,
            ChannelLocation::Lfe => 15,
        }
    }

    /// The 16-bit `chanmap` field weight for this location's Table E2.5
    /// bit — `1 << (15 - table_e2_5_bit())`. Bit 0 (Left) lives in the
    /// MSB per §E.2.3.1.8, so the weight of bit 0 is `0x8000` and the
    /// weight of bit 15 (LFE) is `0x0001`. Both halves of a pair-bit
    /// share the same weight (the single set bit that expanded to two
    /// channels).
    pub fn chanmap_weight(self) -> u16 {
        1u16 << (15 - self.table_e2_5_bit())
    }

    /// `true` when this location is one half of a Table E2.5 pair-bit
    /// (bits 5, 6, 9, 10, 11, 13 — `Lc/Rc`, `Lrs/Rrs`, `Lsd/Rsd`,
    /// `Lw/Rw`, `Vhl/Vhr`, `Lts/Rts`). A single set pair-bit decodes to
    /// two adjacent coded channels per §E.2.3.1.8, so a consumer that
    /// re-emits a `chanmap` must set the shared bit exactly once for the
    /// two halves rather than once each.
    pub fn is_pair_half(self) -> bool {
        matches!(
            self,
            ChannelLocation::LeftCenter
                | ChannelLocation::RightCenter
                | ChannelLocation::LeftRearSurround
                | ChannelLocation::RightRearSurround
                | ChannelLocation::LeftSurroundDirect
                | ChannelLocation::RightSurroundDirect
                | ChannelLocation::LeftWide
                | ChannelLocation::RightWide
                | ChannelLocation::VerticalHeightLeft
                | ChannelLocation::VerticalHeightRight
                | ChannelLocation::TopSurroundLeft
                | ChannelLocation::TopSurroundRight
        )
    }

    /// The companion half of a Table E2.5 pair-bit location, or `None`
    /// for a single-channel location. For [`Self::LeftRearSurround`]
    /// this returns [`Self::RightRearSurround`] and vice-versa — letting
    /// a consumer pair up the two adjacent coded channels a single set
    /// pair-bit expanded to.
    pub fn pair_companion(self) -> Option<ChannelLocation> {
        Some(match self {
            ChannelLocation::LeftCenter => ChannelLocation::RightCenter,
            ChannelLocation::RightCenter => ChannelLocation::LeftCenter,
            ChannelLocation::LeftRearSurround => ChannelLocation::RightRearSurround,
            ChannelLocation::RightRearSurround => ChannelLocation::LeftRearSurround,
            ChannelLocation::LeftSurroundDirect => ChannelLocation::RightSurroundDirect,
            ChannelLocation::RightSurroundDirect => ChannelLocation::LeftSurroundDirect,
            ChannelLocation::LeftWide => ChannelLocation::RightWide,
            ChannelLocation::RightWide => ChannelLocation::LeftWide,
            ChannelLocation::VerticalHeightLeft => ChannelLocation::VerticalHeightRight,
            ChannelLocation::VerticalHeightRight => ChannelLocation::VerticalHeightLeft,
            ChannelLocation::TopSurroundLeft => ChannelLocation::TopSurroundRight,
            ChannelLocation::TopSurroundRight => ChannelLocation::TopSurroundLeft,
            _ => return None,
        })
    }

    /// `true` for the two low-frequency-effects locations — `LFE`
    /// (Table E2.5 bit 15) and `LFE2` (bit 14). Lets a §7.8 downmix
    /// router or a WAVE-mask reorderer route the band-limited LFE feed
    /// to the dedicated `LOW_FREQUENCY` speaker slot without re-walking
    /// the location list.
    pub fn is_lfe(self) -> bool {
        matches!(self, ChannelLocation::Lfe | ChannelLocation::Lfe2)
    }

    /// `true` for the height-plane locations — the `Vhl/Vhr` pair
    /// (bit 11), `Vhc` (bit 12), and the `Lts/Rts` top-surround pair
    /// (bit 13), plus the single `Ts` top-surround (bit 8). These are
    /// the Table E2.5 rows that sit above the listener plane per
    /// SMPTE 428-3, distinguishing them from the ear-level surround
    /// rows for an immersive-capable renderer.
    pub fn is_height(self) -> bool {
        matches!(
            self,
            ChannelLocation::TopSurround
                | ChannelLocation::VerticalHeightLeft
                | ChannelLocation::VerticalHeightRight
                | ChannelLocation::VerticalHeightCenter
                | ChannelLocation::TopSurroundLeft
                | ChannelLocation::TopSurroundRight
        )
    }

    /// `true` for the ear-level surround locations — the base `Ls/Rs`
    /// pair (bits 3, 4), the `Cs` center-surround (bit 7), the
    /// `Lrs/Rrs` rear-surround pair (bit 6), and the `Lsd/Rsd`
    /// surround-direct pair (bit 9). Excludes the height-plane surround
    /// rows (see [`Self::is_height`]) and the front / wide rows.
    pub fn is_surround(self) -> bool {
        matches!(
            self,
            ChannelLocation::LeftSurround
                | ChannelLocation::RightSurround
                | ChannelLocation::CenterSurround
                | ChannelLocation::LeftRearSurround
                | ChannelLocation::RightRearSurround
                | ChannelLocation::LeftSurroundDirect
                | ChannelLocation::RightSurroundDirect
        )
    }
}

/// Errors raised by the chanmap decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChanmapError {
    /// The expanded chanmap location count does not match the dep
    /// substream's coded channel count. Per §E.2.3.1.8 this is a
    /// bit-stream violation.
    CountMismatch {
        expanded: u8,
        dep_nchans: u8,
        chanmap: u16,
    },
}

impl core::fmt::Display for ChanmapError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ChanmapError::CountMismatch {
                expanded,
                dep_nchans,
                chanmap,
            } => write!(
                f,
                "eac3 chanmap: expanded {} locations but dep substream codes {} channels (chanmap=0x{:04X})",
                expanded, dep_nchans, chanmap
            ),
        }
    }
}

impl core::error::Error for ChanmapError {}

/// Expand the 16-bit `chanmap` field into the ordered list of channel
/// locations carried by the dep substream.
///
/// `dep_nchans` is the dependent substream's total coded channel
/// count (`acmod_nfchans(acmod) + lfeon as u8`); the function checks
/// the spec invariant that the expanded count equals `dep_nchans`.
///
/// Iteration order is bit 0 (Left) → bit 15 (LFE), i.e. MSB→LSB of
/// the `chanmap` field. Pair-bits produce two consecutive entries in
/// the order documented on each variant.
pub fn expand_chanmap_locations(
    chanmap: u16,
    dep_nchans: u8,
) -> Result<Vec<ChannelLocation>, ChanmapError> {
    let mut out: Vec<ChannelLocation> = Vec::with_capacity(16);
    // Iterate bit indices 0..16. Bit 0 sits in the MSB of the 16-bit
    // field, so it has weight `1 << 15`.
    for bit in 0u8..16 {
        let mask = 1u16 << (15 - bit);
        if chanmap & mask == 0 {
            continue;
        }
        let push_results: &[ChannelLocation] = match bit {
            0 => &[ChannelLocation::Left],
            1 => &[ChannelLocation::Center],
            2 => &[ChannelLocation::Right],
            3 => &[ChannelLocation::LeftSurround],
            4 => &[ChannelLocation::RightSurround],
            5 => &[ChannelLocation::LeftCenter, ChannelLocation::RightCenter],
            6 => &[
                ChannelLocation::LeftRearSurround,
                ChannelLocation::RightRearSurround,
            ],
            7 => &[ChannelLocation::CenterSurround],
            8 => &[ChannelLocation::TopSurround],
            9 => &[
                ChannelLocation::LeftSurroundDirect,
                ChannelLocation::RightSurroundDirect,
            ],
            10 => &[ChannelLocation::LeftWide, ChannelLocation::RightWide],
            11 => &[
                ChannelLocation::VerticalHeightLeft,
                ChannelLocation::VerticalHeightRight,
            ],
            12 => &[ChannelLocation::VerticalHeightCenter],
            13 => &[
                ChannelLocation::TopSurroundLeft,
                ChannelLocation::TopSurroundRight,
            ],
            14 => &[ChannelLocation::Lfe2],
            15 => &[ChannelLocation::Lfe],
            _ => unreachable!(),
        };
        for &loc in push_results {
            // At most 16 distinct entries (pair-bits use 2 slots each;
            // total expanded count cannot exceed 16 since the spec
            // limits dep-substream coded channels to A/52's maximum).
            out.push(loc);
        }
    }

    let expanded = out.len() as u8;
    if expanded != dep_nchans {
        return Err(ChanmapError::CountMismatch {
            expanded,
            dep_nchans,
            chanmap,
        });
    }
    Ok(out)
}

