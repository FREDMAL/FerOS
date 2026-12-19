//! Top-level H.264 decoder driver.
//!
//! Holds parameter sets, tracks active SPS/PPS per §7.4.1.2.1, and
//! consumes raw NAL units producing typed events. Does NOT perform
//! reconstruction yet — slice data is passed through as raw bytes for
//! a future layer to interpret.
//!
//! **Parameter-set activation (§7.4.1.2.1)**:
//! * An SPS is "active" once a PPS that references it is itself
//!   activated. At SPS activation, its syntax elements govern decoding
//!   for the coded video sequence.
//! * A PPS is "active" once a coded slice NAL (or slice-data partition
//!   A / end-of-stream context referring to it) references its
//!   `pic_parameter_set_id`.
//!
//! Concretely: when we see a slice NAL, we look up its
//! `pic_parameter_set_id`; that PPS becomes active, and the SPS it
//! references (via `seq_parameter_set_id`) becomes active at the same
//! time. SPS and PPS parse is stateless — the decoder merely indexes
//! them by id.

#![allow(dead_code)]

#[allow(unused_imports)]
use crate::prelude::*;
use crate::bitstream::BitReader;
use crate::nal::{self, AnnexBSplitter, AvccSplitter, NalHeader, NalUnitType};
use crate::non_vcl::{self, AccessUnitDelimiter, PrimaryPicType, SeiMessage};
use crate::pps::{Pps, PpsError};
use crate::slice_header::{SliceHeader, SliceHeaderError};
use crate::sps::{Sps, SpsError};
use crate::sps_extension::{SeqParameterSetExtension, SpsExtensionError};
use crate::subset_sps::{SubsetSps, SubsetSpsError};

