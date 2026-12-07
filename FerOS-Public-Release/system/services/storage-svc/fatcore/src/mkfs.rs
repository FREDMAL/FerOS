//! C17: formatador FAT32 de verdade (antes so existia o dos testes). Usado pelo Instalador para a particao EFI:
//! setor de boot + copia (6), FSInfo + copia (7), as duas FATs zeradas e o diretorio raiz (cluster 2) vazio.
//! Tudo sobre [`Block`], entao o mesmo codigo formata o disco ATA/USB real e a imagem na memoria dos testes.
use crate::{Block, FsError, Res};
use alloc::vec;

/// Menor numero de clusters que um volume precisa ter para ser FAT32 (abaixo disso o padrao manda ler como FAT16).
pub const FAT32_MIN_CLUSTERS: u64 = 65_525;
const RESERVED: u64 = 32;
const ZERO_CHUNK: u64 = 128; // setores por escrita de zeros (64 KiB)

/// Geometria escolhida para um volume FAT32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fat32Geometry {
    pub sectors_per_cluster: u8,
    pub sectors_per_fat: u64,
    pub clusters: u64,
}

/// Escolhe o cluster: 4 KiB (8 setores) quando o volume comporta, senao o maior que ainda deixa >= 65525 clusters.
pub fn fat32_geometry(len: u64) -> Option<Fat32Geometry> {
    for spc in [8u64, 4, 2, 1] {
        if len <= RESERVED + 2 { return None; }
        // sectors_per_fat: cada setor de FAT guarda 128 entradas; resolve len = rsv + 2*spf + clusters*spc
        let mut spf = 1u64;
        loop {
            let data = len.checked_sub(RESERVED + 2 * spf)?;
            let clusters = data / spc;
            if spf * 128 >= clusters + 2 { break; }
            spf += 1;
        }
        let clusters = (len - RESERVED - 2 * spf) / spc;
        if clusters >= FAT32_MIN_CLUSTERS && clusters < 0x0FFF_FFF5 {
            return Some(Fat32Geometry { sectors_per_cluster: spc as u8, sectors_per_fat: spf, clusters });
        }
    }
    None
}

fn zero(b: &mut dyn Block, lba: u64, count: u64) -> Res<()> {
    let z = vec![0u8; (ZERO_CHUNK * 512) as usize];
    let mut done = 0;
    while done < count {
        let n = (count - done).min(ZERO_CHUNK);
        b.write(lba + done, &z[..(n * 512) as usize]).map_err(FsError::Io)?;
        done += n;
    }
    Ok(())
}

