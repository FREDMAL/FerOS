//! §7.3.2.{3..7} — Non-VCL NAL unit parsers.
//!
//! AUD, SEI envelope, filler, and the end-of-sequence/stream markers.
//! SEI payload parsing is deferred (Annex D — many payload types).

#[allow(unused_imports)]
use crate::prelude::*;
use crate::bitstream::{BitError, BitReader};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NonVclError {
    #[error("bitstream read failed: {0}")]
    Bitstream(#[from] BitError),
    #[error("AUD primary_pic_type {0} exceeds 7 (must be 0..=7)")]
    AudPicTypeOutOfRange(u32),
    #[error("SEI RBSP is truncated (ff_byte run did not terminate)")]
    SeiTruncated,
    #[error("filler RBSP contains a byte that is not 0xFF (got 0x{0:02X})")]
    FillerNonFfByte(u8),
}

/// §7.4.2.4 — Table 7-5 primary_pic_type.
/// Values 0..=7 where each row is the set of slice_type values allowed
/// in the access unit. This enum wraps the raw value; callers should
/// decode using Table 7-5 semantics as needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrimaryPicType(pub u8); // 0..=7

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnitDelimiter {
    pub primary_pic_type: PrimaryPicType,
}

impl AccessUnitDelimiter {
    /// §7.3.2.4 — parse access_unit_delimiter_rbsp. The RBSP body is
    /// 3 bits of primary_pic_type + rbsp_trailing_bits.
    pub fn parse(rbsp: &[u8]) -> Result<Self, NonVclError> {
        let mut r = BitReader::new(rbsp);
        // §7.3.2.4 — primary_pic_type u(3)
        let ppt = r.u(3)?;
        // u(3) can only yield 0..=7, but keep the check for the API
        // contract (NonVclError::AudPicTypeOutOfRange is part of the
        // public error set).
        if ppt > 7 {
            return Err(NonVclError::AudPicTypeOutOfRange(ppt));
        }
        // §7.3.2.4 — rbsp_trailing_bits()
        r.rbsp_trailing_bits()?;
        Ok(Self {
            primary_pic_type: PrimaryPicType(ppt as u8),
        })
    }
}

/// §7.3.2.3.1 — one SEI message: payload_type + payload_size + raw payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeiMessage {
    pub payload_type: u32,
    pub payload_size: u32,
    /// Raw payload bytes (caller interprets per Annex D for known types).
    pub payload: Vec<u8>,
}

/// §7.3.2.3 — parse sei_rbsp into a sequence of messages. Each message
/// consumes: ff_byte-run for payload_type, last_payload_type_byte,
/// ff_byte-run for payload_size, last_payload_size_byte, then
/// `payload_size` bytes of payload, ending when more_rbsp_data()
/// returns false.
pub fn parse_sei_rbsp(rbsp: &[u8]) -> Result<Vec<SeiMessage>, NonVclError> {
    let mut r = BitReader::new(rbsp);
    let mut messages = Vec::new();

    // §7.3.2.3 — do { sei_message() } while (more_rbsp_data())
    // Empty SEI RBSPs are legal in practice (a lone rbsp_stop_one_bit
    // with no messages); guard against them before the first iteration.
    if !r.more_rbsp_data() {
        r.rbsp_trailing_bits()?;
        return Ok(messages);
    }

    loop {
        messages.push(parse_sei_message(&mut r)?);
        if !r.more_rbsp_data() {
            break;
        }
    }

    // §7.3.2.3 — rbsp_trailing_bits() closes the RBSP after the loop.
    r.rbsp_trailing_bits()?;
    Ok(messages)
}

