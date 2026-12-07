//! Buddy-style order allocator backed by the PMM's authoritative ownership map.
//! The PMM owns all frame state; this adapter stores only allocation order
//! metadata and cannot maintain a second, overlapping free-frame inventory.

use crate::mem::pmm::{BitmapPmm, PmmError, PAGE_SIZE};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuddyError {
    MetadataTooSmall,
    InvalidOrder,
    Exhausted,
    InvalidBlock,
    AlreadyFree,
    OwnershipMismatch,
}

pub struct BuddyAllocator<'p, 'm> {
    pmm: &'p mut BitmapPmm<'m>,
    orders: &'p mut [u8],
}

impl<'p, 'm> BuddyAllocator<'p, 'm> {
    /// `orders` must contain at least one byte for each PMM-tracked frame.
    /// Use `u8::MAX` for entries that are not the head of a live buddy block.
    pub fn new(
        pmm: &'p mut BitmapPmm<'m>,
        orders: &'p mut [u8],
    ) -> Result<Self, BuddyError> {
        if orders.len() < pmm.total_frames_tracked() as usize {
            return Err(BuddyError::MetadataTooSmall);
        }
        Ok(Self { pmm, orders })
    }

    /// Allocates an aligned contiguous block of `2^order` physical frames.
    /// Ownership is recorded in the PMM bitmap, shared with ordinary PMM calls.
    pub fn allocate(&mut self, order: u8) -> Result<u64, BuddyError> {
        let physical = self.pmm.allocate_buddy_block(order).map_err(map_pmm_error)?;
        let frame = (physical / PAGE_SIZE) as usize;
        if frame >= self.orders.len() {
            // This should be unreachable when metadata was sized from PMM.
            let _ = self.pmm.free_buddy_block(physical, order);
            return Err(BuddyError::MetadataTooSmall);
        }
        self.orders[frame] = order;
        Ok(physical / PAGE_SIZE)
    }

    /// Releases a block using the order stored at its head frame.
    pub fn free(&mut self, frame: u64) -> Result<(), BuddyError> {
        let index = usize::try_from(frame).map_err(|_| BuddyError::InvalidBlock)?;
        let order = *self.orders.get(index).ok_or(BuddyError::InvalidBlock)?;
        if order == u8::MAX {
            return Err(BuddyError::InvalidBlock);
        }
        let physical = frame.checked_mul(PAGE_SIZE).ok_or(BuddyError::InvalidBlock)?;
        self.pmm.free_buddy_block(physical, order).map_err(map_pmm_error)?;
        self.orders[index] = u8::MAX;
        Ok(())
    }

    pub fn is_allocated_head(&self, frame: u64) -> bool {
        usize::try_from(frame)
            .ok()
            .and_then(|index| self.orders.get(index))
            .is_some_and(|order| *order != u8::MAX)
    }
}

fn map_pmm_error(error: PmmError) -> BuddyError {
    match error {
        PmmError::OutOfMemory | PmmError::NoUsableMemory => BuddyError::Exhausted,
        PmmError::InvalidOrder | PmmError::UnalignedAddress => BuddyError::InvalidOrder,
        PmmError::FrameAlreadyFree => BuddyError::AlreadyFree,
        PmmError::BuddyOwnedFrame | PmmError::FrameNotBuddyOwned
        | PmmError::ReservedFrame | PmmError::AddressOutOfRange
        | PmmError::BitmapTooSmall | PmmError::InvalidRange
        | PmmError::ArithmeticOverflow
        | PmmError::FrameBusy
        | PmmError::CounterInvariant
        | PmmError::InvariantViolation => BuddyError::OwnershipMismatch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::pmm::PhysRange;

    #[test]
    fn pmm_and_buddy_never_allocate_the_same_frame() {
        let mut used = [u64::MAX; 4];
        let mut reserved = [u64::MAX; 4];
        let mut buddy_owned = [0u64; 4];
        let usable = [PhysRange::new(0x1000, 0x20000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();

        let ordinary = pmm.allocate().unwrap();
        let mut orders = [u8::MAX; 256];
        let buddy_frame;
        {
            let mut buddy = BuddyAllocator::new(&mut pmm, &mut orders).unwrap();
            buddy_frame = buddy.allocate(0).unwrap();
            assert_ne!(ordinary / PAGE_SIZE, buddy_frame);
            assert!(buddy.is_allocated_head(buddy_frame));
            buddy.free(buddy_frame).unwrap();
            assert!(!buddy.is_allocated_head(buddy_frame));
        }
        assert_eq!(pmm.free(ordinary), Ok(()));
    }

    #[test]
    fn order_allocation_is_aligned_and_releases_atomically() {
        let mut used = [u64::MAX; 4];
        let mut reserved = [u64::MAX; 4];
        let mut buddy_owned = [0u64; 4];
        let usable = [PhysRange::new(0x1000, 0x20000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();
        let mut orders = [u8::MAX; 256];
        let mut buddy = BuddyAllocator::new(&mut pmm, &mut orders).unwrap();
        let block = buddy.allocate(2).unwrap();
        assert_eq!(block % 4, 0);
        buddy.free(block).unwrap();
        assert_eq!(buddy.free(block), Err(BuddyError::InvalidBlock));
    }
}
