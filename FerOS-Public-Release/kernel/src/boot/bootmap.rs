//! Snapshot somente-leitura do mapa Multiboot2 do boot, disponibilizado ao Monitor.
//! A copia e feita uma unica vez antes de iniciar processos; a syscall apenas consulta.
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const MAX_ENTRIES: usize = 64;
pub const MAX_UNKNOWN: usize = 8;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry { pub base: u64, pub len: u64, pub kind: u32 }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnknownEntry { pub index: u32, pub base: u64, pub len: u64, pub kind: u32, pub reserved: u32, pub entry_size: u32 }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Audit { pub tags: u32, pub entry_size: u32, pub version: u32, pub entries: u32, pub trailing_bytes: u32, pub unknown_entries: u32, pub unknown_bytes: u64 }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EfiAudit { pub tags: u32, pub boot_services_tags: u32, pub descriptor_size: u32, pub descriptor_version: u32, pub descriptors: u32, pub trailing_bytes: u32, pub malformed_tags: u32, pub intersecting: u32, pub first_intersection_type: u32, pub first_intersection_start: u64, pub first_intersection_end: u64, pub first_intersection_attributes: u64 }

static EFI_TAGS: AtomicU32 = AtomicU32::new(0);
static EFI_BS_TAGS: AtomicU32 = AtomicU32::new(0);
static EFI_DESC_SIZE: AtomicU32 = AtomicU32::new(0);
static EFI_DESC_VERSION: AtomicU32 = AtomicU32::new(0);
static EFI_DESCRIPTORS: AtomicU32 = AtomicU32::new(0);
static EFI_TRAILING: AtomicU32 = AtomicU32::new(0);
static EFI_MALFORMED: AtomicU32 = AtomicU32::new(0);
static EFI_INTERSECTING: AtomicU32 = AtomicU32::new(0);
static EFI_FIRST_TYPE: AtomicU32 = AtomicU32::new(0);
static EFI_FIRST_START: AtomicU64 = AtomicU64::new(0);
static EFI_FIRST_END: AtomicU64 = AtomicU64::new(0);
static EFI_FIRST_ATTRIBUTES: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static BASE: [AtomicU64; MAX_ENTRIES] = [const { AtomicU64::new(0) }; MAX_ENTRIES];
static LEN: [AtomicU64; MAX_ENTRIES] = [const { AtomicU64::new(0) }; MAX_ENTRIES];
static KIND: [AtomicU32; MAX_ENTRIES] = [const { AtomicU32::new(0) }; MAX_ENTRIES];
static AUDIT_TAGS: AtomicU32 = AtomicU32::new(0);
static AUDIT_ENTRY_SIZE: AtomicU32 = AtomicU32::new(0);
static AUDIT_VERSION: AtomicU32 = AtomicU32::new(0);
static AUDIT_ENTRIES: AtomicU32 = AtomicU32::new(0);
static AUDIT_TRAILING: AtomicU32 = AtomicU32::new(0);
static AUDIT_UNKNOWN_ENTRIES: AtomicU32 = AtomicU32::new(0);
static AUDIT_UNKNOWN_BYTES: AtomicU64 = AtomicU64::new(0);
static UNKNOWN_COUNT: AtomicUsize = AtomicUsize::new(0);
static UNKNOWN_INDEX: [AtomicU32; MAX_UNKNOWN] = [const { AtomicU32::new(0) }; MAX_UNKNOWN];
static UNKNOWN_BASE: [AtomicU64; MAX_UNKNOWN] = [const { AtomicU64::new(0) }; MAX_UNKNOWN];
static UNKNOWN_LEN: [AtomicU64; MAX_UNKNOWN] = [const { AtomicU64::new(0) }; MAX_UNKNOWN];
static UNKNOWN_KIND: [AtomicU32; MAX_UNKNOWN] = [const { AtomicU32::new(0) }; MAX_UNKNOWN];
static UNKNOWN_RESERVED: [AtomicU32; MAX_UNKNOWN] = [const { AtomicU32::new(0) }; MAX_UNKNOWN];
static UNKNOWN_ESIZE: [AtomicU32; MAX_UNKNOWN] = [const { AtomicU32::new(0) }; MAX_UNKNOWN];

