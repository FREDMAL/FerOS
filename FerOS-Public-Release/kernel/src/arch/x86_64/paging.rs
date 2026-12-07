//! Minimal early-boot x86_64 page-table backend.
//!
//! Supports 4 KiB identity mappings using the active CR3 hierarchy. A bounded
//! static page-table pool is used for missing intermediate levels. This code
//! is intended for the single BSP during early boot, with interrupts disabled.
use crate::mem::address::{PhysAddr, VirtAddr};
use crate::mem::vmm::{validate_mapping, MapFlags, PageSize, PageTableBackend};

const PAGE_SIZE: u64 = 4096;
const ENTRY_ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;
const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const PWT: u64 = 1 << 3;
const PCD: u64 = 1 << 4;
const HUGE_PAGE: u64 = 1 << 7;
const TABLE_POOL_PAGES: usize = 40;

#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct PageTablePage([u64; 512]);

static mut TABLE_POOL: [PageTablePage; TABLE_POOL_PAGES] =
    [PageTablePage([0; 512]); TABLE_POOL_PAGES];
static mut TABLE_POOL_NEXT: usize = 0;

pub struct X86PageTables;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X86PageTableError {
    UnsupportedPageSize,
    InvalidMapping,
    InvalidAddress,
    RangeOverflow,
    PoolExhausted,
    HugePageConflict,
    AlreadyMapped,
    VerificationFailed,
}

#[inline]
fn read_cr3() -> u64 {
    let value: u64;
    // SAFETY: Reading CR3 is valid in the x86_64 kernel at CPL0.
    unsafe { core::arch::asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags)); }
    value
}

#[inline]
unsafe fn invalidate_page(address: u64) {
    // SAFETY: Caller has installed or checked a mapping for this virtual page.
    unsafe { core::arch::asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags)); }
}

fn is_canonical_low(address: u64) -> bool {
    address < (1u64 << 47)
}

unsafe fn allocate_table() -> Result<*mut u64, X86PageTableError> {
    // SAFETY: Early boot is single-core and interrupts remain disabled.
    let index = unsafe { TABLE_POOL_NEXT };
    if index >= TABLE_POOL_PAGES {
        return Err(X86PageTableError::PoolExhausted);
    }
    unsafe { TABLE_POOL_NEXT = index + 1; }
    let page = unsafe { core::ptr::addr_of_mut!(TABLE_POOL).cast::<PageTablePage>().add(index) };
    // SAFETY: This pool page is exclusively allocated here and is page-aligned.
    unsafe { core::ptr::write_bytes(page.cast::<u8>(), 0, PAGE_SIZE as usize); }
    Ok(page.cast::<u64>())
}

unsafe fn map_one_4k(virtual_address: u64, physical_address: u64, flags: MapFlags)
    -> Result<(), X86PageTableError>
{
    if !is_canonical_low(virtual_address) || physical_address > ENTRY_ADDR_MASK
        || virtual_address & (PAGE_SIZE - 1) != 0
        || physical_address & (PAGE_SIZE - 1) != 0
    {
        return Err(X86PageTableError::InvalidAddress);
    }

    let root_physical = read_cr3() & ENTRY_ADDR_MASK;
    if root_physical == 0 || root_physical >= (1u64 << 47) {
        return Err(X86PageTableError::InvalidAddress);
    }
    let mut table = root_physical as *mut u64;

    for shift in [39u32, 30, 21] {
        let index = ((virtual_address >> shift) & 0x1FF) as usize;
        // SAFETY: The active CR3 root and every linked table are present,
        // identity-accessible early-boot page tables.
        let entry = unsafe { core::ptr::read_volatile(table.add(index)) };
        if entry & PRESENT == 0 {
            let next = unsafe { allocate_table()? };
            let next_physical = next as u64;
            // Intermediate tables are present and writable, supervisor-only.
            unsafe { core::ptr::write_volatile(table.add(index), next_physical | PRESENT | WRITABLE); }
            table = next;
        } else {
            if entry & HUGE_PAGE != 0 {
                return Err(X86PageTableError::HugePageConflict);
            }
            table = (entry & ENTRY_ADDR_MASK) as *mut u64;
            if table.is_null() {
                return Err(X86PageTableError::InvalidAddress);
            }
        }
    }

    let leaf_index = ((virtual_address >> 12) & 0x1FF) as usize;
    let existing = unsafe { core::ptr::read_volatile(table.add(leaf_index)) };
    let mut leaf_flags = PRESENT | WRITABLE;
    // PAT reset encoding: PWT+PCD selects the UC memory type (PAT index 3).
    if flags.contains(MapFlags::NO_CACHE) || flags.contains(MapFlags::DEVICE) {
        leaf_flags |= PWT | PCD;
    }
    if existing & PRESENT != 0 {
        if (existing & ENTRY_ADDR_MASK) == physical_address
            && (existing & (PRESENT | WRITABLE | PWT | PCD)) == leaf_flags
        {
            return Ok(());
        }
        return Err(X86PageTableError::AlreadyMapped);
    }
    unsafe { core::ptr::write_volatile(table.add(leaf_index), physical_address | leaf_flags); }
    unsafe { invalidate_page(virtual_address); }
    Ok(())
}