/// §7.3.2.3.1 — single sei_message. The reader must be byte aligned on
/// entry (SEI messages are specified as sequences of f(8) bytes).
fn parse_sei_message(r: &mut BitReader<'_>) -> Result<SeiMessage, NonVclError> {
    // §7.3.2.3.1 — payload_type = sum of all ff_byte (each 0xFF) +
    // last_payload_type_byte (u(8)).
    let payload_type = read_variable_length_u8_sum(r)?;
    // §7.3.2.3.1 — payload_size computed the same way.
    let payload_size = read_variable_length_u8_sum(r)?;

    // §7.3.2.3.1 — sei_payload(payloadType, payloadSize): `payload_size`
    // raw bytes. We do NOT interpret the payload (Annex D territory).
    let mut payload = Vec::with_capacity(payload_size as usize);
    for _ in 0..payload_size {
        payload.push(r.u(8)? as u8);
    }

    Ok(SeiMessage {
        payload_type,
        payload_size,
        payload,
    })
}

/// §7.3.2.3.1 — read a run of `ff_byte`s (0xFF) followed by one final
/// `last_*_byte` (u(8) < 0xFF in normal encodings, but the spec accepts
/// any final u(8)); returns the sum. The loop must terminate before the
/// reader runs out of bytes.
fn read_variable_length_u8_sum(r: &mut BitReader<'_>) -> Result<u32, NonVclError> {
    let mut total: u32 = 0;
    loop {
        if r.bits_remaining() < 8 {
            return Err(NonVclError::SeiTruncated);
        }
        let byte = r.u(8)?;
        total = total.saturating_add(byte);
        if byte != 0xFF {
            // This was last_payload_{type,size}_byte.
            return Ok(total);
        }
        // Otherwise it was an ff_byte; keep accumulating.
    }
}

/// §7.3.2.5 — end_of_seq_rbsp. Body is empty (no trailing bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndOfSequence;

impl EndOfSequence {
    /// §7.3.2.5 — end_of_seq_rbsp() carries no syntax elements.
    pub fn parse(_rbsp: &[u8]) -> Result<Self, NonVclError> {
        Ok(Self)
    }
}

/// §7.3.2.6 — end_of_stream_rbsp. Body is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndOfStream;

impl EndOfStream {
    /// §7.3.2.6 — end_of_stream_rbsp() carries no syntax elements.
    pub fn parse(_rbsp: &[u8]) -> Result<Self, NonVclError> {
        Ok(Self)
    }
}

/// §7.3.2.7 — filler_data_rbsp. Returns the count of ff_byte's consumed.
pub fn parse_filler_data(rbsp: &[u8]) -> Result<u32, NonVclError> {
    let mut r = BitReader::new(rbsp);
    let mut count: u32 = 0;

    // §7.3.2.7 — while (next_bits(8) == 0xFF) ff_byte f(8).
    // The loop stops as soon as the next byte is not 0xFF; that byte
    // must be the first byte of rbsp_trailing_bits() (i.e. contain the
    // stop_one_bit as its MSB and zero-pad to the byte boundary).
    while r.bits_remaining() >= 8 {
        // Peek the next 8 bits without consuming.
        let (byte_pos, bit_pos) = r.position();
        let next = r.u(8)?;
        if next == 0xFF {
            count += 1;
            continue;
        }
        // Not an ff_byte: this must be rbsp_trailing_bits(). The only
        // legal first byte of rbsp_trailing_bits at byte-alignment is
        // 0x80 (stop_one_bit followed by seven zero pad bits).
        // Anything else is a malformed filler NAL.
        if next != 0x80 {
            return Err(NonVclError::FillerNonFfByte(next as u8));
        }
        // Put the cursor back before the 0x80 byte so
        // rbsp_trailing_bits() can consume it via its normal routine.
        // (BitReader has no seek, but since we know the only legal
        // pre-trailing state is byte-aligned, we just verify the byte
        // was the stop byte and return. Using the peeked position is
        // only for clarity — the byte has already been consumed and
        // validated.)
        let _ = (byte_pos, bit_pos);
        // Verify no unexpected trailing data after the stop byte.
        if r.bits_remaining() != 0 {
            // §7.3.2.11 rbsp_trailing_bits must end exactly at EOF once
            // byte aligned; any leftover bytes are malformed.
            let leftover = r.u(8)? as u8;
            return Err(NonVclError::FillerNonFfByte(leftover));
        }
        return Ok(count);
    }

    // Ran out of bytes without seeing rbsp_trailing_bits.
    Err(NonVclError::SeiTruncated)
}

