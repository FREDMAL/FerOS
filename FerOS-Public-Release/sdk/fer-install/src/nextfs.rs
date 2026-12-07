//! Formatador NextFS em Ring 3 (C20: v3; o v2 so para testes de compatibilidade): o mesmo volume que `kernel/src/fs/nextfs.rs::NextFs::format` cria (superbloco com
//! CRC, bitmap com os metadados e o "fim do volume" ocupados, tabela de inodes e a raiz). Um teste do kernel monta o
//! que este código grava.
use crate::crc::crc32;
use crate::Block;
use alloc::{string::String, vec, vec::Vec};

pub const SUPERBLOCK_LBA: u64 = 1;
pub const BITMAP_LBA: u64 = 2;
pub const BITMAP_SECTORS: u64 = 8;
pub const INODE_LBA: u64 = BITMAP_LBA + BITMAP_SECTORS;
pub const INODE_COUNT: u64 = 256;
pub const INODE_SECTORS: u64 = INODE_COUNT * 64 / 512;
pub const DATA_LBA: u64 = INODE_LBA + INODE_SECTORS;
pub const MAX_SECTORS: u64 = BITMAP_SECTORS * 512 * 8;
const ROOT_INO: u32 = 1;

/// C20: NextFS **v3** (o que o Instalador grava agora): blocos de 4 KiB, bitmap e tabela de inodes do tamanho do
/// volume, arquivos com vários extents. Mesma geometria de `kernel/src/fs/nextfs3.rs::Geometry::for_sectors` (um teste
/// do kernel monta o que este código grava).
pub mod v3 {
    pub const SPB: u64 = 8;
    pub const BITS_PER_SECTOR: u64 = 4096;
    pub const INODES_PER_BLOCK: u64 = 32;
    pub const MIN_INODES: u64 = 1024;
    pub const MAX_INODES: u64 = 65536;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Geometry { pub total: u64, pub nblocks: u64, pub bm_blocks: u64, pub ino_start: u64, pub ino_count: u64, pub data_start: u64 }
    pub fn geometry(total: u64) -> Option<Geometry> {
        if total > u32::MAX as u64 { return None; }
        let nblocks = total / SPB;
        let bm_blocks = nblocks.div_ceil(BITS_PER_SECTOR * SPB);
        let ino_count = (nblocks / 64).clamp(MIN_INODES, MAX_INODES).div_ceil(INODES_PER_BLOCK) * INODES_PER_BLOCK;
        let ino_start = 1 + bm_blocks;
        let data_start = ino_start + ino_count / INODES_PER_BLOCK;
        if nblocks < data_start + 16 { return None; }
        Some(Geometry { total, nblocks, bm_blocks, ino_start, ino_count, data_start })
    }
}

/// Maior volume que o NextFS v3 aceita (endereço de setor de 32 bits do kernel): 2 TiB.
pub const MAX_V3_SECTORS: u64 = u32::MAX as u64 & !7;

/// Formata `base..base+sectors` (setores do dispositivo) como NextFS v3.
pub fn format(b: &mut dyn Block, base: u64, sectors: u64) -> Result<(), String> {
    let g = v3::geometry(sectors).ok_or_else(|| String::from("tamanho fora do que o NextFS v3 aceita"))?;
    // metadados zerados (superbloco por último), em pedaços de 1 MiB
    let meta = g.data_start * v3::SPB;
    let zero = vec![0u8; 1 << 20];
    let mut lba = 0;
    while lba < meta {
        let n = (meta - lba).min((zero.len() / 512) as u64);
        b.write(base + lba, &zero[..(n * 512) as usize])?;
        lba += n;
    }
    // bitmap: metadados (blocos 0..data_start) e tudo além do fim do volume marcados como usados
    let bm_bytes = (g.bm_blocks * v3::SPB * 512) as usize;
    let mut bm = vec![0u8; bm_bytes];
    let set = |bm: &mut [u8], x: u64| bm[(x / 8) as usize] |= 1 << (x % 8);
    for x in 0..g.data_start { set(&mut bm, x); }
    for x in g.nblocks..(bm_bytes as u64 * 8) { set(&mut bm, x); }
    b.write(base + v3::SPB, &bm)?; // bitmap começa no bloco 1
    // inode 1 = raiz (diretório vazio, sem blocos)
    let mut ino = vec![0u8; 512];
    ino[0] = 2;
    let c = crc32(&ino[..124]);
    ino[124..128].copy_from_slice(&c.to_le_bytes());
    b.write(base + g.ino_start * v3::SPB, &ino)?;
    let mut sb = vec![0u8; 512];
    sb[0..8].copy_from_slice(b"NEXTFS03");
    let words: [u32; 10] = [3, sectors as u32, g.nblocks as u32, 1, g.bm_blocks as u32, g.ino_start as u32, g.ino_count as u32, g.data_start as u32, ROOT_INO, 4096];
    for (i, w) in words.iter().enumerate() { sb[8 + i * 4..12 + i * 4].copy_from_slice(&w.to_le_bytes()); }
    let c = crc32(&sb[..508]);
    sb[508..512].copy_from_slice(&c.to_le_bytes());
    b.write(base + SUPERBLOCK_LBA, &sb)?;
    Ok(())
}

