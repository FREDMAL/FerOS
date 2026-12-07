//! Copy-on-write bookkeeping primitives. Physical page copying and mapping
//! replacement must be performed by the VMM/backend with correct synchronization.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CowError { ZeroReferences, Overflow, NotShared }

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageRefCount(pub u32);

impl PageRefCount {
    pub const fn new() -> Self { Self(1) }
    pub fn acquire(&mut self) -> Result<(), CowError> {
        if self.0 == 0 { return Err(CowError::ZeroReferences); }
        self.0 = self.0.checked_add(1).ok_or(CowError::Overflow)?;
        Ok(())
    }
    pub fn release(&mut self) -> Result<bool, CowError> {
        if self.0 == 0 { return Err(CowError::ZeroReferences); }
        self.0 -= 1;
        Ok(self.0 == 0)
    }
    pub const fn is_shared(&self) -> bool { self.0 > 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_count_tracks_sharing() {
        let mut refs = PageRefCount::new();
        refs.acquire().unwrap();
        assert!(refs.is_shared());
        assert_eq!(refs.release(), Ok(false));
        assert_eq!(refs.release(), Ok(true));
    }
}
