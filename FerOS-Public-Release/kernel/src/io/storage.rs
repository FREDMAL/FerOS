//! Dispositivo de blocos (setores de 512 bytes). O driver ATA PIO NAO esta mais no kernel: roda em Ring 3
//! (`system/drivers/storage/disk-svc`) e o kernel o chama por `RemoteDisk` (ver `kernel.rs`).

pub const SECTOR_SIZE: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    DeviceNotReady, Timeout, DeviceFault, OutOfRange, InvalidFilesystem,
    NoSpace, DirectoryFull, NotFound, InvalidName, FileTooLarge,
    BufferTooSmall, Io, Corrupt,
    /// C17: a faixa pedida pertence a raiz montada (o Instalador nao grava nela).
    Busy,
}

/// A block device exposes 512-byte sectors. Implementations must bounds-check LBAs.
pub trait BlockDevice {
    fn sector_count(&self) -> u32;
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError>;
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError>;
    /// C18: grava sem esvaziar o cache do disco (o NextFS grava os dados assim e chama `flush` uma vez antes de
    /// gravar o inode que aponta para eles). Padrao: igual a `write_sector`.
    fn write_sector_nf(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.write_sector(lba, data) }
    /// C18: tudo o que foi gravado antes fica no meio fisico. Padrao: nada a fazer.
    fn flush(&mut self) -> Result<(), StorageError> { Ok(()) }
    /// C22.8: tudo o que foi pedido até aqui fica no meio físico (sync, antes de desligar). Com o journal, `flush` vira
    /// só uma barreira e este é o pedido de durabilidade de verdade. Padrão: `flush`.
    fn durable(&mut self) -> Result<(), StorageError> { self.flush() }
    /// C22.8: o sistema de arquivos acabou de liberar blocos (o journal não deixa reaproveitá-los antes de gravar a
    /// transação que os liberou). Padrão: nada.
    fn note_free(&mut self) {}
    /// C22: le `out.len() / 512` setores seguidos (o driver em Ring 3 recebe ate `MAX_BATCH` por ida). Padrao: um a um.
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> Result<(), StorageError> {
        for (k, c) in out.chunks_exact_mut(SECTOR_SIZE).enumerate() {
            self.read_sector(lba + k as u32, c.try_into().map_err(|_| StorageError::Io)?)?;
        }
        Ok(())
    }
    /// C22: grava setores seguidos sem esvaziar o cache do disco. Padrao: um a um.
    fn write_sectors_nf(&mut self, lba: u32, data: &[u8]) -> Result<(), StorageError> {
        for (k, c) in data.chunks_exact(SECTOR_SIZE).enumerate() {
            self.write_sector_nf(lba + k as u32, c.try_into().map_err(|_| StorageError::Io)?)?;
        }
        Ok(())
    }
}

/// C22: setores por ida ao driver de disco em Ring 3. Antes cada setor era uma ida e volta (entrar no driver,
/// tickets, copias): ler um bloco de 4 KiB custava 8 delas. C22.8: 16 -> 128 (64 KiB; o NVMe leva o lote num comando
/// só, com lista de PRPs; o ATA num READ/WRITE SECTORS de 128).
pub const MAX_BATCH: usize = 128;

/// Cache de leitura de setores, mapeamento direto, ESCRITA DIRETA (write-through: o disco nunca fica atras da memoria,
/// entao a ordem das escritas do NextFS e a consistencia apos queda continuam as mesmas). Cada leitura que acerta evita
/// uma ida e volta ao driver Ring 3 (syscalls + PIO). Pequeno de proposito: o NextFS e movido por valor na montagem e a
/// pilha do kernel e limitada.
pub const CACHE_SECTORS: usize = 32;
static CACHE_HITS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static CACHE_MISSES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Acertos e erros do cache desde o boot (para o log do kernel).
pub fn cache_totals() -> (u32, u32) {
    use core::sync::atomic::Ordering::Relaxed;
    (CACHE_HITS.load(Relaxed), CACHE_MISSES.load(Relaxed))
}

/// Armazenamento do cache, FORA do `CachedDisk`: o NextFS e movido por valor na montagem e 16 KiB copiados varias
/// vezes estouravam a folga da pilha do kernel (pico de 86 para 167 KiB). Assim o disco carrega so um ponteiro.
pub struct CacheStore { tags: [u32; CACHE_SECTORS], data: [[u8; SECTOR_SIZE]; CACHE_SECTORS] }
impl CacheStore {
    pub const fn new() -> Self { Self { tags: [u32::MAX; CACHE_SECTORS], data: [[0; SECTOR_SIZE]; CACHE_SECTORS] } }
}

