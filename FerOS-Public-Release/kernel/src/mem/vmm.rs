use super::address::{PhysAddr, VirtAddr};

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageSize { Size4KiB = 0, Size2MiB = 1, Size1GiB = 2 }

impl PageSize {
    pub const fn bytes(self) -> u64 {
        match self {
            Self::Size4KiB => 4096,
            Self::Size2MiB => 2 * 1024 * 1024,
            Self::Size1GiB => 1024 * 1024 * 1024,
        }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MapFlags(pub u64);

impl MapFlags {
    pub const READ: Self = Self(1 << 0);
    pub const WRITE: Self = Self(1 << 1);
    pub const EXECUTE: Self = Self(1 << 2);
    pub const USER: Self = Self(1 << 3);
    pub const GLOBAL: Self = Self(1 << 4);
    pub const DEVICE: Self = Self(1 << 5);
    pub const NO_CACHE: Self = Self(1 << 6);
    pub const DEFINED: u64 = (1 << 7) - 1;
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub const fn is_valid(self) -> bool { self.0 & !Self::DEFINED == 0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VmError { Unaligned, InvalidFlags, InvalidRange, WPlusX, Backend }

pub trait PageTableBackend {
    type Error;
    fn map_page(&mut self, v: VirtAddr, p: PhysAddr, size: PageSize, flags: MapFlags) -> Result<(), Self::Error>;
    fn unmap_page(&mut self, v: VirtAddr, size: PageSize) -> Result<(), Self::Error>;
}

pub fn validate_mapping(v: VirtAddr, p: PhysAddr, size: PageSize, flags: MapFlags) -> Result<(), VmError> {
    let bytes = size.bytes();
    if !v.is_aligned(bytes) || !p.is_aligned(bytes) { return Err(VmError::Unaligned); }
    if !flags.is_valid() || !(flags.contains(MapFlags::READ) || flags.contains(MapFlags::WRITE) || flags.contains(MapFlags::EXECUTE)) {
        return Err(VmError::InvalidFlags);
    }
    if flags.contains(MapFlags::WRITE) && flags.contains(MapFlags::EXECUTE) { return Err(VmError::WPlusX); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mapping_checks_alignment_and_w_x() {
        assert_eq!(validate_mapping(VirtAddr(0x1001), PhysAddr(0x2000), PageSize::Size4KiB, MapFlags::READ), Err(VmError::Unaligned));
        assert_eq!(validate_mapping(VirtAddr(0x1000), PhysAddr(0x2000), PageSize::Size4KiB, MapFlags::WRITE.union(MapFlags::EXECUTE)), Err(VmError::WPlusX));
    }
}
