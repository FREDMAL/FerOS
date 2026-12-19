//! §7.3.1 + §7.4.1 + §B.1 — NAL unit parsing and byte-stream framing.
//!
//! H.264 wraps every syntactic structure (parameter sets, slices,
//! SEI, …) in a *NAL unit* — a 1-byte header plus an RBSP body. This
//! module provides:
//!
//! * `split_annex_b` — Annex B byte-stream splitter (looks for the
//!   `0x000001` / `0x00000001` start code prefix).
//! * `split_avcc` — length-prefixed AVCC framing (used inside
//!   `avcC` boxes / MKV `V_MPEG4/ISO/AVC` track private data).
//! * [`parse_nal_unit`] — parse the 1-byte NAL header (§7.4.1) and
//!   strip the `emulation_prevention_three_byte`s (§7.4.1.1) to expose
//!   the RBSP payload.
//!
//! The splitters yield raw NAL bytes — the leading byte is still the
//! NAL header. Pass that slice to [`parse_nal_unit`] to get a typed
//! [`NalHeader`] plus a `Cow<[u8]>` RBSP. The Cow is borrowed when no
//! emulation prevention bytes were present (the common case), and
//! owned `Vec<u8>` when at least one had to be stripped.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::padrao::borrow::Cow;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NalError {
    #[error("NAL unit is empty (no header byte)")]
    EmptyNal,
    #[error("forbidden_zero_bit is not 0 (got {0})")]
    ForbiddenZeroBitNotZero(u8),
    #[error("AVCC length prefix is truncated")]
    TruncatedAvccLength,
    #[error("AVCC NAL payload is shorter than the declared length")]
    TruncatedAvccPayload,
    #[error("AVCC nalu_length_size must be 1, 2, or 4 (got {0})")]
    InvalidAvccLengthSize(u8),
    #[error("NAL extension header is truncated (need {need} bytes after type {nut}, got {got})")]
    TruncatedExtensionHeader { nut: u8, need: usize, got: usize },
}

/// Per §7.4.1 + Table 7-1. The variants cover every value in the spec
/// table; the `Reserved`/`Unspecified` variants carry the raw 5-bit
/// type so callers can still log/log-and-skip what they got.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum NalUnitType {
    /// 0 — Unspecified.
    Unspecified(u8),
    /// 1 — Coded slice of a non-IDR picture (`slice_layer_without_partitioning_rbsp`).
    SliceNonIdr,
    /// 2 — Coded slice data partition A.
    SliceDataPartitionA,
    /// 3 — Coded slice data partition B.
    SliceDataPartitionB,
    /// 4 — Coded slice data partition C.
    SliceDataPartitionC,
    /// 5 — Coded slice of an IDR picture.
    SliceIdr,
    /// 6 — Supplemental enhancement information (`sei_rbsp`).
    Sei,
    /// 7 — Sequence parameter set (`seq_parameter_set_rbsp`).
    Sps,
    /// 8 — Picture parameter set (`pic_parameter_set_rbsp`).
    Pps,
    /// 9 — Access unit delimiter (`access_unit_delimiter_rbsp`).
    AccessUnitDelimiter,
    /// 10 — End of sequence (`end_of_seq_rbsp`).
    EndOfSequence,
    /// 11 — End of stream (`end_of_stream_rbsp`).
    EndOfStream,
    /// 12 — Filler data (`filler_data_rbsp`).
    FillerData,
    /// 13 — Sequence parameter set extension.
    SpsExtension,
    /// 14 — Prefix NAL unit (Annex F SVC / G MVC).
    PrefixNalUnit,
    /// 15 — Subset sequence parameter set.
    SubsetSps,
    /// 16 — Depth parameter set (Annex H/I).
    DepthParameterSet,
    /// 17..18, 22..23 — reserved values.
    Reserved(u8),
    /// 19 — Coded slice of an auxiliary coded picture without partitioning.
    SliceAuxiliary,
    /// 20 — Coded slice extension (Annex F SVC / G MVC).
    SliceExtension,
    /// 21 — Coded slice extension for a depth view component or a 3D-AVC texture view.
    SliceExtensionDepth,
    /// 24..31 — Unspecified.
    UnspecifiedRange(u8),
}

