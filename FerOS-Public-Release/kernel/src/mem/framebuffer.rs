//! Validated plan for the x86_64 framebuffer identity mapping.
//!
//! This module computes the complete page-aligned physical interval and the
//! attributes required by the mapping. Installation is performed by the
//! x86_64 paging backend; this module never dereferences framebuffer memory.
use crate::boot::multiboot2::FramebufferInfo;
use super::vmm::MapFlags;

pub const PAGE_SIZE_4K: u64 = 4096;
/// Conservative architectural ceiling used for x86_64 physical addresses.
pub const MAX_PHYSICAL_ADDRESS: u64 = (1u64 << 52) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FramebufferMappingPlan {
    pub physical_page_base: u64,
    pub virtual_page_base: u64,
    pub page_offset: u64,
    pub mapped_length: u64,
    pub page_count: u64,
    pub flags: MapFlags,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramebufferPlanError {
    Empty,
    PhysicalAddressOutOfRange,
    NonCanonicalIdentityAddress,
    AddressOverflow,
    InvalidPageCount,
}

impl FramebufferMappingPlan {
    /// Builds an identity-mapping plan with read/write and uncached device
    /// attributes. The x86_64 early-boot backend installs the page-table entries.
    pub fn from_info(info: &FramebufferInfo) -> Result<Self, FramebufferPlanError> {
        if info.address == 0 || info.byte_len == 0 {
            return Err(FramebufferPlanError::Empty);
        }
        let last = info.address
            .checked_add(info.byte_len - 1)
            .ok_or(FramebufferPlanError::AddressOverflow)?;
        if last > MAX_PHYSICAL_ADDRESS {
            return Err(FramebufferPlanError::PhysicalAddressOutOfRange);
        }
        // Identity mapping uses the canonical lower half of 4-level paging.
        if last >= (1u64 << 47) {
            return Err(FramebufferPlanError::NonCanonicalIdentityAddress);
        }

        let page_base = info.address & !(PAGE_SIZE_4K - 1);
        let page_offset = info.address - page_base;
        let span = page_offset
            .checked_add(info.byte_len)
            .ok_or(FramebufferPlanError::AddressOverflow)?;
        let rounded = span
            .checked_add(PAGE_SIZE_4K - 1)
            .ok_or(FramebufferPlanError::AddressOverflow)?
            & !(PAGE_SIZE_4K - 1);
        let page_count = rounded / PAGE_SIZE_4K;
        if page_count == 0 || page_count > 16_384 {
            return Err(FramebufferPlanError::InvalidPageCount);
        }

        Ok(Self {
            physical_page_base: page_base,
            // C13.15 uses identity mapping to match the physical aperture.
            virtual_page_base: page_base,
            page_offset,
            mapped_length: rounded,
            page_count,
            flags: MapFlags::READ
                .union(MapFlags::WRITE)
                .union(MapFlags::DEVICE)
                .union(MapFlags::NO_CACHE),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(address: u64, byte_len: u64) -> FramebufferInfo {
        FramebufferInfo {
            address, pitch: 4096, width: 1024, height: 768, bpp: 32,
            framebuffer_type: 1, red_position: 16, red_mask_size: 8,
            green_position: 8, green_mask_size: 8, blue_position: 0,
            blue_mask_size: 8, byte_len,
        }
    }

    #[test]
    fn plans_unaligned_framebuffer_across_pages() {
        let plan = FramebufferMappingPlan::from_info(&sample(0xFD00_0123, 0x3000)).unwrap();
        assert_eq!(plan.physical_page_base, 0xFD00_0000);
        assert_eq!(plan.virtual_page_base, plan.physical_page_base);
        assert_eq!(plan.page_offset, 0x123);
        assert_eq!(plan.mapped_length, 0x4000);
        assert_eq!(plan.page_count, 4);
        assert!(plan.flags.contains(MapFlags::DEVICE));
        assert!(plan.flags.contains(MapFlags::NO_CACHE));
        assert!(plan.flags.contains(MapFlags::WRITE));
    }

    #[test]
    fn rejects_overflow_and_empty_ranges() {
        assert_eq!(FramebufferMappingPlan::from_info(&sample(0, 0)), Err(FramebufferPlanError::Empty));
        assert_eq!(FramebufferMappingPlan::from_info(&sample(u64::MAX - 4, 16)), Err(FramebufferPlanError::AddressOverflow));
    }

    #[test]
    fn rejects_ranges_above_supported_physical_width() {
        assert_eq!(
            FramebufferMappingPlan::from_info(&sample(1u64 << 52, 4096)),
            Err(FramebufferPlanError::PhysicalAddressOutOfRange)
        );
    }
}
