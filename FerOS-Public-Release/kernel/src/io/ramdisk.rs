//! C20: disco em memória para a raiz do modo live (sem disco instalado).
//!
//! Até a C19 a raiz sem disco era um `PoolFs` de 32 MiB fixos no `.bss`: um vídeo copiado do pendrive não cabia.
//! Agora a raiz é um NextFS v3 sobre este disco, que é **esparso**: tem o tamanho de metade da RAM livre no boot, mas
//! só gasta uma página de memória (4 KiB = 8 setores) quando alguém grava nela; o que nunca foi gravado lê como zero.
//! Apagar um arquivo não devolve a página ao sistema (o NextFS a reaproveita no próximo arquivo).
//!
//! Tabela de páginas em três níveis, como a de um processo: `root[64]` → quadro com 512 entradas → quadro com 512
//! endereços de página. Até 64 × 512 × 512 páginas = 64 GiB.
use crate::io::storage::{BlockDevice, StorageError, SECTOR_SIZE};
use crate::mem::paging::PhysMem;

const SPP: u32 = 8; // setores por página
const ROOT: usize = 64;
const FAN: usize = 512;
/// Maior disco em memória: 64 GiB (e o setor de 32 bits do kernel).
pub const MAX_SECTORS: u64 = (ROOT * FAN * FAN) as u64 * SPP as u64;

pub struct RamDisk<P: PhysMem> {
    mem: P,
    sectors: u32,
    root: [u64; ROOT],
    /// Páginas de dados e de tabela já alocadas.
    pub pages: u32,
}

impl<P: PhysMem> RamDisk<P> {
    /// Disco de `sectors` setores (arredondado a páginas inteiras, até `MAX_SECTORS`). Não aloca nada ainda.
    pub fn new(mem: P, sectors: u64) -> Self {
        let s = (sectors.min(MAX_SECTORS).min(u32::MAX as u64) as u32) / SPP * SPP;
        Self { mem, sectors: s, root: [0; ROOT], pages: 0 }
    }
    pub fn bytes_used(&self) -> u64 { self.pages as u64 * 4096 }

    /// Endereço físico da página `page`; com `create`, aloca as tabelas e a página que faltarem.
    fn page(&mut self, page: u32, create: bool) -> Result<Option<u64>, StorageError> {
        let (i0, i1, i2) = ((page as usize) / (FAN * FAN), (page as usize / FAN) % FAN, page as usize % FAN);
        if self.root[i0] == 0 {
            if !create { return Ok(None); }
            self.root[i0] = self.mem.alloc_frame().ok_or(StorageError::NoSpace)?;
            self.pages += 1;
        }
        let mut l1 = self.mem.table_read(self.root[i0], i1);
        if l1 == 0 {
            if !create { return Ok(None); }
            l1 = self.mem.alloc_frame().ok_or(StorageError::NoSpace)?;
            self.pages += 1;
            self.mem.table_write(self.root[i0], i1, l1);
        }
        let mut pg = self.mem.table_read(l1, i2);
        if pg == 0 {
            if !create { return Ok(None); }
            pg = self.mem.alloc_frame().ok_or(StorageError::NoSpace)?; // zerada
            self.pages += 1;
            self.mem.table_write(l1, i2, pg);
        }
        Ok(Some(pg))
    }
}

impl<P: PhysMem> BlockDevice for RamDisk<P> {
    fn sector_count(&self) -> u32 { self.sectors }
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if lba >= self.sectors { return Err(StorageError::OutOfRange); }
        match self.page(lba / SPP, false)? {
            Some(p) => self.mem.read_bytes(p + (lba % SPP) as u64 * SECTOR_SIZE as u64, out),
            None => out.fill(0),
        }
        Ok(())
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if lba >= self.sectors { return Err(StorageError::OutOfRange); }
        // zeros numa página que não existe: já lê como zero (formatar não gasta memória)
        let zero = data.iter().all(|&b| b == 0);
        if let Some(p) = self.page(lba / SPP, !zero)? {
            self.mem.write_bytes(p + (lba % SPP) as u64 * SECTOR_SIZE as u64, data);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::nextfs3::NextFs3;
    use crate::fs::vfs::{FileKind, FileSystem};
    use crate::mem::paging::testmem::Arena;

    #[test]
    fn sparse_reads_zero_and_allocates_only_written_pages() {
        let mut d = RamDisk::new(Arena::new(64), 1 << 21); // 1 GiB declarado, 64 páginas de verdade
        assert_eq!(d.sector_count(), 1 << 21);
        assert_eq!(RamDisk::new(Arena::new(1), u64::MAX).sector_count() as u64, MAX_SECTORS);
        let mut s = [7u8; SECTOR_SIZE];
        d.read_sector(123_456, &mut s).unwrap();
        assert!(s.iter().all(|&b| b == 0));
        d.write_sector(5, &[0u8; SECTOR_SIZE]).unwrap();
        assert_eq!(d.pages, 0, "zeros não alocam");
        d.write_sector(1_000_001, &[9u8; SECTOR_SIZE]).unwrap();
        assert_eq!(d.pages, 3, "duas tabelas + a página");
        d.read_sector(1_000_001, &mut s).unwrap();
        assert!(s.iter().all(|&b| b == 9));
        d.read_sector(1_000_000, &mut s).unwrap();
        assert!(s.iter().all(|&b| b == 0), "o vizinho na mesma página continua zero");
        assert_eq!(d.read_sector(1 << 21, &mut s), Err(StorageError::OutOfRange));
    }

    #[test]
    fn a_nextfs_root_in_memory_holds_a_file_bigger_than_the_old_32_mib_pool() {
        let disk = RamDisk::new(Arena::new(12_000), 1 << 22); // 2 GiB declarados, ~47 MiB de memória
        let mut fs = NextFs3::format(disk).unwrap();
        let f = fs.create(1, "video.mp4", FileKind::File).unwrap();
        let chunk: std::vec::Vec<u8> = (0..65536u32).map(|i| (i % 251) as u8).collect();
        let n = 40 * 16; // 40 MiB
        for k in 0..n { fs.write_at(f, k as u64 * 65536, &chunk).unwrap(); }
        assert_eq!(fs.stat(f).unwrap().size, 40 << 20);
        let mut back = std::vec![0u8; 65536];
        fs.read_at(f, 39 * 1048576, &mut back).unwrap();
        assert!(back == chunk);
        let used = fs.into_device().bytes_used();
        assert!(used < 42 << 20, "esparso: só o que foi gravado ({} MiB)", used >> 20);
        // memória acabou: erro de espaço, sem pânico
        let mut fs = NextFs3::format(RamDisk::new(Arena::new(200), 1 << 22)).unwrap();
        let f = fs.create(1, "x", FileKind::File).unwrap();
        assert!(fs.write_at(f, 0, &std::vec![1u8; 4 << 20]).is_err());
    }
}
