//! Tabela de partições GPT: MBR protetivo, cabeçalho e entradas primários e de reserva, com CRC32.
use crate::crc::crc32;
use crate::layout::Layout;
use crate::Block;
use alloc::{string::String, vec, vec::Vec};

/// GUID no formato de disco (os três primeiros campos em little-endian, como o UEFI grava).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// A partir do texto "XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX".
    pub const fn from_str_const(s: &str) -> Guid {
        let b = s.as_bytes();
        const fn h(c: u8) -> u8 { match c { b'0'..=b'9' => c - b'0', b'a'..=b'f' => c - b'a' + 10, b'A'..=b'F' => c - b'A' + 10, _ => panic!("guid") } }
        const fn byte(b: &[u8], i: usize) -> u8 { h(b[i]) << 4 | h(b[i + 1]) }
        let mut g = [0u8; 16];
        // 4 bytes LE
        g[0] = byte(b, 6); g[1] = byte(b, 4); g[2] = byte(b, 2); g[3] = byte(b, 0);
        g[4] = byte(b, 11); g[5] = byte(b, 9);
        g[6] = byte(b, 16); g[7] = byte(b, 14);
        g[8] = byte(b, 19); g[9] = byte(b, 21);
        let mut i = 0;
        while i < 6 { g[10 + i] = byte(b, 24 + i * 2); i += 1; }
        Guid(g)
    }
    /// GUID aleatório (versão 4) a partir de 16 bytes de entropia.
    pub fn random(mut seed: [u8; 16]) -> Guid {
        seed[7] = (seed[7] & 0x0F) | 0x40;
        seed[8] = (seed[8] & 0x3F) | 0x80;
        Guid(seed)
    }
}

/// Partição de sistema EFI.
pub const ESP_TYPE: Guid = Guid::from_str_const("C12A7328-F81F-11D2-BA4B-00A0C93EC93B");
/// Dados do FerOS (NextFS). GUID próprio do FerOS.
pub const FEROS_DATA_TYPE: Guid = Guid::from_str_const("4665726F-5300-4E58-8E46-534E45585446");

pub const ENTRIES: u32 = 128;
pub const ENTRY_SIZE: u32 = 128;
const ENTRY_SECTORS: u64 = (ENTRIES * ENTRY_SIZE) as u64 / 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry { pub type_guid: Guid, pub guid: Guid, pub first: u64, pub last: u64, pub name: String }
impl Entry { pub fn len(&self) -> u64 { self.last + 1 - self.first } }

fn entry_bytes(e: &Entry) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..16].copy_from_slice(&e.type_guid.0);
    b[16..32].copy_from_slice(&e.guid.0);
    b[32..40].copy_from_slice(&e.first.to_le_bytes());
    b[40..48].copy_from_slice(&e.last.to_le_bytes());
    for (i, u) in e.name.encode_utf16().take(36).enumerate() { b[56 + i * 2..58 + i * 2].copy_from_slice(&u.to_le_bytes()); }
    b
}

fn header(total: u64, current: u64, backup: u64, entries_lba: u64, last_usable: u64, disk: Guid, entries_crc: u32) -> Vec<u8> {
    let mut h = vec![0u8; 512];
    h[0..8].copy_from_slice(b"EFI PART");
    h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[12..16].copy_from_slice(&92u32.to_le_bytes());
    h[24..32].copy_from_slice(&current.to_le_bytes());
    h[32..40].copy_from_slice(&backup.to_le_bytes());
    h[40..48].copy_from_slice(&34u64.to_le_bytes());
    h[48..56].copy_from_slice(&last_usable.to_le_bytes());
    h[56..72].copy_from_slice(&disk.0);
    h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
    h[80..84].copy_from_slice(&ENTRIES.to_le_bytes());
    h[84..88].copy_from_slice(&ENTRY_SIZE.to_le_bytes());
    h[88..92].copy_from_slice(&entries_crc.to_le_bytes());
    let _ = total;
    let c = crc32(&h[..92]);
    h[16..20].copy_from_slice(&c.to_le_bytes());
    h
}

/// Apaga assinaturas antigas: setores 0..34 (MBR/GPT) e os 33 do fim (GPT de reserva).
pub fn wipe(b: &mut dyn Block) -> Result<(), String> {
    let total = b.blocks();
    let z = vec![0u8; 34 * 512];
    b.write(0, &z)?;
    b.write(total - 33, &z[..33 * 512])?;
    Ok(())
}