/// O formato antigo (v2, 16 MiB): só para os testes de compatibilidade (discos instalados antes da C20).
pub fn format_v2(b: &mut dyn Block, base: u64, sectors: u64) -> Result<(), String> {
    if sectors <= DATA_LBA + 8 || sectors > MAX_SECTORS { return Err("tamanho fora do que o NextFS v2 aceita".into()); }
    // metadados zerados
    b.write(base, &vec![0u8; (DATA_LBA * 512) as usize])?;
    let mut bitmap = vec![0u8; (BITMAP_SECTORS * 512) as usize];
    let mut set = |l: u64| bitmap[(l / 8) as usize] |= 1 << (l % 8);
    for l in 0..DATA_LBA { set(l); }
    for l in sectors..MAX_SECTORS { set(l); }
    let root = DATA_LBA; // primeiro encaixe livre
    set(root);
    b.write(base + BITMAP_LBA, &bitmap)?;
    b.write(base + root, &[0u8; 512])?;
    // inode da raiz: diretorio vazio com 1 setor
    let mut inodes = vec![0u8; 512];
    inodes[0] = 2;
    inodes[8..12].copy_from_slice(&(root as u32).to_le_bytes());
    inodes[12..16].copy_from_slice(&1u32.to_le_bytes());
    let c = crc32(&inodes[..60]);
    inodes[60..64].copy_from_slice(&c.to_le_bytes());
    b.write(base + INODE_LBA, &inodes)?;
    let mut sb = vec![0u8; 512];
    sb[0..8].copy_from_slice(b"NEXTFS02");
    let words: [u32; 8] = [2, sectors as u32, BITMAP_LBA as u32, BITMAP_SECTORS as u32, INODE_LBA as u32, INODE_COUNT as u32, DATA_LBA as u32, ROOT_INO];
    for (i, w) in words.iter().enumerate() { sb[8 + i * 4..12 + i * 4].copy_from_slice(&w.to_le_bytes()); }
    let c = crc32(&sb[..508]);
    sb[508..512].copy_from_slice(&c.to_le_bytes());
    b.write(base + SUPERBLOCK_LBA, &sb)?;
    Ok(())
}

/// `true` se `base` começa um NextFS válido, v2 ou v3 (só o superbloco).
pub fn looks_like_nextfs(b: &mut dyn Block, base: u64) -> bool {
    let mut s: Vec<u8> = Vec::new();
    if b.read(base + SUPERBLOCK_LBA, 1, &mut s).is_err() || s.len() < 512 { return false; }
    (&s[0..8] == b"NEXTFS02" || &s[0..8] == b"NEXTFS03") && crc32(&s[..508]) == u32::from_le_bytes(s[508..512].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::SparseDisk;
    #[test]
    fn formats_and_is_recognized() {
        let mut d = SparseDisk::new(100_000);
        format(&mut d, 5000, 32768).unwrap();
        assert!(looks_like_nextfs(&mut d, 5000));
        assert!(!looks_like_nextfs(&mut d, 0));
        assert!(format(&mut d, 0, 100).is_err());
        format_v2(&mut d, 60_000, 32768).unwrap();
        assert!(looks_like_nextfs(&mut d, 60_000));
        // C20: o v3 aceita volumes grandes (um SSD de 128 GB): metadados ~12 MiB
        let g = v3::geometry(250_000_000).unwrap();
        assert_eq!(g.ino_count, v3::MAX_INODES);
        assert!(g.data_start * v3::SPB * 512 < 13 << 20);
    }
}
