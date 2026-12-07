//! ARMv7-A short-descriptor/LPAE backend boundary. MMU operations are pending.
use crate::mem::vmm::{MapFlags, PageSize, PageTableBackend};
use crate::mem::address::{PhysAddr, VirtAddr};

pub struct Arm32PageTables;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Arm32PageTableError { Unsupported }

impl PageTableBackend for Arm32PageTables {
    type Error = Arm32PageTableError;
    fn map_page(&mut self, _: VirtAddr, _: PhysAddr, _: PageSize, _: MapFlags) -> Result<(), Self::Error> {
        Err(Arm32PageTableError::Unsupported)
    }
    fn unmap_page(&mut self, _: VirtAddr, _: PageSize) -> Result<(), Self::Error> {
        Err(Arm32PageTableError::Unsupported)
    }
}
