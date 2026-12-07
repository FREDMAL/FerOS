/// Half-open range of physical frames [start, end).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FrameRange {
    pub start: u64,
    pub end: u64,
}

impl FrameRange {
    pub const fn is_valid(&self) -> bool { self.start < self.end }
    pub const fn frame_count(&self) -> u64 { self.end.saturating_sub(self.start) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    InvalidRange,
    Exhausted,
}

/// Minimal sequential frame allocator contract.
///
/// This is an early boot allocator, not a buddy allocator. It does not track
/// frees, zones, DMA constraints or memory-map reservations yet.
pub struct FrameAllocator {
    next: u64,
    end: u64,
}

impl FrameAllocator {
    pub const fn new(range: FrameRange) -> Result<Self, FrameError> {
        if range.start >= range.end {
            return Err(FrameError::InvalidRange);
        }
        Ok(Self { next: range.start, end: range.end })
    }

    pub fn allocate(&mut self) -> Result<u64, FrameError> {
        if self.next >= self.end {
            return Err(FrameError::Exhausted);
        }
        let frame = self.next;
        self.next += 1;
        Ok(frame)
    }

    pub const fn remaining(&self) -> u64 { self.end - self.next }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sequential_allocator_exhausts_cleanly() {
        let mut a = FrameAllocator::new(FrameRange { start: 10, end: 12 }).unwrap();
        assert_eq!(a.allocate(), Ok(10));
        assert_eq!(a.allocate(), Ok(11));
        assert_eq!(a.allocate(), Err(FrameError::Exhausted));
    }
}
