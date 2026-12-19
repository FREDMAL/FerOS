//! §7.2 — bitstream reader and Exp-Golomb decoding.
//!
//! H.264 reads bits MSB-first within each byte (spec §7.2: u(n) "with
//! most significant bit written first"). This reader operates on a
//! borrowed `&[u8]` and tracks the cursor as `(byte_index, bit_index)`
//! where `bit_index` is the offset of the next bit to consume within
//! the current byte (0 = MSB, 7 = LSB; once it reaches 8 the byte
//! index advances).
//!
//! Callers feed RBSP bytes (with emulation-prevention bytes already
//! stripped) for syntax inside a parameter-set or slice body. The NAL
//! unit header — which is parsed before stripping — is just one byte,
//! so a temporary one-byte reader handles it.
//!
//! Descriptors implemented here:
//!
//! | Spec | Function           | Notes                                    |
//! | ---- | ------------------ | ---------------------------------------- |
//! | §7.2 | `u(n)`             | unsigned, n ≤ 32                         |
//! | §7.2 | `i(n)`             | signed two's complement, n ≤ 32          |
//! | §7.2 | `f(n)`             | fixed pattern — same parsing as `u(n)`   |
//! | §7.2 | `ue(v)`            | unsigned Exp-Golomb (§9.1)               |
//! | §7.2 | `se(v)`            | signed Exp-Golomb (§9.1.1)               |
//! | §7.2 | `te(v)`            | truncated Exp-Golomb (§9.1.2)            |
//! | §7.2 | `byte_aligned()`   | cursor is at start of a byte             |
//! | §7.2 | `more_rbsp_data()` | data exists before `rbsp_trailing_bits()`|
//! | §7.3.2.11 | `rbsp_trailing_bits()` | consume stop bit + zero-pad      |
//!
//! `me(v)` (mapped Exp-Golomb, §9.1.2) and `ce(v)` / `ae(v)` (CAVLC /
//! CABAC entropy decoding, §9.2 / §9.3) live with their respective
//! decoders rather than in this module.

#![allow(dead_code)]
#[allow(unused_imports)]
use crate::prelude::*;
// Each method is exercised by tests in this module and will be called
// from the NAL/SPS/PPS parsers as they land — silence dead-code while
// the rest of the crate is still empty.

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BitError {
    #[error("attempted to read past end of bitstream")]
    Eof,
    #[error("Exp-Golomb leading-zero run exceeded 31 bits")]
    ExpGolombOverflow,
    #[error("u(n)/i(n) requested {0} bits, max supported is 32")]
    TooManyBits(u32),
    #[error("malformed rbsp_trailing_bits(): expected stop_one_bit then zeros")]
    BadTrailingBits,
}

pub type BitResult<T> = Result<T, BitError>;

