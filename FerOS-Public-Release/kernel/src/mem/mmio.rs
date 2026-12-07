use super::address::{PhysAddr, VirtAddr};
use super::vmm::MapFlags;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MmioRegion { pub physical_base: PhysAddr, pub virtual_base: VirtAddr, pub length: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MmioError { Empty, Unaligned, Overflow }

impl MmioRegion {
    pub fn validate(&self, page_size: u64) -> Result<MapFlags, MmioError> {
        if self.length == 0 { return Err(MmioError::Empty); }
        if page_size == 0 || !self.physical_base.is_aligned(page_size)
            || !self.virtual_base.is_aligned(page_size) || self.length % page_size != 0 {
            return Err(MmioError::Unaligned);
        }
        self.physical_base.0.checked_add(self.length).ok_or(MmioError::Overflow)?;
        self.virtual_base.0.checked_add(self.length).ok_or(MmioError::Overflow)?;
        Ok(MapFlags::READ.union(MapFlags::WRITE).union(MapFlags::DEVICE).union(MapFlags::NO_CACHE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_mmio_region() {
        let r = MmioRegion { physical_base: PhysAddr(0x1000), virtual_base: VirtAddr(0xFFFF0000), length: 0x2000 };
        assert!(r.validate(4096).unwrap().contains(MapFlags::DEVICE));
        assert_eq!(r.validate(0), Err(MmioError::Unaligned));
    }
}