/// Formata FAT32 em `start..start+len` (setores de 512 bytes do dispositivo). `volume_id` vai no setor de boot.
pub fn format_fat32(b: &mut dyn Block, start: u64, len: u64, label: &str, volume_id: u32) -> Res<Fat32Geometry> {
    if b.block_size() != 512 { return Err(FsError::Corrupt("setor diferente de 512 bytes")); }
    if start + len > b.blocks() { return Err(FsError::Io("volume alem do fim do disco".into())); }
    let g = fat32_geometry(len).ok_or(FsError::NoSpace)?;
    let spf = g.sectors_per_fat;
    // reservados + FATs zerados (o disco pode ter lixo de outro sistema)
    zero(b, start, RESERVED + 2 * spf)?;
    let mut s = vec![0u8; 512];
    s[0] = 0xEB; s[1] = 0x58; s[2] = 0x90;
    s[3..11].copy_from_slice(b"FEROS1.0");
    s[11..13].copy_from_slice(&512u16.to_le_bytes());
    s[13] = g.sectors_per_cluster;
    s[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    s[16] = 2;
    s[21] = 0xF8;
    s[24..26].copy_from_slice(&63u16.to_le_bytes());
    s[26..28].copy_from_slice(&255u16.to_le_bytes());
    s[28..32].copy_from_slice(&(start as u32).to_le_bytes());
    s[32..36].copy_from_slice(&(len as u32).to_le_bytes());
    s[36..40].copy_from_slice(&(spf as u32).to_le_bytes());
    s[44..48].copy_from_slice(&2u32.to_le_bytes()); // raiz no cluster 2
    s[48..50].copy_from_slice(&1u16.to_le_bytes()); // FSInfo
    s[50..52].copy_from_slice(&6u16.to_le_bytes()); // copia do setor de boot
    s[64] = 0x80;
    s[66] = 0x29;
    s[67..71].copy_from_slice(&volume_id.to_le_bytes());
    let mut lb = [b' '; 11];
    for (i, c) in label.bytes().filter(|c| c.is_ascii_graphic() || *c == b' ').take(11).enumerate() { lb[i] = c.to_ascii_uppercase(); }
    s[71..82].copy_from_slice(&lb);
    s[82..90].copy_from_slice(b"FAT32   ");
    s[510] = 0x55; s[511] = 0xAA;
    b.write(start, &s).map_err(FsError::Io)?;
    b.write(start + 6, &s).map_err(FsError::Io)?;
    let mut fi = vec![0u8; 512];
    fi[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
    fi[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
    fi[488..492].copy_from_slice(&((g.clusters - 1) as u32).to_le_bytes()); // livres (o 2 e a raiz)
    fi[492..496].copy_from_slice(&3u32.to_le_bytes()); // proximo livre
    fi[510] = 0x55; fi[511] = 0xAA;
    b.write(start + 1, &fi).map_err(FsError::Io)?;
    b.write(start + 7, &fi).map_err(FsError::Io)?;
    let mut first = vec![0u8; 512];
    first[0..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes());
    first[4..8].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
    first[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes()); // cluster 2 (raiz): fim de cadeia
    for n in 0..2 { b.write(start + RESERVED + n * spf, &first).map_err(FsError::Io)?; }
    let data = start + RESERVED + 2 * spf;
    zero(b, data, g.sectors_per_cluster as u64)?;
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{part, Fs};
    use crate::tests::{fsck, MemBlock};

    #[test]
    fn geometry_prefers_4k_clusters_and_stays_fat32() {
        let g = fat32_geometry(300 * 2048).unwrap();
        assert_eq!(g.sectors_per_cluster, 8);
        assert!(g.clusters >= FAT32_MIN_CLUSTERS);
        let small = fat32_geometry(40 * 2048).unwrap();
        assert!(small.sectors_per_cluster < 8 && small.clusters >= FAT32_MIN_CLUSTERS);
        assert!(fat32_geometry(16 * 2048).is_none(), "16 MiB nao comporta FAT32");
    }

    #[test]
    fn formatted_volume_mounts_takes_files_and_passes_fsck() {
        let len = 70_000u64;
        let mut b = MemBlock::new(len + 100);
        // lixo antes: o formatador precisa zerar as FATs
        for x in b.d.iter_mut().take(4 << 20) { *x = 0xA5; }
        let g = format_fat32(&mut b, 100, len, "efi", 0x1234_5678).unwrap();
        assert_eq!(g.sectors_per_cluster, 1);
        let mut fs = crate::fat::Fat::mount(&mut b, 100, len).unwrap();
        assert_eq!(fs.kind(), "FAT32");
        assert_eq!(fs.label(), "EFI");
        fs.mkdir(&mut b, "/EFI").unwrap();
        fs.mkdir(&mut b, "/EFI/BOOT").unwrap();
        fs.create(&mut b, "/EFI/BOOT/BOOTX64.EFI").unwrap();
        let data: alloc::vec::Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();
        fs.write(&mut b, "/EFI/BOOT/BOOTX64.EFI", 0, &data).unwrap();
        fs.sync(&mut b).unwrap();
        let mut back = vec![0u8; data.len()];
        assert_eq!(fs.read(&mut b, "/EFI/BOOT/BOOTX64.EFI", 0, &mut back).unwrap(), data.len());
        assert_eq!(back, data);
        fsck(&mut b, 100).unwrap();
        let _ = part::partitions(&mut b);
    }
}