impl NalUnitType {
    pub fn from_u8(v: u8) -> Self {
        match v & 0x1F {
            0 => NalUnitType::Unspecified(0),
            1 => NalUnitType::SliceNonIdr,
            2 => NalUnitType::SliceDataPartitionA,
            3 => NalUnitType::SliceDataPartitionB,
            4 => NalUnitType::SliceDataPartitionC,
            5 => NalUnitType::SliceIdr,
            6 => NalUnitType::Sei,
            7 => NalUnitType::Sps,
            8 => NalUnitType::Pps,
            9 => NalUnitType::AccessUnitDelimiter,
            10 => NalUnitType::EndOfSequence,
            11 => NalUnitType::EndOfStream,
            12 => NalUnitType::FillerData,
            13 => NalUnitType::SpsExtension,
            14 => NalUnitType::PrefixNalUnit,
            15 => NalUnitType::SubsetSps,
            16 => NalUnitType::DepthParameterSet,
            17 | 18 | 22 | 23 => NalUnitType::Reserved(v & 0x1F),
            19 => NalUnitType::SliceAuxiliary,
            20 => NalUnitType::SliceExtension,
            21 => NalUnitType::SliceExtensionDepth,
            24..=31 => NalUnitType::UnspecifiedRange(v & 0x1F),
            _ => unreachable!(),
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            NalUnitType::Unspecified(v) => v,
            NalUnitType::SliceNonIdr => 1,
            NalUnitType::SliceDataPartitionA => 2,
            NalUnitType::SliceDataPartitionB => 3,
            NalUnitType::SliceDataPartitionC => 4,
            NalUnitType::SliceIdr => 5,
            NalUnitType::Sei => 6,
            NalUnitType::Sps => 7,
            NalUnitType::Pps => 8,
            NalUnitType::AccessUnitDelimiter => 9,
            NalUnitType::EndOfSequence => 10,
            NalUnitType::EndOfStream => 11,
            NalUnitType::FillerData => 12,
            NalUnitType::SpsExtension => 13,
            NalUnitType::PrefixNalUnit => 14,
            NalUnitType::SubsetSps => 15,
            NalUnitType::DepthParameterSet => 16,
            NalUnitType::Reserved(v) => v,
            NalUnitType::SliceAuxiliary => 19,
            NalUnitType::SliceExtension => 20,
            NalUnitType::SliceExtensionDepth => 21,
            NalUnitType::UnspecifiedRange(v) => v,
        }
    }

    /// VCL NAL unit per Annex A column of Table 7-1.
    pub fn is_vcl(self) -> bool {
        matches!(
            self,
            NalUnitType::SliceNonIdr
                | NalUnitType::SliceDataPartitionA
                | NalUnitType::SliceDataPartitionB
                | NalUnitType::SliceDataPartitionC
                | NalUnitType::SliceIdr
        )
    }

