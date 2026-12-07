//! Fixed-size slab cache metadata. Object storage is caller-owned; the cache
//! returns slot indices so pointer construction remains in a controlled layer.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SlabError {
    InvalidConfiguration,
    BitmapTooSmall,
    Exhausted,
    InvalidSlot,
    AlreadyFree,
}

pub struct SlabCache<'a> {
    object_size: usize,
    capacity: usize,
    bitmap: &'a mut [u64],
    used: usize,
}

impl<'a> SlabCache<'a> {
    pub fn new(object_size: usize, capacity: usize, bitmap: &'a mut [u64]) -> Result<Self, SlabError> {
        if object_size == 0 || capacity == 0 { return Err(SlabError::InvalidConfiguration); }
        if bitmap.len() < capacity.saturating_add(63) / 64 { return Err(SlabError::BitmapTooSmall); }
        bitmap.fill(0);
        Ok(Self { object_size, capacity, bitmap, used: 0 })
    }

    pub const fn object_size(&self) -> usize { self.object_size }
    pub const fn capacity(&self) -> usize { self.capacity }
    pub const fn used(&self) -> usize { self.used }
    pub const fn available(&self) -> usize { self.capacity - self.used }

    fn is_set(&self, slot: usize) -> bool {
        (self.bitmap[slot / 64] & (1u64 << (slot % 64))) != 0
    }

    pub fn allocate(&mut self) -> Result<usize, SlabError> {
        if self.used == self.capacity { return Err(SlabError::Exhausted); }
        for slot in 0..self.capacity {
            if !self.is_set(slot) {
                self.bitmap[slot / 64] |= 1u64 << (slot % 64);
                self.used += 1;
                return Ok(slot);
            }
        }
        Err(SlabError::Exhausted)
    }

    pub fn free(&mut self, slot: usize) -> Result<(), SlabError> {
        if slot >= self.capacity { return Err(SlabError::InvalidSlot); }
        if !self.is_set(slot) { return Err(SlabError::AlreadyFree); }
        self.bitmap[slot / 64] &= !(1u64 << (slot % 64));
        self.used -= 1;
        Ok(())
    }

    pub fn slot_offset(&self, slot: usize) -> Result<usize, SlabError> {
        if slot >= self.capacity { return Err(SlabError::InvalidSlot); }
        slot.checked_mul(self.object_size).ok_or(SlabError::InvalidSlot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allocates_and_reuses_slots() {
        let mut bits = [0u64; 1];
        let mut cache = SlabCache::new(64, 8, &mut bits).unwrap();
        let a = cache.allocate().unwrap();
        let b = cache.allocate().unwrap();
        assert_eq!((a, b), (0, 1));
        cache.free(a).unwrap();
        assert_eq!(cache.allocate(), Ok(0));
    }
}
