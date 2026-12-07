#![no_std]
//! Modelo inicial de capabilities. Uma capability é um identificador opaco
//! associado a direitos; validação e tabela de objetos pertencem ao kernel.

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct CapabilityId(pub u64);

impl CapabilityId {
    pub const INVALID: Self = Self(0);
    pub const fn is_valid(self) -> bool { self.0 != 0 }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rights(pub u64);

impl Rights {
    pub const NONE: Self = Self(0);
    pub const READ: Self = Self(1 << 0);
    pub const WRITE: Self = Self(1 << 1);
    pub const EXECUTE: Self = Self(1 << 2);
    pub const DUPLICATE: Self = Self(1 << 3);
    pub const TRANSFER: Self = Self(1 << 4);
    pub const WAIT: Self = Self(1 << 5);
    pub const SIGNAL: Self = Self(1 << 6);
    pub const MAP: Self = Self(1 << 7);
    pub const CONTROL: Self = Self(1 << 8);
    pub const ALL_DEFINED: Self = Self((1 << 9) - 1);

    pub const fn contains(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
    pub const fn is_valid(self) -> bool {
        (self.0 & !Self::ALL_DEFINED.0) == 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CapabilityDescriptor {
    pub id: CapabilityId,
    pub rights: Rights,
    pub object_type: u32,
    pub flags: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rights_combine_and_check() {
        let r = Rights::READ.union(Rights::WRITE);
        assert!(r.contains(Rights::READ));
        assert!(r.contains(Rights::WRITE));
        assert!(!r.contains(Rights::EXECUTE));
    }
    #[test]
    fn unknown_rights_are_rejected() {
        assert!(!Rights(1 << 63).is_valid());
        assert!(Rights::ALL_DEFINED.is_valid());
    }
    #[test]
    fn descriptor_layout_is_fixed() {
        assert_eq!(core::mem::size_of::<CapabilityDescriptor>(), 24);
    }
}