pub struct CachedDisk<D: BlockDevice> {
    inner: D,
    store: &'static mut CacheStore,
    pub hits: u32,
    pub misses: u32,
}

impl<D: BlockDevice> CachedDisk<D> {
    const EMPTY: u32 = u32::MAX;
    pub fn new(inner: D, store: &'static mut CacheStore) -> Self {
        *store = CacheStore::new();
        Self { inner, store, hits: 0, misses: 0 }
    }
    fn slot(lba: u32) -> usize { ((lba ^ (lba >> 5)) as usize) % CACHE_SECTORS }
    pub fn into_inner(self) -> D { self.inner }
}

impl<D: BlockDevice> BlockDevice for CachedDisk<D> {
    fn sector_count(&self) -> u32 { self.inner.sector_count() }
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        use core::sync::atomic::Ordering::Relaxed;
        let i = Self::slot(lba);
        if self.store.tags[i] == lba { *out = self.store.data[i]; self.hits += 1; CACHE_HITS.fetch_add(1, Relaxed); return Ok(()); }
        self.misses += 1;
        CACHE_MISSES.fetch_add(1, Relaxed);
        self.store.tags[i] = Self::EMPTY; // so vale se a leitura der certo
        self.inner.read_sector(lba, out)?;
        self.store.data[i] = *out;
        self.store.tags[i] = lba;
        Ok(())
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        let i = Self::slot(lba);
        // Falha na escrita: o conteudo do disco e incerto, entao o setor sai do cache.
        match self.inner.write_sector(lba, data) {
            Ok(()) => { self.store.data[i] = *data; self.store.tags[i] = lba; Ok(()) }
            Err(e) => { if self.store.tags[i] == lba { self.store.tags[i] = Self::EMPTY; } Err(e) }
        }
    }
    fn write_sector_nf(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        let i = Self::slot(lba);
        match self.inner.write_sector_nf(lba, data) {
            Ok(()) => { self.store.data[i] = *data; self.store.tags[i] = lba; Ok(()) }
            Err(e) => { if self.store.tags[i] == lba { self.store.tags[i] = Self::EMPTY; } Err(e) }
        }
    }
    fn flush(&mut self) -> Result<(), StorageError> { self.inner.flush() }
    /// C22: leitura em lote vai direto ao disco (o cache é write-through: o disco nunca está atrás dele) e não expulsa
    /// os setores pequenos e quentes (superbloco, inodes, bitmap) com dados de arquivo lidos uma vez só.
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> Result<(), StorageError> { self.inner.read_sectors(lba, out) }
    fn write_sectors_nf(&mut self, lba: u32, data: &[u8]) -> Result<(), StorageError> {
        let n = (data.len() / SECTOR_SIZE) as u32;
        let r = self.inner.write_sectors_nf(lba, data);
        for k in 0..n {
            let i = Self::slot(lba + k);
            if self.store.tags[i] == lba + k {
                // o que estava no cache vira o dado novo (ou sai, se a gravacao falhou)
                if r.is_ok() { self.store.data[i].copy_from_slice(&data[k as usize * SECTOR_SIZE..(k as usize + 1) * SECTOR_SIZE]); }
                else { self.store.tags[i] = Self::EMPTY; }
            }
        }
        r
    }
}

