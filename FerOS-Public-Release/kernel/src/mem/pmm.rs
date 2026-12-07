//! Physical Memory Manager (PMM) using caller-owned ownership bitmaps.
//!
//! The used/reserved/buddy-owned bitmaps form one authoritative frame map.
//! This implementation is deliberately bounded by the bitmap capacity.
//! C12's boot target supplies storage for the first 1 GiB because the current
//! bootstrap page tables identity-map only that physical interval.

pub const PAGE_SIZE: u64 = 4096;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PhysRange {
    pub start: u64,
    pub end: u64,
}

impl PhysRange {
    pub const EMPTY: Self = Self { start: 0, end: 0 };

    pub const fn new(start: u64, end: u64) -> Self {
        Self { start, end }
    }

    pub fn from_base_len(base: u64, length: u64) -> Option<Self> {
        let end = base.checked_add(length)?;
        (base < end).then_some(Self { start: base, end })
    }

    pub const fn is_valid(self) -> bool {
        self.start < self.end
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PmmError {
    BitmapTooSmall,
    NoUsableMemory,
    OutOfMemory,
    UnalignedAddress,
    AddressOutOfRange,
    FrameAlreadyFree,
    ReservedFrame,
    InvalidRange,
    ArithmeticOverflow,
    InvalidOrder,
    BuddyOwnedFrame,
    FrameNotBuddyOwned,
    FrameBusy,
    CounterInvariant,
    InvariantViolation,
}

pub struct BitmapPmm<'a> {
    used: &'a mut [u64],
    reserved: &'a mut [u64],
    buddy_owned: &'a mut [u64],
    frame_limit: u64,
    free_frames: u64,
    cursor: u64,
}

impl<'a> BitmapPmm<'a> {
    /// Initializes the PMM. All three bitmaps must have equal capacity.
    ///
    /// Available ranges are rounded inward to complete pages. Reserved ranges
    /// are rounded outward so partially covered pages are never released.
    pub fn initialize(
        used: &'a mut [u64],
        reserved: &'a mut [u64],
        buddy_owned: &'a mut [u64],
        usable_ranges: &[PhysRange],
        reserved_ranges: &[PhysRange],
    ) -> Result<Self, PmmError> {
        if used.is_empty()
            || used.len() != reserved.len()
            || used.len() != buddy_owned.len()
        {
            return Err(PmmError::BitmapTooSmall);
        }

        let frame_limit = (used.len() as u64)
            .checked_mul(64)
            .ok_or(PmmError::ArithmeticOverflow)?;

        used.fill(u64::MAX);
        reserved.fill(u64::MAX);
        buddy_owned.fill(0);

        let mut allocator = Self {
            used,
            reserved,
            buddy_owned,
            frame_limit,
            free_frames: 0,
            cursor: 0,
        };

        for range in usable_ranges {
            allocator.mark_usable(*range)?;
        }

        for range in reserved_ranges {
            allocator.reserve(*range)?;
        }

        if allocator.free_frames == 0 {
            return Err(PmmError::NoUsableMemory);
        }

        // Keep allocation scans away from the lowest physical pages.
        allocator.cursor = (0x10_0000 / PAGE_SIZE).min(frame_limit);
        Ok(allocator)
    }

    fn bit_location(&self, frame: u64) -> Result<(usize, u32), PmmError> {
        if frame >= self.frame_limit {
            return Err(PmmError::AddressOutOfRange);
        }
        Ok(((frame / 64) as usize, (frame % 64) as u32))
    }

    fn is_set(bitmap: &[u64], word: usize, bit: u32) -> bool {
        bitmap[word] & (1u64 << bit) != 0
    }

    fn set_bit(bitmap: &mut [u64], word: usize, bit: u32) {
        bitmap[word] |= 1u64 << bit;
    }

    fn clear_bit(bitmap: &mut [u64], word: usize, bit: u32) {
        bitmap[word] &= !(1u64 << bit);
    }

    fn mark_usable(&mut self, range: PhysRange) -> Result<(), PmmError> {
        if !range.is_valid() {
            return Err(PmmError::InvalidRange);
        }

        let start = range.start.checked_add(PAGE_SIZE - 1)
            .ok_or(PmmError::ArithmeticOverflow)? / PAGE_SIZE;
        let end = range.end / PAGE_SIZE;
        let end = end.min(self.frame_limit);

        if start >= end {
            return Ok(());
        }

        for frame in start..end {
            let (word, bit) = self.bit_location(frame)?;
            if Self::is_set(self.used, word, bit) {
                Self::clear_bit(self.used, word, bit);
                Self::clear_bit(self.reserved, word, bit);
                Self::clear_bit(self.buddy_owned, word, bit);
                self.free_frames = self.free_frames.saturating_add(1);
            }
        }
        Ok(())
    }