pub fn init(info: Option<&[u8]>) {
    COUNT.store(0, Ordering::Release);
    UNKNOWN_COUNT.store(0, Ordering::Release);
    for a in [&AUDIT_TAGS, &AUDIT_ENTRY_SIZE, &AUDIT_VERSION, &AUDIT_ENTRIES, &AUDIT_TRAILING, &AUDIT_UNKNOWN_ENTRIES] { a.store(0, Ordering::Relaxed); }
    AUDIT_UNKNOWN_BYTES.store(0, Ordering::Relaxed);
    for a in [&EFI_TAGS, &EFI_BS_TAGS, &EFI_DESC_SIZE, &EFI_DESC_VERSION, &EFI_DESCRIPTORS, &EFI_TRAILING, &EFI_MALFORMED, &EFI_INTERSECTING, &EFI_FIRST_TYPE] { a.store(0, Ordering::Relaxed); }
    EFI_FIRST_START.store(0, Ordering::Relaxed); EFI_FIRST_END.store(0, Ordering::Relaxed); EFI_FIRST_ATTRIBUTES.store(0, Ordering::Relaxed);
    let Some(info) = info else { return; };
    // C3.84: snapshot inclui Attributes do descritor que intersecta o alvo.
    let e = crate::boot::mbinfo::efi_mmap_audit(info, 0x8bcde000, 0x200000);
    EFI_TAGS.store(e.tags, Ordering::Relaxed); EFI_BS_TAGS.store(e.boot_services_tags, Ordering::Relaxed);
    EFI_DESC_SIZE.store(e.descriptor_size, Ordering::Relaxed); EFI_DESC_VERSION.store(e.descriptor_version, Ordering::Relaxed);
    EFI_DESCRIPTORS.store(e.descriptors, Ordering::Relaxed); EFI_TRAILING.store(e.trailing_bytes, Ordering::Relaxed);
    EFI_MALFORMED.store(e.malformed_tags, Ordering::Relaxed); EFI_INTERSECTING.store(e.intersecting, Ordering::Relaxed);
    EFI_FIRST_TYPE.store(e.first_intersection_type, Ordering::Relaxed); EFI_FIRST_START.store(e.first_intersection_start, Ordering::Relaxed);
    EFI_FIRST_END.store(e.first_intersection_end, Ordering::Relaxed); EFI_FIRST_ATTRIBUTES.store(e.first_intersection_attributes, Ordering::Relaxed);
    if let Some(a) = crate::boot::mbinfo::mmap_audit(info) {
        AUDIT_TAGS.store(a.tags.min(u32::MAX as usize) as u32, Ordering::Relaxed);
        AUDIT_ENTRY_SIZE.store(a.entry_size, Ordering::Relaxed);
        AUDIT_VERSION.store(a.version, Ordering::Relaxed);
        AUDIT_ENTRIES.store(a.entries.min(u32::MAX as usize) as u32, Ordering::Relaxed);
        AUDIT_TRAILING.store(a.trailing_bytes.min(u32::MAX as usize) as u32, Ordering::Relaxed);
        AUDIT_UNKNOWN_ENTRIES.store(a.unknown_entries.min(u32::MAX as usize) as u32, Ordering::Relaxed);
        AUDIT_UNKNOWN_BYTES.store(a.unknown_bytes, Ordering::Relaxed);
    }
    let mut unknown = [crate::boot::mbinfo::MmapUnknownEntry::default(); MAX_UNKNOWN];
    let un = crate::boot::mbinfo::mmap_unknown_entries(info, &mut unknown).min(MAX_UNKNOWN);
    for (i, e) in unknown[..un].iter().copied().enumerate() {
        UNKNOWN_INDEX[i].store(e.index, Ordering::Relaxed); UNKNOWN_BASE[i].store(e.base, Ordering::Relaxed);
        UNKNOWN_LEN[i].store(e.len, Ordering::Relaxed); UNKNOWN_KIND[i].store(e.kind, Ordering::Relaxed);
        UNKNOWN_RESERVED[i].store(e.reserved, Ordering::Relaxed); UNKNOWN_ESIZE[i].store(e.entry_size, Ordering::Relaxed);
    }
    UNKNOWN_COUNT.store(un, Ordering::Release);
    let mut tmp = [(0u64, 0u64, 0u32); MAX_ENTRIES];
    let n = crate::boot::mbinfo::mmap_entries(info, &mut tmp).min(MAX_ENTRIES);
    for (i, (base, len, kind)) in tmp[..n].iter().copied().enumerate() {
        BASE[i].store(base, Ordering::Relaxed);
        LEN[i].store(len, Ordering::Relaxed);
        KIND[i].store(kind, Ordering::Relaxed);
    }
    COUNT.store(n, Ordering::Release);
}