/// Grava o GPT completo do `layout`.
pub fn write(b: &mut dyn Block, layout: &Layout, disk: Guid, esp: Guid, data: Guid) -> Result<Vec<Entry>, String> {
    let total = layout.total;
    if b.blocks() != total { return Err("tamanho do disco mudou".into()); }
    let parts = vec![
        Entry { type_guid: ESP_TYPE, guid: esp, first: layout.esp.start, last: layout.esp.end() - 1, name: "EFI".into() },
        Entry { type_guid: FEROS_DATA_TYPE, guid: data, first: layout.data.start, last: layout.data.end() - 1, name: "FerOS".into() },
    ];
    let mut table = vec![0u8; (ENTRIES * ENTRY_SIZE) as usize];
    for (i, e) in parts.iter().enumerate() { table[i * 128..(i + 1) * 128].copy_from_slice(&entry_bytes(e)); }
    let ecrc = crc32(&table);
    // MBR protetivo
    let mut mbr = vec![0u8; 512];
    mbr[446 + 1] = 0x00; mbr[446 + 2] = 0x02; // CHS 0/0/2
    mbr[446 + 4] = 0xEE;
    mbr[446 + 5] = 0xFF; mbr[446 + 6] = 0xFF; mbr[446 + 7] = 0xFF;
    mbr[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    mbr[446 + 12..446 + 16].copy_from_slice(&((total - 1).min(0xFFFF_FFFF) as u32).to_le_bytes());
    mbr[510] = 0x55; mbr[511] = 0xAA;
    b.write(0, &mbr)?;
    b.write(1, &header(total, 1, total - 1, 2, layout.last_usable, disk, ecrc))?;
    b.write(2, &table)?;
    b.write(total - 1 - ENTRY_SECTORS, &table)?;
    b.write(total - 1, &header(total, total - 1, 1, total - 1 - ENTRY_SECTORS, layout.last_usable, disk, ecrc))?;
    Ok(parts)
}

/// Lê o GPT (cabeçalho primário, ou o de reserva se o primário estiver ruim) conferindo os CRCs.
pub fn read(b: &mut dyn Block) -> Option<Vec<Entry>> {
    let total = b.blocks();
    for lba in [1u64, total.checked_sub(1)?] {
        let mut h = Vec::new();
        if b.read(lba, 1, &mut h).is_err() || h.len() < 512 || &h[0..8] != b"EFI PART" { continue; }
        let mut hc = h[..92].to_vec();
        let stored = u32::from_le_bytes(hc[16..20].try_into().ok()?);
        hc[16..20].fill(0);
        if crc32(&hc) != stored { continue; }
        let entries_lba = u64::from_le_bytes(h[72..80].try_into().ok()?);
        let (n, size) = (u32::from_le_bytes(h[80..84].try_into().ok()?), u32::from_le_bytes(h[84..88].try_into().ok()?));
        if size < 128 || n == 0 || n > 1024 { continue; }
        let sectors = ((n as u64 * size as u64) + 511) / 512;
        let mut t = Vec::new();
        if b.read(entries_lba, sectors as u32, &mut t).is_err() { continue; }
        if crc32(&t[..(n * size) as usize]) != u32::from_le_bytes(h[88..92].try_into().ok()?) { continue; }
        let mut out = Vec::new();
        for i in 0..n as usize {
            let e = &t[i * size as usize..i * size as usize + 128];
            let ty: [u8; 16] = e[0..16].try_into().ok()?;
            if ty == [0; 16] { continue; }
            let units: Vec<u16> = e[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            out.push(Entry {
                type_guid: Guid(ty), guid: Guid(e[16..32].try_into().ok()?),
                first: u64::from_le_bytes(e[32..40].try_into().ok()?), last: u64::from_le_bytes(e[40..48].try_into().ok()?),
                name: char::decode_utf16(units).map(|r| r.unwrap_or('?')).collect(),
            });
        }
        return Some(out);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::SparseDisk;

    #[test]
    fn written_table_reads_back_and_fatcore_agrees() {
        let total = 4 * 1024 * 1024; // 2 GiB
        let mut d = SparseDisk::new(total);
        let l = crate::layout::plan(total).unwrap();
        let parts = write(&mut d, &l, Guid::random([1; 16]), Guid::random([2; 16]), Guid::random([3; 16])).unwrap();
        assert_eq!(read(&mut d).unwrap(), parts);
        // o leitor de partições que o Fer ja usa para pendrives enxerga as mesmas duas
        let p = fatcore::part::partitions(&mut d);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].start, p[0].len), (l.esp.start, l.esp.len));
        assert_eq!(p[0].gpt_type, Some(ESP_TYPE.0));
        assert_eq!(p[1].gpt_type, Some(FEROS_DATA_TYPE.0));
        // primario estragado: le pelo de reserva
        d.write(1, &[0u8; 512]).unwrap();
        assert_eq!(read(&mut d).unwrap(), parts);
        wipe(&mut d).unwrap();
        assert_eq!(read(&mut d), None);
    }

    #[test]
    fn esp_guid_text_matches_the_uefi_spec_bytes() {
        assert_eq!(ESP_TYPE.0, [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B]);
        let g = Guid::random([0xFF; 16]);
        assert_eq!(g.0[7] >> 4, 4);
        assert_eq!(g.0[8] >> 6, 2);
    }
}
