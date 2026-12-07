/// Physical address represented in a fixed-width integer for cross-arch APIs.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct PhysAddr(pub u64);

/// Virtual address represented independently of the host pointer width.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct VirtAddr(pub u64);

impl PhysAddr {
    pub const fn is_aligned(self, alignment: u64) -> bool {
        alignment != 0 && self.0 % alignment == 0
    }
}
impl VirtAddr {
    pub const fn is_aligned(self, alignment: u64) -> bool {
        alignment != 0 && self.0 % alignment == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_alignment() {
        assert!(PhysAddr(0x2000).is_aligned(4096));
        assert!(!VirtAddr(0x2001).is_aligned(4096));
        assert!(!VirtAddr(8).is_aligned(0));
    }
}