    pub fn reserve(&mut self, range: PhysRange) -> Result<(), PmmError> {
        if !range.is_valid() {
            return Err(PmmError::InvalidRange);
        }

        let start = range.start / PAGE_SIZE;
        let rounded_end = range.end.checked_add(PAGE_SIZE - 1)
            .ok_or(PmmError::ArithmeticOverflow)? / PAGE_SIZE;
        let end = rounded_end.min(self.frame_limit);

        if start >= end {
            return Ok(());
        }

        // Validate the complete interval before changing any ownership bit.
        // A live PMM or Buddy allocation must never be silently converted into
        // a reservation: doing so would revoke its owner's ability to release it.
        let mut newly_reserved = 0u64;
        for frame in start..end {
            let (word, bit) = self.bit_location(frame)?;
            if Self::is_set(self.buddy_owned, word, bit)
                || (Self::is_set(self.used, word, bit)
                    && !Self::is_set(self.reserved, word, bit))
            {
                return Err(PmmError::FrameBusy);
            }
            if !Self::is_set(self.used, word, bit) {
                newly_reserved = newly_reserved
                    .checked_add(1)
                    .ok_or(PmmError::ArithmeticOverflow)?;
            }
        }
        if newly_reserved > self.free_frames {
            return Err(PmmError::CounterInvariant);
        }

        for frame in start..end {
            let (word, bit) = self.bit_location(frame)?;
            Self::set_bit(self.used, word, bit);
            Self::set_bit(self.reserved, word, bit);
        }
        self.free_frames -= newly_reserved;
        Ok(())
    }

    pub fn allocate(&mut self) -> Result<u64, PmmError> {
        if self.free_frames == 0 {
            return Err(PmmError::OutOfMemory);
        }

        let start = self.cursor.min(self.frame_limit);
        if let Some(frame) = self.find_free(start, self.frame_limit)
            .or_else(|| self.find_free(0, start))
        {
            let (word, bit) = self.bit_location(frame)?;
            Self::set_bit(self.used, word, bit);
            self.free_frames -= 1;
            self.cursor = if frame + 1 >= self.frame_limit { 0 } else { frame + 1 };
            return Ok(frame * PAGE_SIZE);
        }

        Err(PmmError::OutOfMemory)
    }

    fn find_free(&self, start: u64, end: u64) -> Option<u64> {
        if start >= end {
            return None;
        }
        (start..end).find(|frame| {
            let word = (*frame / 64) as usize;
            let bit = (*frame % 64) as u32;
            !Self::is_set(self.used, word, bit)
        })
    }

    /// Allocates an aligned contiguous block of `2^order` frames for the
    /// buddy allocator. The PMM bitmap remains the single source of truth.
    pub(crate) fn allocate_buddy_block(&mut self, order: u8) -> Result<u64, PmmError> {
        let size = 1u64.checked_shl(order as u32).ok_or(PmmError::InvalidOrder)?;
        if size == 0 || size > self.frame_limit || size > self.free_frames {
            return Err(PmmError::OutOfMemory);
        }

        let start = self.cursor.min(self.frame_limit);
        let frame = self.find_free_block(start, self.frame_limit, size)
            .or_else(|| self.find_free_block(0, start, size))
            .ok_or(PmmError::OutOfMemory)?;

        for current in frame..frame + size {
            let (word, bit) = self.bit_location(current)?;
            Self::set_bit(self.used, word, bit);
            Self::set_bit(self.buddy_owned, word, bit);
        }
        self.free_frames -= size;
        self.cursor = if frame + size >= self.frame_limit { 0 } else { frame + size };
        Ok(frame * PAGE_SIZE)
    }

    fn find_free_block(&self, start: u64, end: u64, size: u64) -> Option<u64> {
        if start >= end || size > end.saturating_sub(start) {
            return None;
        }
        let mask = size - 1;
        let mut candidate = start.checked_add(mask)? & !mask;
        while candidate.checked_add(size)? <= end {
            let mut all_free = true;
            for frame in candidate..candidate + size {
                let word = (frame / 64) as usize;
                let bit = (frame % 64) as u32;
                if Self::is_set(self.used, word, bit) {
                    all_free = false;
                    break;
                }
            }
            if all_free {
                return Some(candidate);
            }
            candidate = candidate.checked_add(size)?;
        }
        None
    }