    /// IDR picture flag (eq. 7-1: `IdrPicFlag = (nal_unit_type == 5) ? 1 : 0`).
    pub fn is_idr(self) -> bool {
        matches!(self, NalUnitType::SliceIdr)
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct NalHeader {
    pub forbidden_zero_bit: u8,
    pub nal_ref_idc: u8,
    pub nal_unit_type: NalUnitType,
}

/// §G.7.3.1.1 — MVC NAL unit header extension.
///
/// Three bytes laid out (MSB-first inside each byte) as:
///
/// * `svc_extension_flag` (u(1)) — leading bit of byte 1, equal to 0
///   when the trailing 23 bits encode the MVC extension; conceptually
///   belongs to the §7.3.1 dispatch but is stored here so the raw
///   three-byte slice round-trips.
/// * `non_idr_flag` u(1)
/// * `priority_id`  u(6)
/// * `view_id`      u(10)
/// * `temporal_id`  u(3)
/// * `anchor_pic_flag`   u(1)
/// * `inter_view_flag`   u(1)
/// * `reserved_one_bit`  u(1)
///
/// The MVC view-id field is 10 bits per §G.7.4.1.1, so the parsed
/// struct widens it to `u16`.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct NalUnitHeaderMvcExtension {
    /// `non_idr_flag` — 0 ⇒ this NAL belongs to an IDR view component.
    pub non_idr_flag: u8,
    /// `priority_id` — bitstream extraction priority (0 = highest).
    pub priority_id: u8,
    /// `view_id` — distinguishes view components in an MVC bitstream.
    pub view_id: u16,
    /// `temporal_id` — temporal layer identifier (0 = base layer).
    pub temporal_id: u8,
    /// `anchor_pic_flag` — 1 ⇒ part of an anchor access unit.
    pub anchor_pic_flag: u8,
    /// `inter_view_flag` — 1 ⇒ may be used for inter-view prediction.
    pub inter_view_flag: u8,
    /// `reserved_one_bit` — fixed to 1 by §G.7.4.1.1.
    pub reserved_one_bit: u8,
}

/// §F.7.3.1.1 — SVC NAL unit header extension. Three bytes total
/// (one of which is the leading `svc_extension_flag = 1`).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct NalUnitHeaderSvcExtension {
    /// `idr_flag` — 1 ⇒ IDR layer representation.
    pub idr_flag: u8,
    /// `priority_id` u(6).
    pub priority_id: u8,
    /// `no_inter_layer_pred_flag` u(1).
    pub no_inter_layer_pred_flag: u8,
    /// `dependency_id` u(3).
    pub dependency_id: u8,
    /// `quality_id` u(4).
    pub quality_id: u8,
    /// `temporal_id` u(3).
    pub temporal_id: u8,
    /// `use_ref_base_pic_flag` u(1).
    pub use_ref_base_pic_flag: u8,
    /// `discardable_flag` u(1).
    pub discardable_flag: u8,
    /// `output_flag` u(1).
    pub output_flag: u8,
    /// `reserved_three_2bits` u(2) — fixed to 3 by §F.7.4.1.1.
    pub reserved_three_2bits: u8,
}

/// §I.7.3.1.1 — 3D-AVC NAL unit header extension. Two bytes total
/// (one of which is the leading `avc_3d_extension_flag = 1`).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct NalUnitHeader3dAvcExtension {
    /// `view_idx` u(8).
    pub view_idx: u8,
    /// `depth_flag` u(1).
    pub depth_flag: u8,
    /// `non_idr_flag` u(1).
    pub non_idr_flag: u8,
    /// `temporal_id` u(3).
    pub temporal_id: u8,
    /// `anchor_pic_flag` u(1).
    pub anchor_pic_flag: u8,
    /// `inter_view_flag` u(1).
    pub inter_view_flag: u8,
}

/// Discriminated extension header for §7.3.1 `nal_unit_type ∈ {14, 20, 21}`.
///
/// Per §7.3.1: for type 14 or 20, the next bit is `svc_extension_flag`
/// — 1 ⇒ SVC (Annex F), 0 ⇒ MVC (Annex G). For type 21 the same bit
/// is renamed `avc_3d_extension_flag` — 1 ⇒ 3D-AVC (Annex I), 0 ⇒ MVC.
/// The MVC/SVC branches consume 3 extension bytes; the 3D-AVC branch
/// consumes 2.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum NalUnitHeaderExtension {
    Mvc(NalUnitHeaderMvcExtension),
    Svc(NalUnitHeaderSvcExtension),
    Avc3d(NalUnitHeader3dAvcExtension),
}

#[derive(Debug, Clone)]
pub struct NalUnit<'a> {
    pub header: NalHeader,
    /// Parsed §G/F/I.7.3.1.1 extension header for NAL types 14/20/21,
    /// `None` for all other types. The extension bytes are stripped
    /// from `rbsp` — only the post-extension RBSP body is returned.
    pub extension: Option<NalUnitHeaderExtension>,
    pub rbsp: Cow<'a, [u8]>,
}