/// Protocolo entre o kernel e o driver de disco em Ring 3 (`system/drivers/storage/disk-svc`). O pedido vive em UM buffer
/// do driver (`REQ_SIZE` bytes): `op u32 | lba u32 | setor[512]`. O driver devolve o resultado como `status` do
/// proximo `drv_wait` (0 = ok; senao um codigo de `status_code`).
pub mod wire {
    use super::{StorageError, SECTOR_SIZE};
    pub const OP_READ: u32 = 1;
    pub const OP_WRITE: u32 = 2;
    /// C17: grava sem FLUSH CACHE (o Instalador descarrega uma vez no fim com `OP_FLUSH`).
    pub const OP_WRITE_NOFLUSH: u32 = 3;
    pub const OP_FLUSH: u32 = 4;
    /// C17: status = setores do dispositivo (> 0); os 40 primeiros bytes do setor = modelo (IDENTIFY).
    pub const OP_INFO: u32 = 5;
    /// C21: só no teste de auto-recuperação (`fer.test.disk_crash=N`): o driver cai de propósito.
    pub const OP_CRASH: u32 = 0xEE;
    /// C17: o dispositivo vai em `op >> 8` (0 mestre, 1 escravo do canal ATA primario).
    pub const fn op_for(code: u32, dev: u32) -> u32 { code | (dev & 0xFF) << 8 }
    pub const fn code_of(op: u32) -> u32 { op & 0xFF }
    /// C22: quantos setores o pedido leva (`(op >> 16) & 0xFF`; 0 = 1, o formato antigo).
    pub const fn with_count(op: u32, n: u32) -> u32 { (op & 0xFFFF) | (n & 0xFF) << 16 }
    pub const fn count_of(op: u32) -> u32 { let n = (op >> 16) & 0xFF; if n == 0 { 1 } else { n } }
    /// Cabecalho + ate `MAX_BATCH` setores (o buffer `REQ` do driver tem este tamanho).
    pub const REQ_SIZE: usize = 8 + SECTOR_SIZE * super::MAX_BATCH;
    pub fn header(op: u32, lba: u32) -> [u8; 8] {
        let mut b = [0u8; 8];
        b[0..4].copy_from_slice(&op.to_le_bytes());
        b[4..8].copy_from_slice(&lba.to_le_bytes());
        b
    }
    pub const DATA_OFFSET: u64 = 8;

