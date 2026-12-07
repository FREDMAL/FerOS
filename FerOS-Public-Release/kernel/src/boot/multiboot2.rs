//! Bounded, allocation-free parser for the Multiboot2 information structure.
use core::ptr;

pub const MULTIBOOT2_BOOT_MAGIC: u32 = 0x36D7_6289;
pub const TAG_END: u32 = 0;
pub const TAG_MEMORY_MAP: u32 = 6;
pub const MEMORY_AVAILABLE: u32 = 1;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct MemoryRegion {
    pub base: u64,
    pub length: u64,
    pub kind: u32,
}

impl MemoryRegion {
    pub const EMPTY: Self = Self { base: 0, length: 0, kind: 0 };

    pub fn end(&self) -> Option<u64> {
        self.base.checked_add(self.length)
    }

    pub const fn is_available(&self) -> bool {
        self.kind == MEMORY_AVAILABLE
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryMapSummary {
    pub total_info_size: u32,
    pub entries_seen: usize,
    pub entries_stored: usize,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    NullPointer,
    InfoTooSmall,
    InfoOutOfBounds,
    InvalidReservedField,
    InvalidTagSize,
    TagOutOfBounds,
    MissingEndTag,
    InvalidMemoryMapTag,
    InvalidEntrySize,
    MisalignedStructure,
}

/// Parses Multiboot2 tags into a caller-provided fixed buffer.
///
/// # Safety
/// `info` must point to `accessible_len` readable bytes of the Multiboot2
/// information structure. The parser validates every offset before reading.
pub unsafe fn parse_memory_map(
    info: *const u8,
    accessible_len: usize,
    output: &mut [MemoryRegion],
) -> Result<MemoryMapSummary, ParseError> {
    if info.is_null() {
        return Err(ParseError::NullPointer);
    }
    if (info as usize) & 7 != 0 {
        return Err(ParseError::MisalignedStructure);
    }
    if accessible_len < 16 {
        return Err(ParseError::InfoTooSmall);
    }

    // SAFETY: caller guarantees `accessible_len` readable bytes.
    let total_size = unsafe { ptr::read_unaligned(info.cast::<u32>()) };
    let reserved = unsafe { ptr::read_unaligned(info.add(4).cast::<u32>()) };
    if total_size < 16 {
        return Err(ParseError::InfoTooSmall);
    }
    if total_size as usize > accessible_len {
        return Err(ParseError::InfoOutOfBounds);
    }
    if reserved != 0 {
        return Err(ParseError::InvalidReservedField);
    }

    let mut offset = 8usize;
    let mut entries_seen = 0usize;
    let mut entries_stored = 0usize;
    let mut found_end = false;
    let mut found_map = false;
    let total = total_size as usize;

    while offset.checked_add(8).is_some_and(|end| end <= total) {
        let tag_ptr = unsafe { info.add(offset) };
        let tag_type = unsafe { ptr::read_unaligned(tag_ptr.cast::<u32>()) };
        let tag_size = unsafe { ptr::read_unaligned(tag_ptr.add(4).cast::<u32>()) } as usize;

        if tag_size < 8 {
            return Err(ParseError::InvalidTagSize);
        }
        let tag_end = offset.checked_add(tag_size).ok_or(ParseError::TagOutOfBounds)?;
        if tag_end > total {
            return Err(ParseError::TagOutOfBounds);
        }

        if tag_type == TAG_END {
            if tag_size != 8 {
                return Err(ParseError::InvalidTagSize);
            }
            found_end = true;
            break;
        }

        if tag_type == TAG_MEMORY_MAP {
            if tag_size < 16 {
                return Err(ParseError::InvalidMemoryMapTag);
            }
            found_map = true;
            let entry_size = unsafe {
                ptr::read_unaligned(tag_ptr.add(8).cast::<u32>())
            } as usize;
            let _entry_version = unsafe {
                ptr::read_unaligned(tag_ptr.add(12).cast::<u32>())
            };
            if entry_size < 24 {
                return Err(ParseError::InvalidEntrySize);
            }

            let mut entry_offset = offset + 16;
            while entry_offset.checked_add(entry_size)
                .is_some_and(|end| end <= tag_end)
            {
                let entry = unsafe { info.add(entry_offset) };
                let base = unsafe { ptr::read_unaligned(entry.cast::<u64>()) };
                let length = unsafe { ptr::read_unaligned(entry.add(8).cast::<u64>()) };
                let kind = unsafe { ptr::read_unaligned(entry.add(16).cast::<u32>()) };

                entries_seen = entries_seen.saturating_add(1);
                if entries_stored < output.len() {
                    output[entries_stored] = MemoryRegion { base, length, kind };
                    entries_stored += 1;
                }
                entry_offset += entry_size;
            }
            if entry_offset != tag_end {
                return Err(ParseError::InvalidMemoryMapTag);
            }
        }

        offset = tag_end.checked_add(7).ok_or(ParseError::TagOutOfBounds)? & !7;
    }

    if !found_end {
        return Err(ParseError::MissingEndTag);
    }
    if !found_map {
        return Err(ParseError::InvalidMemoryMapTag);
    }

    Ok(MemoryMapSummary {
        total_info_size: total_size,
        entries_seen,
        entries_stored,
        truncated: entries_seen > entries_stored,
    })
}


pub const TAG_FRAMEBUFFER: u32 = 8;
pub const FRAMEBUFFER_RGB: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FramebufferInfo {
    pub address: u64,
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
    pub bpp: u8,
    pub framebuffer_type: u8,
    pub red_position: u8,
    pub red_mask_size: u8,
    pub green_position: u8,
    pub green_mask_size: u8,
    pub blue_position: u8,
    pub blue_mask_size: u8,
    pub byte_len: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramebufferError {
    NullPointer,
    InfoTooSmall,
    InfoOutOfBounds,
    InvalidReservedField,
    InvalidTagSize,
    TagOutOfBounds,
    MissingEndTag,
    NotProvided,
    UnsupportedType,
    UnsupportedBpp,
    InvalidDimensions,
    InvalidPitch,
    AddressOverflow,
    InvalidColorMask,
}

/// Finds and validates the Multiboot2 framebuffer tag without accessing the
/// framebuffer memory itself. The returned address is physical and is NOT
/// safe to dereference until a later stage maps its complete range.
///
/// # Safety
/// `info` must point to `accessible_len` readable bytes of the Multiboot2
/// information structure.
pub unsafe fn parse_framebuffer(
    info: *const u8,
    accessible_len: usize,
) -> Result<FramebufferInfo, FramebufferError> {
    if info.is_null() {
        return Err(FramebufferError::NullPointer);
    }
    if (info as usize) & 7 != 0 {
        return Err(FramebufferError::InvalidTagSize);
    }
    if accessible_len < 16 {
        return Err(FramebufferError::InfoTooSmall);
    }

    let total_size = unsafe { ptr::read_unaligned(info.cast::<u32>()) } as usize;
    let reserved = unsafe { ptr::read_unaligned(info.add(4).cast::<u32>()) };
    if total_size < 16 {
        return Err(FramebufferError::InfoTooSmall);
    }
    if total_size > accessible_len {
        return Err(FramebufferError::InfoOutOfBounds);
    }
    if reserved != 0 {
        return Err(FramebufferError::InvalidReservedField);
    }

    let mut offset = 8usize;
    let mut found_end = false;
    let mut found_framebuffer = None;

    while offset.checked_add(8).is_some_and(|end| end <= total_size) {
        let tag = unsafe { info.add(offset) };
        let tag_type = unsafe { ptr::read_unaligned(tag.cast::<u32>()) };
        let tag_size = unsafe { ptr::read_unaligned(tag.add(4).cast::<u32>()) } as usize;
        if tag_size < 8 {
            return Err(FramebufferError::InvalidTagSize);
        }
        let tag_end = offset.checked_add(tag_size).ok_or(FramebufferError::TagOutOfBounds)?;
        if tag_end > total_size {
            return Err(FramebufferError::TagOutOfBounds);
        }

        if tag_type == TAG_END {
            if tag_size != 8 {
                return Err(FramebufferError::InvalidTagSize);
            }
            found_end = true;
            break;
        }

        if tag_type == TAG_FRAMEBUFFER {
            // Common fields occupy bytes 8..32. RGB channel masks extend to 38.
            if tag_size < 32 {
                return Err(FramebufferError::InvalidTagSize);
            }
            let address = unsafe { ptr::read_unaligned(tag.add(8).cast::<u64>()) };
            let pitch = unsafe { ptr::read_unaligned(tag.add(16).cast::<u32>()) };
            let width = unsafe { ptr::read_unaligned(tag.add(20).cast::<u32>()) };
            let height = unsafe { ptr::read_unaligned(tag.add(24).cast::<u32>()) };
            let bpp = unsafe { ptr::read_unaligned(tag.add(28)) };
            let framebuffer_type = unsafe { ptr::read_unaligned(tag.add(29)) };

            if framebuffer_type != FRAMEBUFFER_RGB {
                return Err(FramebufferError::UnsupportedType);
            }
            if tag_size < 38 {
                return Err(FramebufferError::InvalidTagSize);
            }
            if bpp != 24 && bpp != 32 {
                return Err(FramebufferError::UnsupportedBpp);
            }
            if width == 0 || height == 0 || address == 0 {
                return Err(FramebufferError::InvalidDimensions);
            }

            let bytes_per_pixel = (bpp as u64 + 7) / 8;
            let minimum_pitch = (width as u64)
                .checked_mul(bytes_per_pixel)
                .ok_or(FramebufferError::InvalidPitch)?;
            if (pitch as u64) < minimum_pitch {
                return Err(FramebufferError::InvalidPitch);
            }
            let byte_len = (pitch as u64)
                .checked_mul(height as u64)
                .ok_or(FramebufferError::AddressOverflow)?;
            address.checked_add(byte_len).ok_or(FramebufferError::AddressOverflow)?;

            let red_position = unsafe { ptr::read_unaligned(tag.add(32)) };
            let red_mask_size = unsafe { ptr::read_unaligned(tag.add(33)) };
            let green_position = unsafe { ptr::read_unaligned(tag.add(34)) };
            let green_mask_size = unsafe { ptr::read_unaligned(tag.add(35)) };
            let blue_position = unsafe { ptr::read_unaligned(tag.add(36)) };
            let blue_mask_size = unsafe { ptr::read_unaligned(tag.add(37)) };

            let masks = [
                (red_position, red_mask_size),
                (green_position, green_mask_size),
                (blue_position, blue_mask_size),
            ];
            for (position, size) in masks {
                if size == 0 || position as u16 + size as u16 > bpp as u16 {
                    return Err(FramebufferError::InvalidColorMask);
                }
            }
            let mask = |position: u8, size: u8| -> u64 {
                ((1u64 << size) - 1) << position
            };
            let red = mask(red_position, red_mask_size);
            let green = mask(green_position, green_mask_size);
            let blue = mask(blue_position, blue_mask_size);
            if (red & green) != 0 || (red & blue) != 0 || (green & blue) != 0 {
                return Err(FramebufferError::InvalidColorMask);
            }

            found_framebuffer = Some(FramebufferInfo {
                address, pitch, width, height, bpp, framebuffer_type,
                red_position, red_mask_size, green_position, green_mask_size,
                blue_position, blue_mask_size, byte_len,
            });
        }

        offset = tag_end.checked_add(7).ok_or(FramebufferError::TagOutOfBounds)? & !7;
    }

    if !found_end {
        return Err(FramebufferError::MissingEndTag);
    }
    found_framebuffer.ok_or(FramebufferError::NotProvided)
}