/// Parse §7.3.1 `nal_unit()` from the raw NAL bytes (no start code, no
/// length prefix — just the NAL header byte followed by the encoded
/// payload). Strips emulation prevention bytes per §7.4.1.1.
///
/// For extension NAL types (14/20/21) the §7.3.1 dispatch reads the
/// `svc_extension_flag` / `avc_3d_extension_flag` bit and then either
/// 3 bytes (SVC §F.7.3.1.1 or MVC §G.7.3.1.1) or 2 bytes (3D-AVC
/// §I.7.3.1.1) of extension header. Per §7.3.1 the emulation-prevention
/// scan starts AFTER `nalUnitHeaderBytes`, so the extension bytes are
/// not subject to it. The returned `rbsp` field excludes the extension
/// bytes, and the parsed structure is exposed via [`NalUnit::extension`].
pub fn parse_nal_unit(payload: &[u8]) -> Result<NalUnit<'_>, NalError> {
    if payload.is_empty() {
        return Err(NalError::EmptyNal);
    }
    let header_byte = payload[0];
    let forbidden_zero_bit = (header_byte >> 7) & 1;
    if forbidden_zero_bit != 0 {
        return Err(NalError::ForbiddenZeroBitNotZero(forbidden_zero_bit));
    }
    let header = NalHeader {
        forbidden_zero_bit,
        nal_ref_idc: (header_byte >> 5) & 3,
        nal_unit_type: NalUnitType::from_u8(header_byte),
    };
    let raw_after_header = &payload[1..];
    let (extension, ext_bytes) = match header.nal_unit_type {
        NalUnitType::PrefixNalUnit | NalUnitType::SliceExtension => {
            // §7.3.1: read svc_extension_flag, then 3 extension bytes
            // (SVC if 1, MVC if 0).
            parse_extension_14_or_20(raw_after_header, header.nal_unit_type.as_u8())?
        }
        NalUnitType::SliceExtensionDepth => {
            // §7.3.1: read avc_3d_extension_flag, then either 2 bytes
            // (3D-AVC) or 3 bytes (MVC).
            parse_extension_21(raw_after_header)?
        }
        _ => (None, 0),
    };
    let rbsp = rbsp_from_nal_payload(&raw_after_header[ext_bytes..]);
    Ok(NalUnit {
        header,
        extension,
        rbsp,
    })
}

/// §7.3.1 + §F.7.3.1.1 + §G.7.3.1.1 — read the leading
/// `svc_extension_flag` and then 3 extension bytes for NAL types
/// 14 (PrefixNalUnit) or 20 (SliceExtension).
fn parse_extension_14_or_20(
    raw: &[u8],
    nut: u8,
) -> Result<(Option<NalUnitHeaderExtension>, usize), NalError> {
    if raw.len() < 3 {
        return Err(NalError::TruncatedExtensionHeader {
            nut,
            need: 3,
            got: raw.len(),
        });
    }
    // Concatenate the three header bytes into a single 24-bit big-endian
    // integer so the bit-packed fields can be sliced by shift+mask.
    let b0 = raw[0] as u32;
    let b1 = raw[1] as u32;
    let b2 = raw[2] as u32;
    let bits24 = (b0 << 16) | (b1 << 8) | b2;
    // Top bit of byte 0 is svc_extension_flag (§7.3.1).
    let svc_extension_flag = (bits24 >> 23) & 0x1;
    let ext = if svc_extension_flag == 1 {
        // §F.7.3.1.1 — 23-bit packed body after the flag.
        NalUnitHeaderExtension::Svc(parse_svc_body(bits24))
    } else {
        // §G.7.3.1.1 — 23-bit packed body after the flag.
        NalUnitHeaderExtension::Mvc(parse_mvc_body(bits24))
    };
    Ok((Some(ext), 3))
}

/// §7.3.1 + §I.7.3.1.1 — read `avc_3d_extension_flag`; on 1 consume 2
/// bytes (3D-AVC), on 0 consume 3 bytes (MVC). NAL type 21
/// (SliceExtensionDepth) is the only caller.
fn parse_extension_21(raw: &[u8]) -> Result<(Option<NalUnitHeaderExtension>, usize), NalError> {
    if raw.is_empty() {
        return Err(NalError::TruncatedExtensionHeader {
            nut: 21,
            need: 2,
            got: 0,
        });
    }
    let flag = (raw[0] >> 7) & 1;
    if flag == 1 {
        // §I.7.3.1.1 — 2-byte 3D-AVC extension.
        if raw.len() < 2 {
            return Err(NalError::TruncatedExtensionHeader {
                nut: 21,
                need: 2,
                got: raw.len(),
            });
        }
        let bits16 = ((raw[0] as u32) << 8) | raw[1] as u32;
        let ext = NalUnitHeaderExtension::Avc3d(parse_3davc_body(bits16));
        Ok((Some(ext), 2))
    } else {
        // §G.7.3.1.1 — MVC body, same shape as type 14/20 branch.
        if raw.len() < 3 {
            return Err(NalError::TruncatedExtensionHeader {
                nut: 21,
                need: 3,
                got: raw.len(),
            });
        }
        let bits24 = ((raw[0] as u32) << 16) | ((raw[1] as u32) << 8) | raw[2] as u32;
        let ext = NalUnitHeaderExtension::Mvc(parse_mvc_body(bits24));
        Ok((Some(ext), 3))
    }
}

