//! Virtual Memory Area (VMA) metadata. This is a bounded address-space map;
//! page fault resolution and page-table mutation are separate operations.

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VmaFlags(pub u32);

impl VmaFlags {
    pub const READ: Self = Self(1 << 0);
    pub const WRITE: Self = Self(1 << 1);
    pub const EXECUTE: Self = Self(1 << 2);
    pub const USER: Self = Self(1 << 3);
    pub const SHARED: Self = Self(1 << 4);
    pub const DEFINED: u32 = (1 << 5) - 1;

    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub const fn is_valid(self) -> bool { self.0 & !Self::DEFINED == 0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VmaKind { Anonymous = 0, File = 1, Stack = 2, SharedMemory = 3, Mmio = 4 }

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Vma {
    pub start: u64,
    pub end: u64,
    pub flags: VmaFlags,
    pub kind: VmaKind,
    pub _reserved: [u8; 3],
    pub backing_id: u64,
    pub backing_offset: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VmaError { InvalidRange, InvalidFlags, WriteExecute, Overlap, Full, NotFound }

pub struct VmaMap<'a> { entries: &'a mut [Option<Vma>], len: usize }

impl<'a> VmaMap<'a> {
    pub fn new(entries: &'a mut [Option<Vma>]) -> Self {
        entries.fill(None);
        Self { entries, len: 0 }
    }

    pub const fn len(&self) -> usize { self.len }
    pub const fn is_empty(&self) -> bool { self.len == 0 }

    pub fn insert(&mut self, vma: Vma) -> Result<(), VmaError> {
        if vma.start >= vma.end { return Err(VmaError::InvalidRange); }
        if !vma.flags.is_valid() { return Err(VmaError::InvalidFlags); }
        if vma.flags.contains(VmaFlags::WRITE) && vma.flags.contains(VmaFlags::EXECUTE) {
            return Err(VmaError::WriteExecute);
        }
        if self.len == self.entries.len() { return Err(VmaError::Full); }

        let mut pos = 0;
        while pos < self.len {
            let current = self.entries[pos].expect("VMA map invariant");
            if vma.start < current.end && current.start < vma.end { return Err(VmaError::Overlap); }
            if vma.start < current.start { break; }
            pos += 1;
        }
        for i in (pos..self.len).rev() { self.entries[i + 1] = self.entries[i]; }
        self.entries[pos] = Some(vma);
        self.len += 1;
        Ok(())
    }

    pub fn find(&self, address: u64) -> Result<Vma, VmaError> {
        for entry in self.entries[..self.len].iter().flatten() {
            if address >= entry.start && address < entry.end { return Ok(*entry); }
        }
        Err(VmaError::NotFound)
    }

    pub fn remove(&mut self, start: u64) -> Result<Vma, VmaError> {
        let pos = self.entries[..self.len].iter().position(|e| e.map(|v| v.start) == Some(start))
            .ok_or(VmaError::NotFound)?;
        let removed = self.entries[pos].take().ok_or(VmaError::NotFound)?;
        for i in pos..self.len - 1 { self.entries[i] = self.entries[i + 1]; }
        self.len -= 1;
        self.entries[self.len] = None;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn region(start: u64, end: u64) -> Vma {
        Vma { start, end, flags: VmaFlags::READ.union(VmaFlags::USER),
            kind: VmaKind::Anonymous, _reserved: [0; 3], backing_id: 0, backing_offset: 0 }
    }
    #[test]
    fn inserts_sorted_and_finds_regions() {
        let mut slots = [None; 4];
        let mut map = VmaMap::new(&mut slots);
        map.insert(region(0x3000, 0x4000)).unwrap();
        map.insert(region(0x1000, 0x2000)).unwrap();
        assert_eq!(map.find(0x1800).unwrap().start, 0x1000);
        assert_eq!(map.find(0x2500), Err(VmaError::NotFound));
    }
    #[test]
    fn rejects_overlap_and_wx() {
        let mut slots = [None; 4];
        let mut map = VmaMap::new(&mut slots);
        map.insert(region(0x1000, 0x3000)).unwrap();
        assert_eq!(map.insert(region(0x2000, 0x4000)), Err(VmaError::Overlap));
        let mut wx = region(0x4000, 0x5000);
        wx.flags = wx.flags.union(VmaFlags::WRITE).union(VmaFlags::EXECUTE);
        assert_eq!(map.insert(wx), Err(VmaError::WriteExecute));
    }
}
