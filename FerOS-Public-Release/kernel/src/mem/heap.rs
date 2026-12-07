#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeapError { InvalidRegion, InvalidAlignment, OutOfMemory }

/// Bump allocator over a caller-owned, already mapped memory region.
/// Safety: caller guarantees writable memory [start, end) for the allocator's lifetime.
pub struct BumpHeap { start: usize, current: usize, end: usize }

impl BumpHeap {
    pub const unsafe fn new(start: usize, end: usize) -> Result<Self, HeapError> {
        if start >= end { return Err(HeapError::InvalidRegion); }
        Ok(Self { start, current: start, end })
    }
    pub fn allocate(&mut self, size: usize, alignment: usize) -> Result<usize, HeapError> {
        if alignment == 0 || !alignment.is_power_of_two() { return Err(HeapError::InvalidAlignment); }
        let aligned = self.current.checked_add(alignment - 1).ok_or(HeapError::OutOfMemory)? & !(alignment - 1);
        let next = aligned.checked_add(size).ok_or(HeapError::OutOfMemory)?;
        if next > self.end { return Err(HeapError::OutOfMemory); }
        self.current = next;
        Ok(aligned)
    }
    pub const fn used(&self) -> usize { self.current - self.start }
    pub const fn capacity(&self) -> usize { self.end - self.start }
    pub const fn remaining(&self) -> usize { self.end - self.current }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aligns_and_exhausts() {
        let mut h = unsafe { BumpHeap::new(0x1000, 0x1100).unwrap() };
        assert_eq!(h.allocate(3, 1), Ok(0x1000));
        assert_eq!(h.allocate(8, 8), Ok(0x1008));
        assert_eq!(h.allocate(0x100, 1), Err(HeapError::OutOfMemory));
    }
}