    pub fn encode(op: u32, lba: u32, data: Option<&[u8; SECTOR_SIZE]>) -> [u8; 8 + SECTOR_SIZE] {
        let mut b = [0u8; 8 + SECTOR_SIZE];
        b[0..4].copy_from_slice(&op.to_le_bytes());
        b[4..8].copy_from_slice(&lba.to_le_bytes());
        if let Some(d) = data { b[8..].copy_from_slice(d); }
        b
    }
    /// Codigos de erro do driver (positivos para nao se confundirem com a contagem de setores do 1o `drv_wait`).
    pub fn status_to_result(status: i64) -> Result<(), StorageError> {
        match status {
            0 => Ok(()),
            1 => Err(StorageError::DeviceNotReady),
            2 => Err(StorageError::Timeout),
            3 => Err(StorageError::DeviceFault),
            4 => Err(StorageError::OutOfRange),
            _ => Err(StorageError::Io),
        }
    }
    #[cfg(test)]
    mod cache_tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
        use super::super::*;
        struct Counting { reads: u32, writes: u32, fail_write: bool, fail_read: bool, mem: std::vec::Vec<[u8; SECTOR_SIZE]> }
        impl BlockDevice for Counting {
            fn sector_count(&self) -> u32 { self.mem.len() as u32 }
            fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
                if self.fail_read { return Err(StorageError::Io); }
                self.reads += 1; *out = self.mem[lba as usize]; Ok(())
            }
            fn write_sector(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
                if self.fail_write { return Err(StorageError::Io); }
                self.writes += 1; self.mem[lba as usize] = *d; Ok(())
            }
        }
        fn dev() -> Counting { Counting { reads: 0, writes: 0, fail_write: false, fail_read: false, mem: (0..200u32).map(|i| [i as u8; SECTOR_SIZE]).collect() } }

        #[test]
        fn repeated_reads_hit_and_writes_go_straight_to_the_disk() {
            let mut c = CachedDisk::new(dev(), std::boxed::Box::leak(std::boxed::Box::new(CacheStore::new())));
            let mut b = [0u8; SECTOR_SIZE];
            for _ in 0..5 { c.read_sector(7, &mut b).unwrap(); assert_eq!(b[0], 7); }
            assert_eq!((c.hits, c.misses, c.inner.reads), (4, 1, 1));
            c.write_sector(7, &[0xAB; SECTOR_SIZE]).unwrap();
            assert_eq!(c.inner.writes, 1, "write-through: o disco recebe a escrita na hora");
            assert_eq!(c.inner.mem[7][0], 0xAB);
            c.read_sector(7, &mut b).unwrap();
            assert_eq!((b[0], c.inner.reads), (0xAB, 1), "leitura depois da escrita vem do cache e e o dado NOVO");
        }

        #[test]
        fn batch_writes_keep_the_cache_coherent_and_batch_reads_see_new_data() {
            let mut c = CachedDisk::new(dev(), std::boxed::Box::leak(std::boxed::Box::new(CacheStore::new())));
            let mut b = [0u8; SECTOR_SIZE];
            c.read_sector(10, &mut b).unwrap();
            let data: std::vec::Vec<u8> = (0..4 * SECTOR_SIZE).map(|i| (i / SECTOR_SIZE) as u8 + 100).collect();
            c.write_sectors_nf(9, &data).unwrap();
            c.read_sector(10, &mut b).unwrap();
            assert_eq!(b[0], 101, "o setor 10 que estava no cache virou o dado novo");
            let mut out = std::vec![0u8; 4 * SECTOR_SIZE];
            c.read_sectors(9, &mut out).unwrap();
            assert_eq!(out, data);
            c.inner.fail_write = true;
            assert!(c.write_sectors_nf(9, &data).is_err());
            c.inner.fail_write = false;
            let before = c.inner.reads;
            c.read_sector(10, &mut b).unwrap();
            assert_eq!(c.inner.reads, before + 1, "gravacao em lote que falhou tira o setor do cache");
        }

        #[test]
        fn conflicting_sectors_evict_each_other_without_returning_stale_data() {
            let mut c = CachedDisk::new(dev(), std::boxed::Box::leak(std::boxed::Box::new(CacheStore::new())));
            let mut b = [0u8; SECTOR_SIZE];
            let (x, y) = (3u32, (0..200u32).find(|&l| l != 3 && CachedDisk::<Counting>::slot(l) == CachedDisk::<Counting>::slot(3)).unwrap());
            c.read_sector(x, &mut b).unwrap();
            c.read_sector(y, &mut b).unwrap();
            assert_eq!(b[0], y as u8);
            c.read_sector(x, &mut b).unwrap();
            assert_eq!(b[0], x as u8, "x foi expulso por y e relido do disco, nao devolvido no lugar de y");
            assert_eq!(c.inner.reads, 3);
        }

        #[test]
        fn failures_never_leave_wrong_data_cached() {
            let mut c = CachedDisk::new(dev(), std::boxed::Box::leak(std::boxed::Box::new(CacheStore::new())));
            let mut b = [0u8; SECTOR_SIZE];
            c.read_sector(5, &mut b).unwrap();
            c.inner.fail_write = true;
            assert_eq!(c.write_sector(5, &[9; SECTOR_SIZE]), Err(StorageError::Io));
            c.inner.fail_write = false;
            c.read_sector(5, &mut b).unwrap();
            assert_eq!(b[0], 5, "escrita que falhou nao altera o que o cache devolve");
            assert_eq!(c.inner.reads, 2, "e o setor foi relido do disco por seguranca");
            c.inner.fail_read = true;
            assert!(c.read_sector(6, &mut b).is_err());
            c.inner.fail_read = false;
            c.read_sector(6, &mut b).unwrap();
            assert_eq!(b[0], 6);
            assert_eq!(c.sector_count(), 200);
        }
    }
    #[cfg(test)]
    mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
        use super::*;
        #[test]
        fn request_layout_and_status_mapping() {
            let d = [7u8; SECTOR_SIZE];
            let b = encode(OP_WRITE, 0x0102_0304, Some(&d));
            assert_eq!(&b[0..4], &[2, 0, 0, 0]);
            assert_eq!(&b[4..8], &[4, 3, 2, 1]);
            assert!(b[8..].iter().all(|&x| x == 7) && b.len() == 520);
            assert!(encode(OP_READ, 1, None)[8..].iter().all(|&x| x == 0));
            // C22: lote
            let op = with_count(op_for(OP_READ, 3), 16);
            assert_eq!((code_of(op), (op >> 8) & 0xFF, count_of(op)), (OP_READ, 3, 16));
            assert_eq!(count_of(op_for(OP_WRITE, 1)), 1, "formato antigo = 1 setor");
            assert_eq!(header(op, 9)[4..8], [9, 0, 0, 0]);
            assert_eq!(status_to_result(0), Ok(()));
            assert_eq!(status_to_result(1), Err(StorageError::DeviceNotReady));
            assert_eq!(status_to_result(2), Err(StorageError::Timeout));
            assert_eq!(status_to_result(3), Err(StorageError::DeviceFault));
            assert_eq!(status_to_result(4), Err(StorageError::OutOfRange));
            assert_eq!(status_to_result(-5), Err(StorageError::Io));
            assert_eq!(status_to_result(99), Err(StorageError::Io));
        }
    }
}