unsafe fn translate_4k(virtual_address: u64) -> Option<u64> {
    let root = (read_cr3() & ENTRY_ADDR_MASK) as *const u64;
    if root.is_null() { return None; }
    let mut table = root;
    for shift in [39u32, 30, 21] {
        let index = ((virtual_address >> shift) & 0x1FF) as usize;
        let entry = unsafe { core::ptr::read_volatile(table.add(index)) };
        if entry & PRESENT == 0 || entry & HUGE_PAGE != 0 { return None; }
        table = (entry & ENTRY_ADDR_MASK) as *const u64;
    }
    let index = ((virtual_address >> 12) & 0x1FF) as usize;
    let entry = unsafe { core::ptr::read_volatile(table.add(index)) };
    if entry & PRESENT == 0 { return None; }
    Some((entry & ENTRY_ADDR_MASK) | (virtual_address & (PAGE_SIZE - 1)))
}

impl X86PageTables {
    /// Installs a bounded 4 KiB identity mapping for the complete range.
    /// Call only on the BSP during early boot while external interrupts are off.
    pub fn map_identity_range(
        &mut self,
        physical_page_base: u64,
        mapped_length: u64,
        flags: MapFlags,
    ) -> Result<u64, X86PageTableError> {
        if mapped_length == 0 || physical_page_base & (PAGE_SIZE - 1) != 0
            || mapped_length & (PAGE_SIZE - 1) != 0
        {
            return Err(X86PageTableError::InvalidAddress);
        }
        let end = physical_page_base.checked_add(mapped_length)
            .ok_or(X86PageTableError::RangeOverflow)?;
        if !is_canonical_low(physical_page_base) || !is_canonical_low(end - 1) {
            return Err(X86PageTableError::InvalidAddress);
        }
        validate_mapping(
            VirtAddr(physical_page_base),
            PhysAddr(physical_page_base),
            PageSize::Size4KiB,
            flags,
        ).map_err(|_| X86PageTableError::InvalidMapping)?;
        let pages = mapped_length / PAGE_SIZE;
        if pages > 16_384 {
            return Err(X86PageTableError::RangeOverflow);
        }

        let mut offset = 0u64;
        while offset < mapped_length {
            let address = physical_page_base + offset;
            // SAFETY: This method is explicitly restricted to early BSP setup.
            unsafe { map_one_4k(address, address, flags)?; }
            offset += PAGE_SIZE;
        }

        // Verify the first and final mapped pages through the active hierarchy.
        let first = unsafe { translate_4k(physical_page_base) };
        let last = unsafe { translate_4k(end - PAGE_SIZE) };
        if first != Some(physical_page_base) || last != Some(end - PAGE_SIZE) {
            return Err(X86PageTableError::VerificationFailed);
        }
        Ok(pages)
    }
}

impl PageTableBackend for X86PageTables {
    type Error = X86PageTableError;

    fn map_page(
        &mut self,
        virtual_address: VirtAddr,
        physical_address: PhysAddr,
        size: PageSize,
        flags: MapFlags,
    ) -> Result<(), Self::Error> {
        if size != PageSize::Size4KiB {
            return Err(X86PageTableError::UnsupportedPageSize);
        }
        validate_mapping(virtual_address, physical_address, size, flags)
            .map_err(|_| X86PageTableError::InvalidMapping)?;
        // SAFETY: This backend is used during early BSP initialization.
        unsafe { map_one_4k(virtual_address.0, physical_address.0, flags) }
    }

    fn unmap_page(&mut self, _virtual_address: VirtAddr, _size: PageSize)
        -> Result<(), Self::Error>
    {
        // Deliberately not exposed until a safe page-table reclamation policy exists.
        Err(X86PageTableError::UnsupportedPageSize)
    }
}