/// §G.7.3.1.1 — decode the 23-bit MVC body from the top of a 24-bit
/// word whose MSB is the leading `svc_extension_flag` (already known
/// to be 0). Field layout (MSB-first): `non_idr_flag(1) | priority_id(6)
/// | view_id(10) | temporal_id(3) | anchor_pic_flag(1) |
/// inter_view_flag(1) | reserved_one_bit(1)`.
fn parse_mvc_body(bits24: u32) -> NalUnitHeaderMvcExtension {
    NalUnitHeaderMvcExtension {
        non_idr_flag: ((bits24 >> 22) & 0x1) as u8,
        priority_id: ((bits24 >> 16) & 0x3F) as u8,
        view_id: ((bits24 >> 6) & 0x3FF) as u16,
        temporal_id: ((bits24 >> 3) & 0x7) as u8,
        anchor_pic_flag: ((bits24 >> 2) & 0x1) as u8,
        inter_view_flag: ((bits24 >> 1) & 0x1) as u8,
        reserved_one_bit: (bits24 & 0x1) as u8,
    }
}

/// §F.7.3.1.1 — decode the 23-bit SVC body from the top of a 24-bit
/// word whose MSB is the leading `svc_extension_flag` (already known
/// to be 1). Field layout (MSB-first): `idr_flag(1) | priority_id(6) |
/// no_inter_layer_pred_flag(1) | dependency_id(3) | quality_id(4) |
/// temporal_id(3) | use_ref_base_pic_flag(1) | discardable_flag(1) |
/// output_flag(1) | reserved_three_2bits(2)`.
fn parse_svc_body(bits24: u32) -> NalUnitHeaderSvcExtension {
    NalUnitHeaderSvcExtension {
        idr_flag: ((bits24 >> 22) & 0x1) as u8,
        priority_id: ((bits24 >> 16) & 0x3F) as u8,
        no_inter_layer_pred_flag: ((bits24 >> 15) & 0x1) as u8,
        dependency_id: ((bits24 >> 12) & 0x7) as u8,
        quality_id: ((bits24 >> 8) & 0xF) as u8,
        temporal_id: ((bits24 >> 5) & 0x7) as u8,
        use_ref_base_pic_flag: ((bits24 >> 4) & 0x1) as u8,
        discardable_flag: ((bits24 >> 3) & 0x1) as u8,
        output_flag: ((bits24 >> 2) & 0x1) as u8,
        reserved_three_2bits: (bits24 & 0x3) as u8,
    }
}

/// §I.7.3.1.1 — decode the 15-bit 3D-AVC body from the top of a 16-bit
/// word whose MSB is the leading `avc_3d_extension_flag` (already
/// known to be 1). Field layout (MSB-first): `view_idx(8) |
/// depth_flag(1) | non_idr_flag(1) | temporal_id(3) | anchor_pic_flag(1)
/// | inter_view_flag(1)`.
fn parse_3davc_body(bits16: u32) -> NalUnitHeader3dAvcExtension {
    NalUnitHeader3dAvcExtension {
        view_idx: ((bits16 >> 7) & 0xFF) as u8,
        depth_flag: ((bits16 >> 6) & 0x1) as u8,
        non_idr_flag: ((bits16 >> 5) & 0x1) as u8,
        temporal_id: ((bits16 >> 2) & 0x7) as u8,
        anchor_pic_flag: ((bits16 >> 1) & 0x1) as u8,
        inter_view_flag: (bits16 & 0x1) as u8,
    }
}