    /// Releases a buddy-owned block. The whole block is validated before any
    /// bitmap bit changes, so partial frees cannot corrupt ownership state.
    pub(crate) fn free_buddy_block(
        &mut self,
        physical_address: u64,
        order: u8,
    ) -> Result<(), PmmError> {
        if physical_address % PAGE_SIZE != 0 {
            return Err(PmmError::UnalignedAddress);
        }
        let size = 1u64.checked_shl(order as u32).ok_or(PmmError::InvalidOrder)?;
        let first = physical_address / PAGE_SIZE;
        if first % size != 0 {
            return Err(PmmError::InvalidOrder);
        }
        let end = first.checked_add(size).ok_or(PmmError::ArithmeticOverflow)?;
        if end > self.frame_limit {
            return Err(PmmError::AddressOutOfRange);
        }

        for frame in first..end {
            let (word, bit) = self.bit_location(frame)?;
            if Self::is_set(self.reserved, word, bit) {
                return Err(PmmError::ReservedFrame);
            }
            if !Self::is_set(self.used, word, bit) {
                return Err(PmmError::FrameAlreadyFree);
            }
            if !Self::is_set(self.buddy_owned, word, bit) {
                return Err(PmmError::FrameNotBuddyOwned);
            }
        }

        let new_free_count = self.free_frames
            .checked_add(size)
            .filter(|count| *count <= self.frame_limit)
            .ok_or(PmmError::CounterInvariant)?;

        for frame in first..end {
            let (word, bit) = self.bit_location(frame)?;
            Self::clear_bit(self.used, word, bit);
            Self::clear_bit(self.buddy_owned, word, bit);
        }
        self.free_frames = new_free_count;
        if first < self.cursor {
            self.cursor = first;
        }
        Ok(())
    }

    pub fn free(&mut self, physical_address: u64) -> Result<(), PmmError> {
        if physical_address % PAGE_SIZE != 0 {
            return Err(PmmError::UnalignedAddress);
        }
        let frame = physical_address / PAGE_SIZE;
        let (word, bit) = self.bit_location(frame)?;

        if Self::is_set(self.reserved, word, bit) {
            return Err(PmmError::ReservedFrame);
        }
        if Self::is_set(self.buddy_owned, word, bit) {
            return Err(PmmError::BuddyOwnedFrame);
        }
        if !Self::is_set(self.used, word, bit) {
            return Err(PmmError::FrameAlreadyFree);
        }

        if self.free_frames >= self.frame_limit {
            return Err(PmmError::CounterInvariant);
        }
        Self::clear_bit(self.used, word, bit);
        self.free_frames += 1;
        if frame < self.cursor {
            self.cursor = frame;
        }
        Ok(())
    }

    pub const fn free_frames(&self) -> u64 {
        self.free_frames
    }

    pub const fn total_frames_tracked(&self) -> u64 {
        self.frame_limit
    }

    pub const fn capacity_bytes(&self) -> u64 {
        self.frame_limit * PAGE_SIZE
    }

    /// Recomputes ownership invariants from the authoritative bitmaps.
    /// Intended for boot diagnostics and tests; O(number of tracked frames).
    pub fn validate_invariants(&self) -> Result<(), PmmError> {
        let mut free = 0u64;
        for frame in 0..self.frame_limit {
            let (word, bit) = self.bit_location(frame)?;
            let used = Self::is_set(self.used, word, bit);
            let reserved = Self::is_set(self.reserved, word, bit);
            let buddy = Self::is_set(self.buddy_owned, word, bit);

            if reserved && !used {
                return Err(PmmError::InvariantViolation);
            }
            if buddy && (!used || reserved) {
                return Err(PmmError::InvariantViolation);
            }
            if !used {
                free = free.checked_add(1).ok_or(PmmError::ArithmeticOverflow)?;
            }
        }
        if free != self.free_frames {
            return Err(PmmError::InvariantViolation);
        }
        Ok(())
    }