pub fn count() -> usize { COUNT.load(Ordering::Acquire) }
pub fn audit() -> Audit { Audit {
    tags: AUDIT_TAGS.load(Ordering::Acquire), entry_size: AUDIT_ENTRY_SIZE.load(Ordering::Relaxed),
    version: AUDIT_VERSION.load(Ordering::Relaxed), entries: AUDIT_ENTRIES.load(Ordering::Relaxed),
    trailing_bytes: AUDIT_TRAILING.load(Ordering::Relaxed), unknown_entries: AUDIT_UNKNOWN_ENTRIES.load(Ordering::Relaxed),
    unknown_bytes: AUDIT_UNKNOWN_BYTES.load(Ordering::Relaxed),
} }
pub fn get(index: usize) -> Option<Entry> {
    if index >= count() { return None; }
    Some(Entry {
        base: BASE[index].load(Ordering::Relaxed),
        len: LEN[index].load(Ordering::Relaxed),
        kind: KIND[index].load(Ordering::Relaxed),
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test]
    fn empty_snapshot_is_safe() { init(None); assert_eq!(count(), 0); assert_eq!(get(0), None); }
}

pub fn unknown_count() -> usize { UNKNOWN_COUNT.load(Ordering::Acquire) }
pub fn unknown_get(index: usize) -> Option<UnknownEntry> {
    if index >= unknown_count() { return None; }
    Some(UnknownEntry { index: UNKNOWN_INDEX[index].load(Ordering::Relaxed), base: UNKNOWN_BASE[index].load(Ordering::Relaxed),
        len: UNKNOWN_LEN[index].load(Ordering::Relaxed), kind: UNKNOWN_KIND[index].load(Ordering::Relaxed),
        reserved: UNKNOWN_RESERVED[index].load(Ordering::Relaxed), entry_size: UNKNOWN_ESIZE[index].load(Ordering::Relaxed) })
}

pub fn efi_audit() -> EfiAudit { EfiAudit {
    tags: EFI_TAGS.load(Ordering::Acquire), boot_services_tags: EFI_BS_TAGS.load(Ordering::Relaxed),
    descriptor_size: EFI_DESC_SIZE.load(Ordering::Relaxed), descriptor_version: EFI_DESC_VERSION.load(Ordering::Relaxed),
    descriptors: EFI_DESCRIPTORS.load(Ordering::Relaxed), trailing_bytes: EFI_TRAILING.load(Ordering::Relaxed),
    malformed_tags: EFI_MALFORMED.load(Ordering::Relaxed), intersecting: EFI_INTERSECTING.load(Ordering::Relaxed),
    first_intersection_type: EFI_FIRST_TYPE.load(Ordering::Relaxed), first_intersection_start: EFI_FIRST_START.load(Ordering::Relaxed),
    first_intersection_end: EFI_FIRST_END.load(Ordering::Relaxed), first_intersection_attributes: EFI_FIRST_ATTRIBUTES.load(Ordering::Relaxed),
} }
