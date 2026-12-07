pub mod address;
pub mod buddy;
pub mod cow;
pub mod dma;
pub mod fault;
pub mod frame;
pub mod framebuffer;
pub mod heap;
pub mod layout;
pub mod mmio;
pub mod slab;
pub mod tlb;
pub mod vma;
pub mod vmm;

pub use address::{PhysAddr, VirtAddr};
pub use buddy::{BuddyAllocator, BuddyError};
pub use frame::{FrameAllocator, FrameError, FrameRange};
pub use vmm::{MapFlags, PageSize, VmError};
pub mod pmm;
pub use pmm::{BitmapPmm, PhysRange as PmmPhysRange, PmmError};

pub mod zones;
pub use zones::{MemoryZoneKind, ZoneSummary};

// Subsistemas de execução migrados do legado (`Mm/`).
pub mod frames;
#[cfg(any(target_os = "none", test))]
pub mod paging;
#[cfg(any(target_os = "none", test))]
pub mod uaccess;
#[cfg(target_os = "none")]
pub mod kernel_space;
