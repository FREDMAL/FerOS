use super::address::PhysAddr;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DmaConstraints { pub address_mask: u64, pub alignment: u32, pub max_segment_size: u32 }

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DmaRegion { pub physical_base: PhysAddr, pub length: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DmaError { InvalidConstraints, Unaligned, ZeroLength, SegmentTooLarge, AddressLimit, Overflow }

impl DmaConstraints {
    pub fn validate(&self, region: DmaRegion) -> Result<(), DmaError> {
        if self.alignment == 0 || !self.alignment.is_power_of_two() || self.max_segment_size == 0 {
            return Err(DmaError::InvalidConstraints);
        }
        if region.length == 0 { return Err(DmaError::ZeroLength); }
        if region.physical_base.0 % self.alignment as u64 != 0 { return Err(DmaError::Unaligned); }
        if region.length > self.max_segment_size { return Err(DmaError::SegmentTooLarge); }
        let last = region.physical_base.0.checked_add(region.length as u64 - 1).ok_or(DmaError::Overflow)?;
        if last > self.address_mask { return Err(DmaError::AddressLimit); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_dma_constraints() {
        let c = DmaConstraints { address_mask: 0xFFFF_FFFF, alignment: 64, max_segment_size: 4096 };
        assert_eq!(c.validate(DmaRegion { physical_base: PhysAddr(0x1000), length: 1024 }), Ok(()));
        assert_eq!(c.validate(DmaRegion { physical_base: PhysAddr(0x1001), length: 1024 }), Err(DmaError::Unaligned));
    }
}
