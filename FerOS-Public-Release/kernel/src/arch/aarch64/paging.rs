//! AArch64 translation-table backend boundary. TTBR/TLBI operations are pending.
use crate::mem::vmm::{MapFlags, PageSize, PageTableBackend};
use crate::mem::address::{PhysAddr, VirtAddr};

pub struct Aarch64PageTables;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Aarch64PageTableError { Unsupported }

impl PageTableBackend for Aarch64PageTables {
    type Error = Aarch64PageTableError;
    fn map_page(&mut self, _: VirtAddr, _: PhysAddr, _: PageSize, _: MapFlags) -> Result<(), Self::Error> {
        Err(Aarch64PageTableError::Unsupported)
    }
    fn unmap_page(&mut self, _: VirtAddr, _: PageSize) -> Result<(), Self::Error> {
        Err(Aarch64PageTableError::Unsupported)
    }
}