/// Strip `emulation_prevention_three_byte` (0x03) per §7.4.1.1. The
/// rule: anywhere a `00 00 03` triplet appears with at least one byte
/// remaining, output the `00 00` and drop the `03`.
///
/// Hot-path: scans once for any `00 00 03`; if absent, returns the
/// input slice borrowed (no allocation). Otherwise copies into a new
/// `Vec` with the 0x03 bytes stripped.
pub fn rbsp_from_nal_payload(nal_payload: &[u8]) -> Cow<'_, [u8]> {
    if !contains_emulation_byte(nal_payload) {
        return Cow::Borrowed(nal_payload);
    }
    let mut out = Vec::with_capacity(nal_payload.len());
    let mut i = 0;
    while i < nal_payload.len() {
        // §7.3.1: `i + 2 < N && next_bits(24) == 0x000003` ⇒ keep the
        // two leading zeros, skip the 0x03 emulation byte.
        if i + 2 < nal_payload.len()
            && nal_payload[i] == 0
            && nal_payload[i + 1] == 0
            && nal_payload[i + 2] == 0x03
        {
            out.push(0);
            out.push(0);
            i += 3;
        } else {
            out.push(nal_payload[i]);
            i += 1;
        }
    }
    Cow::Owned(out)
}

fn contains_emulation_byte(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 0x03 {
            return true;
        }
        i += 1;
    }
    false
}

/// §B.1 — Annex B byte-stream splitter.
///
/// Yields each NAL unit's bytes (excluding the start-code prefix and
/// any trailing-zero padding bytes). Handles both 3-byte (`0x00 00 01`)
/// and 4-byte (`0x00 00 00 01`) start code prefixes; the 4-byte form
/// is just `leading_zero_8bits` (§B.1) followed by the 3-byte prefix.
///
/// Tolerant of leading zeros and trailing zeros around each NAL.
/// Returns no error on malformed input — anything that doesn't contain
/// a start code yields nothing.
pub struct AnnexBSplitter<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> AnnexBSplitter<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
}

impl<'a> Iterator for AnnexBSplitter<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        // Find the next start-code prefix from `self.pos`.
        let start_offset = find_start_code_prefix(&self.data[self.pos..])?;
        let prefix_pos = self.pos + start_offset;
        let after_prefix = prefix_pos + 3;
        // Find the start of the next prefix to bound this NAL.
        let next_prefix = find_start_code_prefix(&self.data[after_prefix..])
            .map(|off| after_prefix + off)
            .unwrap_or(self.data.len());
        // §B.1 trailing_zero_8bits — strip trailing zeros so the NAL
        // ends at its real last byte. Also strip the optional zero byte
        // that turns a 3-byte prefix into the canonical 4-byte form
        // for the *next* NAL (we'll find that prefix again next time).
        let mut nal_end = next_prefix;
        while nal_end > after_prefix && self.data[nal_end - 1] == 0 {
            nal_end -= 1;
        }
        self.pos = next_prefix;
        Some(&self.data[after_prefix..nal_end])
    }
}

fn find_start_code_prefix(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 3 {
        return None;
    }
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 1 {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// AVCC / `avcC` length-prefixed framing. `nalu_length_size` is the
/// number of bytes per length field (1, 2, or 4) — taken from
/// `lengthSizeMinusOne + 1` in the AVCDecoderConfigurationRecord.
///
/// Each iteration returns one NAL unit's bytes, or an error if the
/// stream is truncated.
#[derive(Debug)]
pub struct AvccSplitter<'a> {
    data: &'a [u8],
    pos: usize,
    nalu_length_size: u8,
}

impl<'a> AvccSplitter<'a> {
    pub fn new(data: &'a [u8], nalu_length_size: u8) -> Result<Self, NalError> {
        if !matches!(nalu_length_size, 1 | 2 | 4) {
            return Err(NalError::InvalidAvccLengthSize(nalu_length_size));
        }
        Ok(Self {
            data,
            pos: 0,
            nalu_length_size,
        })
    }
}

impl<'a> Iterator for AvccSplitter<'a> {
    type Item = Result<&'a [u8], NalError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.data.len() {
            return None;
        }
        let n = self.nalu_length_size as usize;
        if self.pos + n > self.data.len() {
            return Some(Err(NalError::TruncatedAvccLength));
        }
        let mut len: usize = 0;
        for i in 0..n {
            len = (len << 8) | self.data[self.pos + i] as usize;
        }
        self.pos += n;
        if self.pos + len > self.data.len() {
            return Some(Err(NalError::TruncatedAvccPayload));
        }
        let payload = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Some(Ok(payload))
    }
}