    pub fn is_reserved(&self, physical_address: u64) -> Result<bool, PmmError> {
        if physical_address % PAGE_SIZE != 0 {
            return Err(PmmError::UnalignedAddress);
        }
        let frame = physical_address / PAGE_SIZE;
        let (word, bit) = self.bit_location(frame)?;
        Ok(Self::is_set(self.reserved, word, bit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_and_frees_only_usable_frames() {
        let mut used = [u64::MAX; 4];
        let mut reserved = [u64::MAX; 4];
        let mut buddy_owned = [0u64; 4];
        let usable = [PhysRange::new(0x1000, 0x9000)];
        let reserved_ranges = [PhysRange::new(0x3000, 0x4000)];

        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &reserved_ranges
        ).unwrap();

        let first = pmm.allocate().unwrap();
        assert_eq!(first, 0x1000);
        assert_eq!(pmm.free(first), Ok(()));
        assert_eq!(pmm.free(first), Err(PmmError::FrameAlreadyFree));
        assert_eq!(pmm.free(0x3000), Err(PmmError::ReservedFrame));
    }

    #[test]
    fn buddy_blocks_share_ownership_with_single_frame_allocator() {
        let mut used = [u64::MAX; 4];
        let mut reserved = [u64::MAX; 4];
        let mut buddy_owned = [0u64; 4];
        let usable = [PhysRange::new(0x1000, 0x10000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();

        let ordinary = pmm.allocate().unwrap();
        let buddy_block = pmm.allocate_buddy_block(2).unwrap();
        assert_ne!(ordinary, buddy_block);
        assert_eq!(pmm.free(buddy_block), Err(PmmError::BuddyOwnedFrame));
        assert_eq!(pmm.free_buddy_block(buddy_block, 2), Ok(()));
        assert_eq!(pmm.free(ordinary), Ok(()));
    }

    #[test]
    fn buddy_release_rejects_unaligned_base_without_mutating() {
        let mut used = [u64::MAX; 2];
        let mut reserved = [u64::MAX; 2];
        let mut buddy_owned = [0u64; 2];
        let usable = [PhysRange::new(0x1000, 0x10000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();

        let block = pmm.allocate_buddy_block(2).unwrap();
        assert_eq!(
            pmm.free_buddy_block(block + 1, 2),
            Err(PmmError::UnalignedAddress)
        );
        assert_eq!(pmm.free_buddy_block(block, 2), Ok(()));
    }

    #[test]
    fn reserve_cannot_revoke_live_pmm_allocation() {
        let mut used = [u64::MAX; 2];
        let mut reserved = [u64::MAX; 2];
        let mut buddy_owned = [0u64; 2];
        let usable = [PhysRange::new(0x1000, 0x8000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();

        let frame = pmm.allocate().unwrap();
        let free_before = pmm.free_frames();
        assert_eq!(
            pmm.reserve(PhysRange::new(frame, frame + PAGE_SIZE)),
            Err(PmmError::FrameBusy)
        );
        assert_eq!(pmm.free_frames(), free_before);
        assert_eq!(pmm.free(frame), Ok(()));
        assert_eq!(pmm.validate_invariants(), Ok(()));
    }

    #[test]
    fn reserve_cannot_revoke_buddy_owned_block() {
        let mut used = [u64::MAX; 2];
        let mut reserved = [u64::MAX; 2];
        let mut buddy_owned = [0u64; 2];
        let usable = [PhysRange::new(0x1000, 0x10000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();

        let block = pmm.allocate_buddy_block(1).unwrap();
        assert_eq!(
            pmm.reserve(PhysRange::new(block, block + 2 * PAGE_SIZE)),
            Err(PmmError::FrameBusy)
        );
        assert_eq!(pmm.free_buddy_block(block, 1), Ok(()));
        assert_eq!(pmm.validate_invariants(), Ok(()));
    }

    #[test]
    fn invariant_checker_detects_bitmap_counter_consistency() {
        let mut used = [u64::MAX; 2];
        let mut reserved = [u64::MAX; 2];
        let mut buddy_owned = [0u64; 2];
        let usable = [PhysRange::new(0x1000, 0x8000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();

        assert_eq!(pmm.validate_invariants(), Ok(()));
        let frame = pmm.allocate().unwrap();
        assert_eq!(pmm.validate_invariants(), Ok(()));
        assert_eq!(pmm.free(frame), Ok(()));
        assert_eq!(pmm.validate_invariants(), Ok(()));
    }

    #[test]
    fn refuses_unaligned_free() {
        let mut used = [u64::MAX; 2];
        let mut reserved = [u64::MAX; 2];
        let mut buddy_owned = [0u64; 2];
        let usable = [PhysRange::new(0x1000, 0x8000)];
        let mut pmm = BitmapPmm::initialize(
            &mut used, &mut reserved, &mut buddy_owned, &usable, &[]
        ).unwrap();
        assert_eq!(pmm.free(0x1001), Err(PmmError::UnalignedAddress));
    }
}
