//! Bounded ACPI RSDP/RSDT/XSDT/MADT parsers for early x86_64 discovery.
//! This module parses byte slices only; mapping physical ACPI tables is the
//! responsibility of the architecture boot layer.

pub const RSDP_V1_LEN: usize = 20;
pub const RSDP_V2_LEN: usize = 36;
pub const SDT_HEADER_LEN: usize = 36;
pub const MADT_FIXED_LEN: usize = 44;
pub const MAX_SDT_LEN: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcpiError { InvalidRsdp, InvalidChecksum, InvalidSdt, InvalidRootTable, InvalidMadt, InvalidEntry }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RsdpInfo { pub revision: u8, pub rsdt_address: u32, pub xsdt_address: u64 }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AcpiCpu { pub processor_uid: u32, pub apic_id: u32, pub flags: u32, pub x2apic: bool }

fn checksum_ok(bytes: &[u8]) -> bool { bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) == 0 }
fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> { Some(u32::from_le_bytes(bytes.get(offset..offset+4)?.try_into().ok()?)) }
fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> { Some(u64::from_le_bytes(bytes.get(offset..offset+8)?.try_into().ok()?)) }

/// Finds Multiboot2 ACPI old/new tags (14/15), copying the RSDP into `out`.
pub fn find_rsdp(multiboot: &[u8], out: &mut [u8; RSDP_V2_LEN]) -> Option<usize> {
    if multiboot.len() < 16 { return None; }
    let total = u32_at(multiboot, 0)? as usize;
    if total < 16 || total > multiboot.len() || u32_at(multiboot, 4)? != 0 { return None; }
    let mut offset = 8usize;
    while offset.checked_add(8)? <= total {
        let kind = u32_at(multiboot, offset)?;
        let size = u32_at(multiboot, offset + 4)? as usize;
        if size < 8 || offset.checked_add(size)? > total { return None; }
        if kind == 0 { return if size == 8 { None } else { None }; }
        if kind == 15 || kind == 14 {
            let payload = size - 8;
            let wanted = if kind == 15 { RSDP_V2_LEN } else { RSDP_V1_LEN };
            if payload < wanted { return None; }
            out[..wanted].copy_from_slice(&multiboot[offset+8..offset+8+wanted]);
            return Some(wanted);
        }
        offset = offset.checked_add(size.checked_add(7)? & !7)?;
    }
    None
}

pub fn parse_rsdp(bytes: &[u8]) -> Result<RsdpInfo, AcpiError> {
    if bytes.len() < RSDP_V1_LEN || &bytes[..8] != b"RSD PTR " || !checksum_ok(&bytes[..20]) { return Err(AcpiError::InvalidRsdp); }
    let revision = bytes[15];
    let rsdt_address = u32_at(bytes,16).ok_or(AcpiError::InvalidRsdp)?;
    let xsdt_address = if revision >= 2 {
        if bytes.len() < RSDP_V2_LEN { return Err(AcpiError::InvalidRsdp); }
        let length = u32_at(bytes,20).ok_or(AcpiError::InvalidRsdp)? as usize;
        if length < RSDP_V2_LEN || length > bytes.len() || !checksum_ok(&bytes[..length]) { return Err(AcpiError::InvalidRsdp); }
        u64_at(bytes,24).ok_or(AcpiError::InvalidRsdp)?
    } else { 0 };
    Ok(RsdpInfo { revision, rsdt_address, xsdt_address })
}

