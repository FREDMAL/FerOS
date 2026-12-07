//! TLB invalidation contract. IPIs and architecture instructions are backend work.

use super::address::VirtAddr;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CpuMask(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TlbError { Unsupported, InvalidMask, Backend }

pub trait TlbInvalidator {
    type Error;
    fn invalidate_page(&mut self, address: VirtAddr, targets: CpuMask) -> Result<(), Self::Error>;
    fn invalidate_all(&mut self, targets: CpuMask) -> Result<(), Self::Error>;
}

pub const fn valid_cpu_mask(mask: CpuMask, online_cpus: u32) -> bool {
    if online_cpus == 0 || online_cpus > 64 { return false; }
    let allowed = if online_cpus == 64 { u64::MAX } else { (1u64 << online_cpus) - 1 };
    mask.0 != 0 && (mask.0 & !allowed) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_shootdown_targets() {
        assert!(valid_cpu_mask(CpuMask(0b11), 2));
        assert!(!valid_cpu_mask(CpuMask(0b100), 2));
        assert!(!valid_cpu_mask(CpuMask(0), 4));
    }
}
