//! Page-fault policy decisions. This module classifies faults; architecture
//! trap decoding and actual page allocation/mapping are handled elsewhere.

use super::vma::{Vma, VmaFlags};

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FaultAccess { Read = 0, Write = 1, Execute = 2 }

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FaultCause { NotPresent = 0, Protection = 1 }

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FaultAction {
    DemandZero = 0,
    DemandFile = 1,
    CopyOnWrite = 2,
    ProtectionViolation = 3,
    SegmentationViolation = 4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FaultContext {
    pub address: u64,
    pub access: FaultAccess,
    pub cause: FaultCause,
    pub cow_mapping: bool,
}

pub fn classify_fault(vma: Option<Vma>, fault: FaultContext) -> FaultAction {
    let Some(vma) = vma else { return FaultAction::SegmentationViolation; };
    let allowed = match fault.access {
        FaultAccess::Read => vma.flags.contains(VmaFlags::READ),
        FaultAccess::Write => vma.flags.contains(VmaFlags::WRITE),
        FaultAccess::Execute => vma.flags.contains(VmaFlags::EXECUTE),
    };
    if fault.cause == FaultCause::Protection {
        if fault.access == FaultAccess::Write && fault.cow_mapping && allowed {
            return FaultAction::CopyOnWrite;
        }
        return FaultAction::ProtectionViolation;
    }
    if !allowed { return FaultAction::ProtectionViolation; }
    match vma.kind {
        super::vma::VmaKind::File => FaultAction::DemandFile,
        _ => FaultAction::DemandZero,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::vma::{VmaFlags, VmaKind};
    fn vma(flags: VmaFlags) -> Vma {
        Vma { start: 0x1000, end: 0x3000, flags, kind: VmaKind::Anonymous,
            _reserved: [0; 3], backing_id: 0, backing_offset: 0 }
    }
    #[test]
    fn classifies_zero_fill_and_cow() {
        let rw = vma(VmaFlags::READ.union(VmaFlags::WRITE));
        let demand = FaultContext { address: 0x1000, access: FaultAccess::Read, cause: FaultCause::NotPresent, cow_mapping: false };
        assert_eq!(classify_fault(Some(rw), demand), FaultAction::DemandZero);
        let cow = FaultContext { cause: FaultCause::Protection, access: FaultAccess::Write, cow_mapping: true, ..demand };
        assert_eq!(classify_fault(Some(rw), cow), FaultAction::CopyOnWrite);
    }
}