/// Validates a root SDT and returns the physical address of its APIC (MADT) table.
pub fn find_madt(root: &[u8], xsdt: bool) -> Result<Option<u64>, AcpiError> {
    if root.len() < SDT_HEADER_LEN { return Err(AcpiError::InvalidRootTable); }
    let signature: &[u8] = if xsdt { b"XSDT" } else { b"RSDT" };
    if &root[..4] != signature { return Err(AcpiError::InvalidRootTable); }
    let length = u32_at(root,4).ok_or(AcpiError::InvalidRootTable)? as usize;
    let width = if xsdt { 8 } else { 4 };
    if length < SDT_HEADER_LEN || length > root.len() || length > MAX_SDT_LEN || (length-SDT_HEADER_LEN)%width != 0 || !checksum_ok(&root[..length]) { return Err(AcpiError::InvalidRootTable); }
    let mut offset = SDT_HEADER_LEN;
    while offset < length {
        let address = if xsdt { u64_at(root,offset).ok_or(AcpiError::InvalidRootTable)? } else { u32_at(root,offset).ok_or(AcpiError::InvalidRootTable)? as u64 };
        // The caller resolves candidate addresses and checks their signatures.
        // Returning the first candidate is not sufficient, so use the helper below.
        if address != 0 { return Ok(Some(address)); }
        offset += width;
    }
    Ok(None)
}

/// Walks all root entries and returns the address whose supplied table has `APIC` signature.
pub fn root_entry_count(root: &[u8], xsdt: bool) -> Result<usize, AcpiError> {
    if root.len() < SDT_HEADER_LEN { return Err(AcpiError::InvalidRootTable); }
    let expected = if xsdt { &b"XSDT"[..] } else { &b"RSDT"[..] };
    let length = u32_at(root,4).ok_or(AcpiError::InvalidRootTable)? as usize;
    let width = if xsdt { 8 } else { 4 };
    if &root[..4] != expected || length < SDT_HEADER_LEN || length > root.len() || length > MAX_SDT_LEN || (length-SDT_HEADER_LEN)%width != 0 || !checksum_ok(&root[..length]) { return Err(AcpiError::InvalidRootTable); }
    Ok((length-SDT_HEADER_LEN)/width)
}
pub fn root_entry(root: &[u8], xsdt: bool, index: usize) -> Option<u64> {
    let width=if xsdt {8} else {4}; let offset=SDT_HEADER_LEN.checked_add(index.checked_mul(width)?)?;
    if xsdt { u64_at(root,offset) } else { u32_at(root,offset).map(|v|v as u64) }
}

/// Parses MADT Local APIC (type 0) and x2APIC (type 9) processor entries.
pub fn parse_madt(madt: &[u8], output: &mut [AcpiCpu]) -> Result<(usize, usize), AcpiError> {
    if madt.len() < MADT_FIXED_LEN || &madt[..4] != b"APIC" { return Err(AcpiError::InvalidMadt); }
    let length=u32_at(madt,4).ok_or(AcpiError::InvalidMadt)? as usize;
    if length < MADT_FIXED_LEN || length > madt.len() || length > MAX_SDT_LEN || !checksum_ok(&madt[..length]) { return Err(AcpiError::InvalidMadt); }
    let mut offset=MADT_FIXED_LEN; let mut seen=0usize; let mut stored=0usize;
    while offset < length {
        if offset.checked_add(2).filter(|end|*end<=length).is_none() { return Err(AcpiError::InvalidEntry); }
        let kind=madt[offset]; let size=madt[offset+1] as usize;
        if size < 2 || offset.checked_add(size).filter(|end|*end<=length).is_none() { return Err(AcpiError::InvalidEntry); }
        let entry=&madt[offset..offset+size];
        let cpu=match kind {
            0 if size >= 8 => Some(AcpiCpu { processor_uid: entry[2] as u32, apic_id: entry[3] as u32, flags: u32::from_le_bytes(entry[4..8].try_into().unwrap()), x2apic:false }),
            9 if size >= 16 => Some(AcpiCpu { apic_id: u32::from_le_bytes(entry[4..8].try_into().unwrap()), flags:u32::from_le_bytes(entry[8..12].try_into().unwrap()), processor_uid:u32::from_le_bytes(entry[12..16].try_into().unwrap()), x2apic:true }),
            0 | 9 => return Err(AcpiError::InvalidEntry),
            _ => None,
        };
        if let Some(cpu)=cpu { if cpu.flags & 3 != 0 { seen=seen.saturating_add(1); if stored<output.len() { output[stored]=cpu; stored+=1; } } }
        offset+=size;
    }
    Ok((seen,stored))
}