#[derive(Debug, thiserror::Error)]
pub enum DecoderError {
    #[error("NAL parse: {0}")]
    Nal(#[from] nal::NalError),
    #[error("SPS parse: {0}")]
    Sps(#[from] SpsError),
    #[error("subset SPS parse: {0}")]
    SubsetSps(#[from] SubsetSpsError),
    #[error("SPS extension parse: {0}")]
    SpsExtension(#[from] SpsExtensionError),
    #[error("PPS parse: {0}")]
    Pps(#[from] PpsError),
    #[error("slice header parse: {0}")]
    SliceHeader(#[from] SliceHeaderError),
    #[error("non-VCL parse: {0}")]
    NonVcl(#[from] non_vcl::NonVclError),
    /// §7.4.1.2.1 — slice references a PPS id we have not stored.
    #[error("slice references unknown PPS id {0}")]
    UnknownPps(u32),
    /// §7.4.1.2.1 — the PPS being activated references an SPS id we have
    /// not stored.
    #[error("active PPS references unknown SPS id {0}")]
    UnknownSps(u32),
    /// §7.4.1.2.1 — a slice NAL arrived before any PPS activation was
    /// possible (no PPS stored at all).
    #[error("slice NAL received before any SPS/PPS activation")]
    NoActiveParameterSets,
    /// §A.2 — Flexible Macroblock Ordering (FMO,
    /// `num_slice_groups_minus1 > 0`) is constrained to the Baseline
    /// (§A.2.1, profile_idc=66) and Extended (§A.2.3, profile_idc=88)
    /// profiles. Every other profile (Main, High, High 10, High 4:2:2,
    /// High 4:4:4, etc.) constrains `num_slice_groups_minus1` to 0
    /// (e.g. §A.2.2: "Picture parameter sets shall have
    /// num_slice_groups_minus1 equal to 0 only."). The §8.2.2
    /// MbToSliceGroupMap derivation IS implemented in `mb_address.rs`,
    /// but the §8.4 reconstruction path walks macroblock addresses in
    /// raster order (slice-group 0 only) — so an FMO PPS with multiple
    /// groups would silently mis-decode. Reject at slice activation
    /// time so we match the common-decoder convention of "FMO is not implemented"
    /// rejection rather than emitting a wrong-pixels frame for streams
    /// the reference decoder refuses.
    #[error("FMO (num_slice_groups_minus1={0} > 0) is not supported in this decoder build")]
    FmoNotSupported(u32),
    /// §7.3.2.9 — a data-partitioned slice combines with a tool shape
    /// this decoder does not model (e.g. separate colour planes).
    #[error("slice data partitioning unsupported shape: {0}")]
    DataPartitionUnsupportedShape(&'static str),
    /// §G.7.4.1.2.1 — a coded slice MVC extension NAL (type 20)
    /// activated a PPS whose referenced `seq_parameter_set_id` has no
    /// subset SPS (NAL 15) stored. Per the activation rule a type-20
    /// slice's PPS must reference a *subset* SPS, not an ordinary one.
    #[error("MVC slice extension PPS references unknown subset SPS id {0}")]
    UnknownSubsetSps(u32),
    /// §G.7.3.2.13 — the coded slice extension NAL (type 20/21) carries
    /// an SVC (`svc_extension_flag == 1`) or 3D-AVC
    /// (`avc_3d_extension_flag == 1`) body. Only the MVC branch
    /// (`slice_header()` + `slice_data()`) is parsed; the Annex F SVC
    /// and Annex J 3D-AVC slice bodies are not modelled yet.
    #[error(
        "coded slice extension body is not MVC (svc_extension_flag/avc_3d_extension_flag set); not supported"
    )]
    SliceExtensionBodyNotMvc,
}

pub type DecoderResult<T> = Result<T, DecoderError>;

/// Events emitted as the decoder consumes NAL units.
///
/// The decoder is a pass-through for everything below the slice header;
/// slice_data parsing is deferred to a future layer.
// Boxing `header`/`sps` would force every consumer to deref through
// `Box<…>` when destructuring `Event::Slice { header, sps, .. }`. The
// enum is public and pattern-matched everywhere, so we accept the size
// asymmetry here rather than break the external API.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Event {
    /// SPS parsed and stored. Payload is `seq_parameter_set_id`.
    SpsStored(u32),
    /// §7.3.2.1.3 — subset SPS (NAL unit type 15) parsed and stored.
    /// Payload is the embedded `seq_parameter_set_id`. Per §7.4.1.2.1
    /// subset SPSs live in their own id space, separate from ordinary
    /// SPSs; retrieve via [`Decoder::subset_sps`].
    SubsetSpsStored(u32),
    /// §7.3.2.1.2 — sequence parameter set extension (NAL unit type 13)
    /// parsed and stored. Payload is the `seq_parameter_set_id` of the
    /// ordinary SPS this extension supplements. Carries the auxiliary
    /// coded picture / alpha-blending parameters; retrieve the parsed
    /// body via [`Decoder::sps_extension`].
    SpsExtensionStored(u32),
    /// PPS parsed and stored. Payload is `pic_parameter_set_id`.
    PpsStored(u32),
    /// §7.3.2.4 — Access Unit Delimiter.
    AccessUnitDelimiter(PrimaryPicType),
    /// §7.3.3 — slice header parsed; slice_data is still raw bytes.
    Slice {
        /// Raw 5-bit `nal_unit_type` value.
        nal_unit_type: u8,
        /// 2-bit `nal_ref_idc` value.
        nal_ref_idc: u8,
        header: SliceHeader,
        /// The full RBSP bytes after the NAL header byte is stripped
        /// and emulation-prevention bytes removed. Together with
        /// `slice_data_cursor` the caller can pick up at the first bit
        /// of slice_data() without re-parsing the slice_header.
        rbsp: Vec<u8>,
        /// `(byte_index, bit_index)` into `rbsp` marking the first bit
        /// of slice_data(). Feeds `crate::slice_data::parse_slice_data`.
        slice_data_cursor: (usize, u8),
        /// §7.4.1.2.1 — the PPS activated by this slice, captured at
        /// slice-header parse time. Snapshotting here avoids a "latest
        /// PPS wins" race when PPSs with the same id are re-transmitted
        /// across an access unit boundary (e.g. JVT CACQP3 repeatedly
        /// re-sends PPS id 0 with a different `chroma_qp_index_offset`).
        /// Consumers should prefer this snapshot over
        /// [`Decoder::active_pps`] when reconstructing the slice.
        pps: Pps,
        /// §7.4.1.2.1 — the SPS referenced by the activated PPS, captured
        /// at slice-header parse time. Mirrors the snapshot rationale for
        /// `pps` above (though SPS re-transmission is rarer in practice).
        sps: Sps,
    },
    /// §7.3.2.9.1 — slice data partition A (`nal_unit_type == 2`):
    /// the §7.3.3 `slice_header()` plus the §7.4.2.9.1 `slice_id`,
    /// followed by the category-2 parts of `slice_data()`. The caller
    /// pairs this with the matching partition-B/C events (same
    /// `slice_id`) and feeds
    /// [`crate::slice_data::parse_slice_data_partitioned`].
    SliceDataPartitionA {
        /// 2-bit `nal_ref_idc` value.
        nal_ref_idc: u8,
        header: SliceHeader,
        /// §7.4.2.9.1 — `slice_id`.
        slice_id: u32,
        /// RBSP after the NAL header byte, emulation bytes removed.
        rbsp: Vec<u8>,
        /// First bit of the category-2 `slice_data()` (just past
        /// `slice_id`).
        slice_data_cursor: (usize, u8),
        pps: Pps,
        sps: Sps,
    },
    /// §7.3.2.9.2 / §7.3.2.9.3 — slice data partition B
    /// (`nal_unit_type == 3`, category-3 residual: intra collective
    /// types + I_PCM samples) or C (`nal_unit_type == 4`, category-4
    /// residual: inter collective types).
    SliceDataPartitionBc {
        /// `true` for partition C (NAL 4), `false` for B (NAL 3).
        is_c: bool,
        /// §7.4.2.9.1 — `slice_id` (pairs with the partition A of the
        /// same slice).
        slice_id: u32,
        /// §7.4.2.9.2 — `redundant_pic_cnt` (0 when the PPS does not
        /// carry the flag).
        redundant_pic_cnt: u32,
        /// RBSP after the NAL header byte, emulation bytes removed.
        rbsp: Vec<u8>,
        /// First bit of the partition's `slice_data()` payload.
        slice_data_cursor: (usize, u8),
    },
    /// §G.7.3.2.13 — coded slice MVC extension (`nal_unit_type == 20`,
    /// `svc_extension_flag == 0`). The `slice_layer_extension_rbsp()`
    /// MVC branch carries the same §7.3.3 `slice_header()` as a
    /// base-view slice, parsed here against the base SPS embedded in the
    /// subset SPS (§7.3.2.1.3) that the activated PPS references (per the
    /// §G.7.4.1.2.1 activation rule). The §G.7.3.1.1 NAL-unit-header MVC
    /// extension fields are surfaced so the caller can route the slice
    /// to the correct view component.
    SliceExtension {
        /// Raw 5-bit `nal_unit_type` value (always 20 here).
        nal_unit_type: u8,
        /// 2-bit `nal_ref_idc` value.
        nal_ref_idc: u8,
        /// §G.7.3.1.1 NAL-unit-header MVC extension (view_id,
        /// temporal_id, anchor_pic_flag, inter_view_flag, …).
        mvc: nal::NalUnitHeaderMvcExtension,
        /// IdrPicFlag derived from `!mvc.non_idr_flag` (§G.7.4.1.1).
        idr_pic_flag: bool,
        header: SliceHeader,
        /// RBSP body after the NAL header byte + 3 MVC extension bytes
        /// are stripped and emulation-prevention bytes removed.
        rbsp: Vec<u8>,
        /// `(byte_index, bit_index)` into `rbsp` marking the first bit
        /// of slice_data().
        slice_data_cursor: (usize, u8),
        /// §7.4.1.2.1 — the PPS activated by this MVC slice.
        pps: Pps,
        /// §G.7.4.1.2.1 — the subset SPS (NAL 15) the activated PPS
        /// references. The view-coding parameters used to parse the
        /// slice header come from its embedded base `sps`.
        subset_sps: SubsetSps,
    },
    /// §7.3.2.3 — parsed SEI messages. May be empty when the SEI RBSP
    /// carries only rbsp_trailing_bits.
    Sei(Vec<SeiMessage>),
    /// §7.3.2.5 — end of sequence.
    EndOfSequence,
    /// §7.3.2.6 — end of stream.
    EndOfStream,
    /// §7.3.2.7 — filler data (the decoder drops the payload).
    FillerData,
    /// NAL types the decoder doesn't process (reserved / extension —
    /// §7.3.1 values 13..=16, 19..=21, 22..=23, and all unspecified
    /// ranges 0 / 24..=31). Caller may inspect the raw NAL bytes
    /// (including the header byte).
    Ignored {
        nal_unit_type: u8,
        nal_bytes: Vec<u8>,
    },
}

/// Top-level H.264 decoder driver. See the module docs for activation
/// rules (§7.4.1.2.1) and scope.
pub struct Decoder {
    /// §7.4.1.2.1 — SPS database indexed by `seq_parameter_set_id`
    /// (0..=31).
    sps_by_id: Vec<Option<Sps>>,
    /// §7.4.1.2.1 — subset SPS database indexed by
    /// `seq_parameter_set_id` (0..=31). A value space separate from
    /// `sps_by_id`: only coded slice extension NAL units (types 20/21)
    /// activate these.
    subset_sps_by_id: Vec<Option<SubsetSps>>,
    /// §7.3.2.1.2 — sequence parameter set extension database indexed by
    /// `seq_parameter_set_id` (0..=31). An SPS extension (NAL 13) shares
    /// the ordinary SPS id space — it supplements the SPS of the same id
    /// with the auxiliary-coded-picture parameters.
    sps_extension_by_id: Vec<Option<SeqParameterSetExtension>>,
    /// §7.4.1.2.1 — PPS database indexed by `pic_parameter_set_id`
    /// (0..=255).
    pps_by_id: Vec<Option<Pps>>,
    /// §7.4.1.2.1 — currently active SPS id, set whenever a slice NAL
    /// activates a PPS whose `seq_parameter_set_id` points at it.
    active_sps_id: Option<u32>,
    /// §7.4.1.2.1 — currently active PPS id, set whenever a slice NAL
    /// references it.
    active_pps_id: Option<u32>,
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            sps_by_id: (0..32).map(|_| None).collect(),
            subset_sps_by_id: (0..32).map(|_| None).collect(),
            sps_extension_by_id: (0..32).map(|_| None).collect(),
            pps_by_id: (0..256).map(|_| None).collect(),
            active_sps_id: None,
            active_pps_id: None,
        }
    }

    /// Process one raw NAL unit — the bytes starting with the NAL header
    /// byte, with *no* Annex B start code prefix and no AVCC length
    /// prefix. Emulation-prevention stripping is handled internally via
    /// [`nal::parse_nal_unit`].
    ///
    /// Returns a single [`Event`] describing what happened.
    pub fn process_nal(&mut self, nal_bytes: &[u8]) -> DecoderResult<Event> {
        // §7.3.1 — parse the 1-byte NAL header; this also strips
        // emulation_prevention_three_byte per §7.4.1.1.
        let nu = nal::parse_nal_unit(nal_bytes)?;
        let rbsp: Vec<u8> = nu.rbsp.into_owned();
        let header = nu.header;

        match header.nal_unit_type {
            // §7.3.2.1 / §7.4.1.2.1 — store SPS.
            NalUnitType::Sps => {
                let sps = Sps::parse(&rbsp)?;
                let id = sps.seq_parameter_set_id;
                // `id <= 31` is validated by Sps::parse; the table slot
                // is therefore always in-bounds.
                self.sps_by_id[id as usize] = Some(sps);
                Ok(Event::SpsStored(id))
            }
            // §7.3.2.1.3 / §7.4.1.2.1 — store subset SPS (separate id
            // space from ordinary SPSs).
            NalUnitType::SubsetSps => {
                let subset = SubsetSps::parse(&rbsp)?;
                let id = subset.sps.seq_parameter_set_id;
                // `id <= 31` is validated inside
                // `Sps::parse_seq_parameter_set_data`; the table slot is
                // therefore always in-bounds.
                self.subset_sps_by_id[id as usize] = Some(subset);
                Ok(Event::SubsetSpsStored(id))
            }
            // §7.3.2.2 / §7.4.1.2.1 — store PPS. The PPS scaling-matrix
            // tail loop length depends on the referenced SPS's
            // `chroma_format_idc` (4:4:4 carries 6 8x8 lists; everything
            // else carries 2 when transform_8x8 is on), so the SPS that
            // the PPS references MUST already be stored before we can
            // parse the PPS correctly. common H.264 decoders enforce this at PPS
            // arrival time and rejects out-of-order
            // PPS-before-SPS deliveries; before this check, our decoder
            // silently accepted such PPSes, slices later activated them,
            // and we emitted frames that common H.264 decoders rejected outright.
            // Caught by the `ffmpeg_oracle_decode` fuzz target on
            // `crash-065436ed…` (round-120 Fuzz CI failure, task #1044):
            // PPS-then-SPS-then-IDR-x5 with sps_id=0 / pps_id=0; ffmpeg
            // refuses the PPS at storage time ("sps_id 0 out of range"
            // referring to the unstored backing SPS), our decoder used
            // to store the PPS using the default 4:2:0 chroma assumption
            // and then decode the IDR slices into 16x16 frames.
            NalUnitType::Pps => {
                // First peek the seq_parameter_set_id so we can verify
                // the referenced SPS exists BEFORE doing the full parse
                // (which would otherwise mis-parse the scaling-matrix
                // tail under a guessed chroma_format_idc).
                let probe = Pps::parse(&rbsp)?;
                let sps_id = probe.seq_parameter_set_id;
                // §G.7.4.2.2 — for an MVC PPS the referenced sequence
                // parameter set is the *MVC* sequence parameter set,
                // i.e. a subset SPS (NAL 15). The two id spaces are
                // separate (§7.4.1.2.1), so resolve the chroma format
                // from the ordinary SPS table first and fall back to the
                // subset SPS table (its embedded base SPS body) when no
                // ordinary SPS carries this id. The scaling-matrix tail
                // length depends only on that chroma_format_idc, which
                // both flavours carry.
                let chroma_format_idc = self
                    .sps_by_id
                    .get(sps_id as usize)
                    .and_then(|s| s.as_ref())
                    .map(|s| s.chroma_format_idc)
                    .or_else(|| {
                        self.subset_sps_by_id
                            .get(sps_id as usize)
                            .and_then(|s| s.as_ref())
                            .map(|s| s.sps.chroma_format_idc)
                    })
                    .ok_or(DecoderError::UnknownSps(sps_id))?;
                let pps = if chroma_format_idc != 1 {
                    Pps::parse_with_chroma_format(&rbsp, chroma_format_idc)?
                } else {
                    probe
                };
                let id = pps.pic_parameter_set_id;
                self.pps_by_id[id as usize] = Some(pps);
                Ok(Event::PpsStored(id))
            }
            // §7.3.2.3 — SEI envelope.
            NalUnitType::Sei => {
                let msgs = non_vcl::parse_sei_rbsp(&rbsp)?;
                Ok(Event::Sei(msgs))
            }
            // §7.3.2.4 — access unit delimiter.
            NalUnitType::AccessUnitDelimiter => {
                let aud = AccessUnitDelimiter::parse(&rbsp)?;
                Ok(Event::AccessUnitDelimiter(aud.primary_pic_type))
            }
            // §7.3.2.5 — end of sequence.
            NalUnitType::EndOfSequence => Ok(Event::EndOfSequence),
            // §7.3.2.6 — end of stream.
            NalUnitType::EndOfStream => Ok(Event::EndOfStream),
            // §7.3.2.7 — filler.
            NalUnitType::FillerData => {
                // Parse just to validate the payload shape; discard the
                // count.
                let _ = non_vcl::parse_filler_data(&rbsp)?;
                Ok(Event::FillerData)
            }
            // §7.3.2.8 — slice of a non-IDR picture.
            // §7.3.2.9 — slice of an IDR picture.
            NalUnitType::SliceNonIdr | NalUnitType::SliceIdr => {
                self.process_slice_nal(&header, &rbsp)
            }
            // §7.3.2.9 — slice data partitions (Extended profile,
            // CAVLC-only). Partition A carries the slice header +
            // slice_id + category-2 slice data; B/C carry the
            // category-3/-4 residual payloads keyed by slice_id.
            NalUnitType::SliceDataPartitionA => self.process_dp_a_nal(&header, &rbsp),
            NalUnitType::SliceDataPartitionB | NalUnitType::SliceDataPartitionC => {
                self.process_dp_bc_nal(&header, &rbsp)
            }
            NalUnitType::SliceAuxiliary => Ok(Event::Ignored {
                nal_unit_type: header.nal_unit_type.as_u8(),
                nal_bytes: nal_bytes.to_vec(),
            }),
            // §7.3.2.13 / §G.7.3.2.13 — coded slice MVC extension
            // (nal_unit_type 20). When the §7.3.1 dispatch parsed an MVC
            // NAL-unit-header extension (`svc_extension_flag == 0`), the
            // `slice_layer_extension_rbsp()` else-branch carries a plain
            // §7.3.3 `slice_header()`, which we parse against the subset
            // SPS the activated PPS references. An SVC
            // (`svc_extension_flag == 1`) body or a missing extension
            // header falls through to `Ignored` — those Annex F slice
            // bodies aren't modelled.
            NalUnitType::SliceExtension => match nu.extension {
                Some(nal::NalUnitHeaderExtension::Mvc(mvc)) => {
                    self.process_mvc_slice_extension_nal(&header, &rbsp, mvc)
                }
                _ => Ok(Event::Ignored {
                    nal_unit_type: header.nal_unit_type.as_u8(),
                    nal_bytes: nal_bytes.to_vec(),
                }),
            },
            // §7.3.2.1.2 / §7.4.1.2.1 — sequence parameter set extension
            // (NAL 13). Parses the auxiliary-coded-picture / alpha-blending
            // parameters and stores them keyed by the supplemented SPS id
            // (the ordinary SPS id space). Auxiliary reconstruction is not
            // wired — per §7.4.2.1.2 it is not required for conformance —
            // but the parameters are now surfaced rather than discarded.
            NalUnitType::SpsExtension => {
                let ext = SeqParameterSetExtension::parse(&rbsp)?;
                let id = ext.seq_parameter_set_id;
                // `id <= 31` validated inside `SeqParameterSetExtension::parse`.
                self.sps_extension_by_id[id as usize] = Some(ext);
                Ok(Event::SpsExtensionStored(id))
            }
            // Prefix NAL (14), depth parameter set (16), reserved
            // (17/18/22/23), slice extension depth (21), and all
            // unspecified values. Pass through as Ignored so the caller
            // can inspect/log.
            NalUnitType::Unspecified(_)
            | NalUnitType::Reserved(_)
            | NalUnitType::PrefixNalUnit
            | NalUnitType::DepthParameterSet
            | NalUnitType::SliceExtensionDepth
            | NalUnitType::UnspecifiedRange(_) => Ok(Event::Ignored {
                nal_unit_type: header.nal_unit_type.as_u8(),
                nal_bytes: nal_bytes.to_vec(),
            }),
        }
    }

    /// §G.7.3.2.13 / §G.7.4.1.2.1 — process a coded slice MVC extension
    /// NAL unit (`nal_unit_type == 20`, `svc_extension_flag == 0`).
    ///
    /// Resolves the activated PPS, then resolves that PPS's
    /// `seq_parameter_set_id` against the **subset SPS** id space (per
    /// §G.7.4.1.2.1: "a subset sequence parameter set RBSP … referred
    /// to by activation of a picture parameter set RBSP … activated by
    /// a coded slice MVC extension NAL unit"). The §7.3.3
    /// `slice_header()` is then parsed against the subset SPS's embedded
    /// base SPS, with `IdrPicFlag = !mvc.non_idr_flag` (§G.7.4.1.1).
    fn process_mvc_slice_extension_nal(
        &mut self,
        header: &NalHeader,
        rbsp: &[u8],
        mvc: nal::NalUnitHeaderMvcExtension,
    ) -> DecoderResult<Event> {
        if self.pps_by_id.iter().all(|p| p.is_none()) {
            return Err(DecoderError::NoActiveParameterSets);
        }
        // Peek pic_parameter_set_id (third ue(v) of the slice header).
        let pps_id = peek_slice_pps_id(rbsp)?;
        let pps = self
            .pps_by_id
            .get(pps_id as usize)
            .and_then(|p| p.as_ref())
            .ok_or(DecoderError::UnknownPps(pps_id))?
            .clone();
        // §A.2 — FMO is not modelled; reject as for base-view slices.
        if pps.num_slice_groups_minus1 > 0 {
            return Err(DecoderError::FmoNotSupported(pps.num_slice_groups_minus1));
        }
        // §G.7.4.1.2.1 — a type-20 slice activates a *subset* SPS
        // (NAL 15), looked up in the separate subset-SPS id space.
        let sps_id = pps.seq_parameter_set_id;
        let subset_sps = self
            .subset_sps_by_id
            .get(sps_id as usize)
            .and_then(|p| p.as_ref())
            .ok_or(DecoderError::UnknownSubsetSps(sps_id))?
            .clone();

        // §G.7.4.1.1 — IdrPicFlag = !non_idr_flag.
        let idr_pic_flag = mvc.non_idr_flag == 0;

        // §7.3.3 — parse the slice header against the subset SPS's base
        // SPS body.
        let (parsed, slice_data_cursor) = SliceHeader::parse_mvc_extension_and_tell(
            rbsp,
            &subset_sps.sps,
            &pps,
            header,
            idr_pic_flag,
        )?;

        Ok(Event::SliceExtension {
            nal_unit_type: header.nal_unit_type.as_u8(),
            nal_ref_idc: header.nal_ref_idc,
            mvc,
            idr_pic_flag,
            header: parsed,
            rbsp: rbsp.to_vec(),
            slice_data_cursor,
            pps,
            subset_sps,
        })
    }

    /// §7.4.1.2.1 — slice NAL: resolve PPS, activate PPS+SPS, then
    /// parse the slice header.
    fn process_slice_nal(&mut self, header: &NalHeader, rbsp: &[u8]) -> DecoderResult<Event> {
        // The spec requires a PPS to be activated *before* slice data
        // can be decoded. If nothing has been stored yet, report a
        // clear setup error.
        if self.pps_by_id.iter().all(|p| p.is_none()) {
            return Err(DecoderError::NoActiveParameterSets);
        }
        // Peek the first ue(v) pair (first_mb_in_slice, slice_type) and
        // the third (pic_parameter_set_id) to find which PPS this slice
        // activates, per §7.3.3.
        let pps_id = peek_slice_pps_id(rbsp)?;
        let pps = self
            .pps_by_id
            .get(pps_id as usize)
            .and_then(|p| p.as_ref())
            .ok_or(DecoderError::UnknownPps(pps_id))?
            .clone();
        // §A.2 — FMO is constrained to Baseline / Extended profiles, and
        // even there our §8.4 reconstruction path doesn't honour the
        // §8.2.2 MbToSliceGroupMap (it walks raster order). Reject
        // Round-453 — FMO (num_slice_groups_minus1 > 0) is decoded: the
        // slice-data walker, the reconstruction walker and the picture
        // stamping follow the §8.2.2 MbToSliceGroupMap.
        let sps_id = pps.seq_parameter_set_id;
        let sps = self
            .sps_by_id
            .get(sps_id as usize)
            .and_then(|p| p.as_ref())
            .ok_or(DecoderError::UnknownSps(sps_id))?
            .clone();

        // §7.3.3 — parse the slice header using the newly-activated SPS
        // and PPS.
        let (parsed, slice_data_cursor) = SliceHeader::parse_and_tell(rbsp, &sps, &pps, header)?;

        // §7.4.1.2.1 — commit activation only after a successful parse
        // so malformed slices can't leave the decoder in a half-activated
        // state.
        self.active_pps_id = Some(pps_id);
        self.active_sps_id = Some(sps_id);

        Ok(Event::Slice {
            nal_unit_type: header.nal_unit_type.as_u8(),
            nal_ref_idc: header.nal_ref_idc,
            header: parsed,
            rbsp: rbsp.to_vec(),
            slice_data_cursor,
            pps,
            sps,
        })
    }

    /// §7.3.2.9.1 — parse a slice data partition A NAL: the ordinary
    /// §7.3.3 slice header (with the same PPS/SPS activation rules as
    /// a coded slice), then `slice_id`. The returned cursor points at
    /// the first bit of the category-2 slice data.
    fn process_dp_a_nal(&mut self, header: &NalHeader, rbsp: &[u8]) -> DecoderResult<Event> {
        if self.pps_by_id.iter().all(|p| p.is_none()) {
            return Err(DecoderError::NoActiveParameterSets);
        }
        let pps_id = peek_slice_pps_id(rbsp)?;
        let pps = self
            .pps_by_id
            .get(pps_id as usize)
            .and_then(|p| p.as_ref())
            .ok_or(DecoderError::UnknownPps(pps_id))?
            .clone();
        let sps_id = pps.seq_parameter_set_id;
        let sps = self
            .sps_by_id
            .get(sps_id as usize)
            .and_then(|p| p.as_ref())
            .ok_or(DecoderError::UnknownSps(sps_id))?
            .clone();
        let (parsed, header_cursor) = SliceHeader::parse_and_tell(rbsp, &sps, &pps, header)?;
        // §7.3.2.9.1 — slice_id ue(v) follows the slice header.
        let (slice_id, slice_data_cursor) = read_ue_at(rbsp, header_cursor)?;
        self.active_pps_id = Some(pps_id);
        self.active_sps_id = Some(sps_id);
        Ok(Event::SliceDataPartitionA {
            nal_ref_idc: header.nal_ref_idc,
            header: parsed,
            slice_id,
            rbsp: rbsp.to_vec(),
            slice_data_cursor,
            pps,
            sps,
        })
    }

    /// §7.3.2.9.2 / §7.3.2.9.3 — parse a slice data partition B / C
    /// NAL prefix: `slice_id`, the conditional `colour_plane_id`
    /// (rejected — separate-colour-plane data partitioning is not
    /// modelled) and `redundant_pic_cnt` (gated on the ACTIVE PPS —
    /// B/C partitions carry no pic_parameter_set_id of their own and
    /// rely on the partition A's activation, §7.4.2.9).
    fn process_dp_bc_nal(&mut self, header: &NalHeader, rbsp: &[u8]) -> DecoderResult<Event> {
        let pps = self
            .active_pps_id
            .and_then(|id| self.pps_by_id.get(id as usize).and_then(|p| p.as_ref()))
            .ok_or(DecoderError::NoActiveParameterSets)?;
        let sps = self
            .active_sps_id
            .and_then(|id| self.sps_by_id.get(id as usize).and_then(|p| p.as_ref()))
            .ok_or(DecoderError::NoActiveParameterSets)?;
        let mut r = BitReader::new(rbsp);
        let slice_id = r
            .ue()
            .map_err(|e| DecoderError::SliceHeader(SliceHeaderError::Bitstream(e)))?;
        if sps.separate_colour_plane_flag {
            // §7.3.2.9.2 — the colour_plane_id u(2) would follow here.
            // Separate-colour-plane data partitioning is not modelled;
            // reject rather than mis-pair partitions across planes.
            return Err(DecoderError::DataPartitionUnsupportedShape(
                "separate_colour_plane_flag with slice data partitioning",
            ));
        }
        let redundant_pic_cnt = if pps.redundant_pic_cnt_present_flag {
            r.ue()
                .map_err(|e| DecoderError::SliceHeader(SliceHeaderError::Bitstream(e)))?
        } else {
            0
        };
        let slice_data_cursor = r.position();
        Ok(Event::SliceDataPartitionBc {
            is_c: header.nal_unit_type == NalUnitType::SliceDataPartitionC,
            slice_id,
            redundant_pic_cnt,
            rbsp: rbsp.to_vec(),
            slice_data_cursor,
        })
    }

    /// §B.1 — consume an Annex B byte stream. Each iteration yields one
    /// [`Event`] per NAL unit (or a [`DecoderError`]). The iterator
    /// borrows the decoder mutably, so events must be consumed before
    /// the next call.
    pub fn process_annex_b<'a>(&'a mut self, stream: &'a [u8]) -> AnnexBEventIter<'a> {
        AnnexBEventIter {
            decoder: self,
            splitter: AnnexBSplitter::new(stream),
        }
    }

    /// AVCC-style length-prefixed framing (MP4 `avc1` / MKV
    /// `V_MPEG4/ISO/AVC`). `nalu_length_size` is
    /// `lengthSizeMinusOne + 1` from the configuration record (1, 2, or
    /// 4).
    pub fn process_avcc<'a>(
        &'a mut self,
        stream: &'a [u8],
        nalu_length_size: u8,
    ) -> DecoderResult<AvccEventIter<'a>> {
        let splitter = AvccSplitter::new(stream, nalu_length_size)?;
        Ok(AvccEventIter {
            decoder: self,
            splitter,
        })
    }

    /// §7.4.1.2.1 — the currently active SPS, or `None` before any
    /// slice has been processed.
    pub fn active_sps(&self) -> Option<&Sps> {
        self.active_sps_id
            .and_then(|id| self.sps_by_id.get(id as usize))
            .and_then(|p| p.as_ref())
    }

    /// §7.4.1.2.1 — the currently active PPS, or `None` before any
    /// slice has been processed.
    pub fn active_pps(&self) -> Option<&Pps> {
        self.active_pps_id
            .and_then(|id| self.pps_by_id.get(id as usize))
            .and_then(|p| p.as_ref())
    }

    /// Look up a stored SPS by `seq_parameter_set_id`.
    pub fn sps(&self, id: u32) -> Option<&Sps> {
        self.sps_by_id.get(id as usize).and_then(|p| p.as_ref())
    }

    /// Look up a stored subset SPS (§7.3.2.1.3) by its embedded
    /// `seq_parameter_set_id`. Per §7.4.1.2.1 this id space is separate
    /// from [`Decoder::sps`].
    pub fn subset_sps(&self, id: u32) -> Option<&SubsetSps> {
        self.subset_sps_by_id
            .get(id as usize)
            .and_then(|p| p.as_ref())
    }

    /// Look up a stored sequence parameter set extension (§7.3.2.1.2) by
    /// the `seq_parameter_set_id` of the ordinary SPS it supplements.
    pub fn sps_extension(&self, id: u32) -> Option<&SeqParameterSetExtension> {
        self.sps_extension_by_id
            .get(id as usize)
            .and_then(|p| p.as_ref())
    }

    /// Look up a stored PPS by `pic_parameter_set_id`.
    pub fn pps(&self, id: u32) -> Option<&Pps> {
        self.pps_by_id.get(id as usize).and_then(|p| p.as_ref())
    }

    /// Currently active SPS id, if a slice has been processed.
    pub fn active_sps_id(&self) -> Option<u32> {
        self.active_sps_id
    }

    /// Currently active PPS id, if a slice has been processed.
    pub fn active_pps_id(&self) -> Option<u32> {
        self.active_pps_id
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Read one `ue(v)` at a `(byte, bit)` cursor into `rbsp`, returning
/// the value and the advanced cursor (byte index relative to the full
/// `rbsp`).
fn read_ue_at(rbsp: &[u8], cursor: (usize, u8)) -> DecoderResult<(u32, (usize, u8))> {
    let (byte, bit) = cursor;
    let tail = rbsp
        .get(byte..)
        .ok_or(DecoderError::SliceHeader(SliceHeaderError::Bitstream(
            crate::bitstream::BitError::Eof,
        )))?;
    let mut r = BitReader::new(tail);
    if bit > 0 {
        r.u(u32::from(bit))
            .map_err(|e| DecoderError::SliceHeader(SliceHeaderError::Bitstream(e)))?;
    }
    let v = r
        .ue()
        .map_err(|e| DecoderError::SliceHeader(SliceHeaderError::Bitstream(e)))?;
    let (b2, bit2) = r.position();
    Ok((v, (byte + b2, bit2)))
}

/// §7.3.3 — peek the `pic_parameter_set_id` from the front of a slice
/// RBSP without owning a `BitReader` past the call. Slice headers start
/// with `ue(v) first_mb_in_slice`, `ue(v) slice_type`, `ue(v)
/// pic_parameter_set_id`, so we just skip the first two ue(v) codes
/// and decode the third.
fn peek_slice_pps_id(rbsp: &[u8]) -> Result<u32, SliceHeaderError> {
    use crate::bitstream::BitReader;
    let mut r = BitReader::new(rbsp);
    let _first_mb = r.ue()?;
    let _slice_type = r.ue()?;
    let pps_id = r.ue()?;
    if pps_id > 255 {
        return Err(SliceHeaderError::PpsIdOutOfRange(pps_id));
    }
    Ok(pps_id)
}

/// Iterator over Annex B NAL events, yielded one per NAL unit.
pub struct AnnexBEventIter<'a> {
    decoder: &'a mut Decoder,
    splitter: AnnexBSplitter<'a>,
}

impl<'a> Iterator for AnnexBEventIter<'a> {
    type Item = DecoderResult<Event>;

    fn next(&mut self) -> Option<Self::Item> {
        let nal = self.splitter.next()?;
        Some(self.decoder.process_nal(nal))
    }
}

/// Iterator over AVCC-framed NAL events.
pub struct AvccEventIter<'a> {
    decoder: &'a mut Decoder,
    splitter: AvccSplitter<'a>,
}

impl<'a> Iterator for AvccEventIter<'a> {
    type Item = DecoderResult<Event>;

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.splitter.next()?;
        let nal = match item {
            Ok(b) => b,
            Err(e) => return Some(Err(DecoderError::Nal(e))),
        };
        Some(self.decoder.process_nal(nal))
    }
}