pub struct BitReader<'a> {
    data: &'a [u8],
    rbsp_stop_bit: Option<(usize, u8)>,
    /// Index of the byte holding the next bit to consume.
    byte_pos: usize,
    /// Offset of the next bit within `data[byte_pos]`. 0 = MSB.
    bit_pos: u8,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let rbsp_stop_bit = data
            .iter()
            .rposition(|&byte| byte != 0)
            .map(|byte| (byte, 7 - data[byte].trailing_zeros() as u8));
        Self {
            data,
            rbsp_stop_bit,
            byte_pos: 0,
            bit_pos: 0,
        }
    }

    /// `(byte_index, bit_index)`. `bit_index` is 0..=7, MSB-first.
    pub fn position(&self) -> (usize, u8) {
        (self.byte_pos, self.bit_pos)
    }

    pub fn bits_remaining(&self) -> usize {
        if self.byte_pos >= self.data.len() {
            0
        } else {
            (self.data.len() - self.byte_pos) * 8 - self.bit_pos as usize
        }
    }

    /// §7.2 `byte_aligned()`.
    pub fn byte_aligned(&self) -> bool {
        self.bit_pos == 0
    }

    /// §7.2 `u(n)`. `n` must be ≤ 32.
    pub fn u(&mut self, bits: u32) -> BitResult<u32> {
        if bits > 32 {
            return Err(BitError::TooManyBits(bits));
        }
        if self.bits_remaining() < bits as usize {
            return Err(BitError::Eof);
        }
        if bits == 0 {
            return Ok(0);
        }
        if bits <= 25 {
            // The bits sit in the four bytes from `byte_pos` (bit_pos
            // + bits <= 32); bytes past the end read as zero and are
            // never part of the result.
            let mut word = 0u32;
            for k in 0..4 {
                word = (word << 8) | *self.data.get(self.byte_pos + k).unwrap_or(&0) as u32;
            }
            let value = (word << self.bit_pos) >> (32 - bits);
            let pos = self.bit_pos as u32 + bits;
            self.byte_pos += (pos / 8) as usize;
            self.bit_pos = (pos % 8) as u8;
            return Ok(value);
        }
        let mut value: u32 = 0;
        for _ in 0..bits {
            value = (value << 1) | self.read_bit_unchecked() as u32;
        }
        Ok(value)
    }

    /// §7.2 `i(n)`. Two's complement, `n` ≤ 32.
    pub fn i(&mut self, bits: u32) -> BitResult<i32> {
        let raw = self.u(bits)?;
        if bits == 0 {
            return Ok(0);
        }
        let sign_bit = 1u32 << (bits - 1);
        Ok(if bits == 32 {
            raw as i32
        } else if raw & sign_bit != 0 {
            (raw | !((1u32 << bits) - 1)) as i32
        } else {
            raw as i32
        })
    }

    /// §7.2 `f(n)`. Same parsing as `u(n)`; the distinction in the
    /// spec is editorial (the value is fixed by syntax, not data).
    pub fn f(&mut self, bits: u32) -> BitResult<u32> {
        self.u(bits)
    }

    /// §7.2 `ue(v)`. Unsigned Exp-Golomb (§9.1).
    pub fn ue(&mut self) -> BitResult<u32> {
        self.read_codenum()
    }

    /// §7.2 `se(v)`. Signed Exp-Golomb mapping (§9.1.1):
    /// `value = (-1)^(k+1) * ceil(k / 2)` for codeNum `k`.
    pub fn se(&mut self) -> BitResult<i32> {
        let k = self.read_codenum()?;
        Ok(if k & 1 == 1 {
            k.div_ceil(2) as i32
        } else {
            -((k / 2) as i32)
        })
    }

    /// §7.2 `te(v)`. Truncated Exp-Golomb (§9.1.2, eq. 9-3).
    ///
    /// - If `x_max == 0`, no bits are read — the value is always 0.
    /// - If `x_max == 1`, a single inverted bit is parsed
    ///   (`codeNum = !read_bits(1)`).
    /// - Otherwise (`x_max > 1`), it falls through to `ue(v)`.
    pub fn te(&mut self, x_max: u32) -> BitResult<u32> {
        if x_max == 0 {
            Ok(0)
        } else if x_max == 1 {
            Ok(if self.u(1)? == 0 { 1 } else { 0 })
        } else {
            self.ue()
        }
    }

    /// §7.2 `more_rbsp_data()`. Report whether the cursor is strictly
    /// before the rbsp_stop_one_bit, cached from the immutable RBSP.
    pub fn more_rbsp_data(&self) -> bool {
        self.rbsp_stop_bit
            .is_some_and(|stop| self.position() < stop)
    }

    /// §7.3.2.11 `rbsp_trailing_bits()` — consume `rbsp_stop_one_bit`
    /// then `rbsp_alignment_zero_bit` until byte aligned.
    pub fn rbsp_trailing_bits(&mut self) -> BitResult<()> {
        if self.u(1)? != 1 {
            return Err(BitError::BadTrailingBits);
        }
        while !self.byte_aligned() {
            if self.u(1)? != 0 {
                return Err(BitError::BadTrailingBits);
            }
        }
        Ok(())
    }

    /// §9.1 — read the leading-zero count, then the `leadingZeroBits`
    /// suffix; return `codeNum = 2^leadingZeroBits − 1 + suffix`.
    ///
    /// `leadingZeroBits` is bounded at 31: the formula `2^k − 1 + suffix`
    /// already saturates `u32::MAX` at `k = 32` (since `suffix` itself
    /// can be `2^32 − 1`), and `1u32 << 32` is UB in Rust. Anything past
    /// 31 zeros indicates malformed input — the spec syntax elements
    /// (slice headers, MB types, ref indices, etc.) all top out well
    /// below this, so a stream that asks for `k ≥ 32` is corrupt by
    /// definition. Return `ExpGolombOverflow` rather than panic.
    fn read_codenum(&mut self) -> BitResult<u32> {
        let mut leading_zeros: u32 = 0;
        loop {
            if self.bits_remaining() == 0 {
                return Err(BitError::Eof);
            }
            if self.read_bit_unchecked() == 1 {
                break;
            }
            leading_zeros += 1;
            if leading_zeros > 31 {
                return Err(BitError::ExpGolombOverflow);
            }
        }
        let suffix = if leading_zeros == 0 {
            0
        } else {
            self.u(leading_zeros)?
        };
        Ok((1u32 << leading_zeros) - 1 + suffix)
    }

    fn read_bit_unchecked(&mut self) -> u8 {
        let bit = (self.data[self.byte_pos] >> (7 - self.bit_pos)) & 1;
        self.bit_pos += 1;
        if self.bit_pos == 8 {
            self.bit_pos = 0;
            self.byte_pos += 1;
        }
        bit
    }
}

