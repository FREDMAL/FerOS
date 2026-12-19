//! NextFS v2 — sistema de arquivos em disco com inodes e diretorios reais. C20: os volumes novos sao v3
//! (`nextfs3.rs`); este codigo continua montando os discos instalados antes (`NextFs` escolhe pela assinatura).
//!
//! Layout (setores de 512 bytes, LBA):
//! ```text
//!   0            reservado (boot)
//!   1            superbloco  (magic "NEXTFS02", CRC32 nos ultimos 4 bytes)
//!   2..10        bitmap de setores (1 bit/setor, ate 32768 setores = 16 MiB)
//!   10..42       tabela de inodes (256 inodes x 64 bytes)
//!   42..         dados
//! ```
//! Inode (64 bytes): `kind:u8 @0` (0 livre, 1 arquivo, 2 diretorio), `size:u32 @4`,
//! `extent_start:u32 @8`, `extent_sectors:u32 @12`, `crc32:u32 @60` sobre os bytes 0..60.
//! Dados de arquivo e de diretorio ficam em UM extent contiguo por inode.
//! Diretorio = vetor de entradas de 64 bytes (`ino:u32, kind:u8, name_len:u8, name[56]`);
//! `ino == 0` marca slot livre. O inode raiz e o 1.
//!
//! Invariante: bytes do extent alem de `size` sao sempre zero. Isso permite que
//! escritas alem do EOF (lacunas) leiam como zero sem varrer o arquivo.
//!
//! Durabilidade: sem journal. A ordem das escritas e: reservar extent (bitmap) →
//! copiar dados → gravar inode (commit) → liberar extent antigo. Uma queda no meio pode
//! vazar setores, mas nao deve apontar um inode valido para dados inexistentes.
//! Cada inode e o superbloco tem CRC32; `mount` detecta corrupcao (`Corrupt`).
use crate::io::storage::{BlockDevice, StorageError, SECTOR_SIZE};
use crate::fs::vfs::{DirEntry, FileKind, FileSystem, Ino, Stat, VfsError, NAME_MAX};
use core::cmp::min;

pub const SUPERBLOCK_LBA: u32 = 1;
pub const BITMAP_LBA: u32 = 2;
pub const BITMAP_SECTORS: usize = 8;
pub const INODE_LBA: u32 = BITMAP_LBA + BITMAP_SECTORS as u32;
pub const INODE_SIZE: usize = 64;
pub const INODE_COUNT: usize = 256;
const INODE_SECTORS: usize = INODE_COUNT * INODE_SIZE / SECTOR_SIZE;
pub const DATA_LBA: u32 = INODE_LBA + INODE_SECTORS as u32;
const BITMAP_BYTES: usize = BITMAP_SECTORS * SECTOR_SIZE;
pub const MAX_SECTORS: u32 = (BITMAP_BYTES * 8) as u32;
pub const ROOT_INO: Ino = 1;
pub const MAX_FILE_SECTORS: u32 = 8192; // 4 MiB (era 512 KiB ate a v0.13). Sem mudar o formato: discos antigos montam. Limitado tambem pelo volume (max 16 MiB) e por haver extent CONTIGUO livre (crescer = realocar, precisa de espaco para antigo+novo).
pub const MAX_DIR_SECTORS: u32 = 16; // 128 entradas
const DIRENT_SIZE: usize = 64;
const DIRENTS_PER_SECTOR: usize = SECTOR_SIZE / DIRENT_SIZE;
const MAGIC: &[u8; 8] = b"NEXTFS02";
const KIND_FREE: u8 = 0;
const KIND_FILE: u8 = 1;
const KIND_DIR: u8 = 2;

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 { crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1))); }
    }
    !crc
}

impl From<StorageError> for VfsError {
    fn from(e: StorageError) -> Self {
        match e {
            StorageError::NotFound => VfsError::NotFound,
            StorageError::InvalidName => VfsError::InvalidArgument,
            StorageError::NoSpace | StorageError::DirectoryFull => VfsError::NoSpace,
            StorageError::FileTooLarge => VfsError::FileTooLarge,
            StorageError::BufferTooSmall => VfsError::InvalidArgument,
            _ => VfsError::Io,
        }
    }
}

#[derive(Clone, Copy)]
struct Inode {
    kind: u8,
    size: u32,
    start: u32,
    sectors: u32,
}

pub struct NextFs2<D: BlockDevice> {
    disk: D,
    total: u32,
    bitmap: [u8; BITMAP_BYTES],
    inodes: [u8; INODE_COUNT * INODE_SIZE],
}

impl<D: BlockDevice> NextFs2<D> {
    fn check_geometry(disk: &D) -> Result<u32, StorageError> {
        let n = disk.sector_count();
        if n <= DATA_LBA + 8 || n > MAX_SECTORS { return Err(StorageError::OutOfRange); }
        Ok(n)
    }

    /// `true` se o setor 1 do disco e inteiramente zero (disco virgem). Politica de
    /// seguranca do kernel: so formata automaticamente discos virgens.
    pub fn is_blank(disk: &mut D) -> Result<bool, StorageError> {
        let mut s = [0u8; SECTOR_SIZE];
        disk.read_sector(SUPERBLOCK_LBA, &mut s)?;
        Ok(s.iter().all(|&b| b == 0))
    }

    /// Monta um volume existente. Nunca formata nem escreve no disco.
    pub fn mount(mut disk: D) -> Result<Self, StorageError> {
        let total = Self::check_geometry(&disk)?;
        let mut sb = [0u8; SECTOR_SIZE];
        disk.read_sector(SUPERBLOCK_LBA, &mut sb)?;
        if &sb[0..8] != MAGIC { return Err(StorageError::InvalidFilesystem); }
        let stored = u32::from_le_bytes(sb[508..512].try_into().unwrap());
        if crc32(&sb[..508]) != stored { return Err(StorageError::Corrupt); }
        let word = |o: usize| u32::from_le_bytes(sb[o..o + 4].try_into().unwrap());
        if word(8) != 2 || word(12) != total || word(16) != BITMAP_LBA || word(20) != BITMAP_SECTORS as u32
            || word(24) != INODE_LBA || word(28) != INODE_COUNT as u32 || word(32) != DATA_LBA || word(36) != ROOT_INO {
            return Err(StorageError::InvalidFilesystem);
        }
        let mut fs = Self { disk, total, bitmap: [0; BITMAP_BYTES], inodes: [0; INODE_COUNT * INODE_SIZE] };
        for i in 0..BITMAP_SECTORS {
            let mut s = [0u8; SECTOR_SIZE];
            fs.disk.read_sector(BITMAP_LBA + i as u32, &mut s)?;
            fs.bitmap[i * SECTOR_SIZE..(i + 1) * SECTOR_SIZE].copy_from_slice(&s);
        }
        for i in 0..INODE_SECTORS {
            let mut s = [0u8; SECTOR_SIZE];
            fs.disk.read_sector(INODE_LBA + i as u32, &mut s)?;
            fs.inodes[i * SECTOR_SIZE..(i + 1) * SECTOR_SIZE].copy_from_slice(&s);
        }
        fs.verify()?;
        Ok(fs)
    }

    /// Verificacao de consistencia leve: CRC de cada inode, extents dentro do volume
    /// e marcados como usados no bitmap, raiz valida.
    fn verify(&self) -> Result<(), StorageError> {
        for ino in 1..=INODE_COUNT as u32 {
            let raw = self.raw_inode(ino);
            if raw.iter().all(|&b| b == 0) { continue; }
            let stored = u32::from_le_bytes(raw[60..64].try_into().unwrap());
            if crc32(&raw[..60]) != stored { return Err(StorageError::Corrupt); }
            let i = self.inode(ino)?;
            if i.kind == KIND_FREE { continue; }
            if i.kind != KIND_FILE && i.kind != KIND_DIR { return Err(StorageError::Corrupt); }
            let max = if i.kind == KIND_DIR { MAX_DIR_SECTORS } else { MAX_FILE_SECTORS };
            let end = i.start.checked_add(i.sectors).ok_or(StorageError::Corrupt)?;
            if i.sectors > max || end > self.total || (i.sectors != 0 && i.start < DATA_LBA)
                || i.size as u64 > i.sectors as u64 * SECTOR_SIZE as u64 {
                return Err(StorageError::Corrupt);
            }
            if (i.start..end).any(|l| !self.is_used(l)) { return Err(StorageError::Corrupt); }
        }
        match self.inode(ROOT_INO) {
            Ok(r) if r.kind == KIND_DIR => Ok(()),
            _ => Err(StorageError::Corrupt),
        }
    }

    /// Formata o volume (destrutivo). Cria superbloco, bitmap, tabela de inodes e a raiz.
    pub fn format(mut disk: D) -> Result<Self, StorageError> {
        let total = Self::check_geometry(&disk)?;
        // Zera as areas de metadados para nao herdar lixo de outro filesystem.
        let zero = [0u8; SECTOR_SIZE];
        for lba in 0..DATA_LBA { disk.write_sector(lba, &zero)?; }
        let mut fs = Self { disk, total, bitmap: [0; BITMAP_BYTES], inodes: [0; INODE_COUNT * INODE_SIZE] };
        for lba in 0..DATA_LBA { fs.set_used(lba, true); }
        // Setores alem do fim do disco ficam marcados como usados.
        for lba in total..MAX_SECTORS { fs.set_used(lba, true); }
        for i in 0..BITMAP_SECTORS { fs.flush_bitmap_sector(i)?; }
        let root_start = fs.alloc_extent(1)?;
        fs.zero_sectors(root_start, 1)?;
        fs.put_inode(ROOT_INO, Inode { kind: KIND_DIR, size: 0, start: root_start, sectors: 1 })?;
        for i in 0..BITMAP_SECTORS { fs.flush_bitmap_sector(i)?; }
        let mut sb = [0u8; SECTOR_SIZE];
        sb[0..8].copy_from_slice(MAGIC);
        let words = [2, total, BITMAP_LBA, BITMAP_SECTORS as u32, INODE_LBA, INODE_COUNT as u32, DATA_LBA, ROOT_INO];
        for (i, w) in words.iter().enumerate() { sb[8 + i * 4..12 + i * 4].copy_from_slice(&w.to_le_bytes()); }
        let crc = crc32(&sb[..508]);
        sb[508..512].copy_from_slice(&crc.to_le_bytes());
        fs.disk.write_sector(SUPERBLOCK_LBA, &sb)?;
        Ok(fs)
    }

    pub fn into_device(self) -> D { self.disk }
    pub fn device_mut(&mut self) -> &mut D { &mut self.disk }
    pub fn free_sectors(&self) -> u32 { (DATA_LBA..self.total).filter(|&l| !self.is_used(l)).count() as u32 }

    // ------------------------------------------------------------- bitmap
    fn is_used(&self, lba: u32) -> bool { self.bitmap[lba as usize / 8] & (1 << (lba % 8)) != 0 }
    fn set_used(&mut self, lba: u32, used: bool) {
        let (b, m) = (lba as usize / 8, 1u8 << (lba % 8));
        if used { self.bitmap[b] |= m } else { self.bitmap[b] &= !m }
    }
    fn flush_bitmap_sector(&mut self, i: usize) -> Result<(), StorageError> {
        let mut s = [0u8; SECTOR_SIZE];
        s.copy_from_slice(&self.bitmap[i * SECTOR_SIZE..(i + 1) * SECTOR_SIZE]);
        self.disk.write_sector(BITMAP_LBA + i as u32, &s)
    }
    fn flush_bitmap_range(&mut self, first: u32, count: u32) -> Result<(), StorageError> {
        if count == 0 { return Ok(()); }
        let from = first as usize / 8 / SECTOR_SIZE;
        let to = (first + count - 1) as usize / 8 / SECTOR_SIZE;
        for i in from..=to { self.flush_bitmap_sector(i)?; }
        Ok(())
    }
    /// Primeiro encaixe contiguo; marca e persiste o bitmap. `count == 0` devolve 0.
    fn alloc_extent(&mut self, count: u32) -> Result<u32, StorageError> {
        if count == 0 { return Ok(0); }
        let (mut run, mut lba) = (0u32, DATA_LBA);
        while lba < self.total {
            if self.is_used(lba) { run = 0; } else {
                run += 1;
                if run == count {
                    let first = lba + 1 - count;
                    for l in first..=lba { self.set_used(l, true); }
                    self.flush_bitmap_range(first, count)?;
                    return Ok(first);
                }
            }
            lba += 1;
        }
        Err(StorageError::NoSpace)
    }
    fn free_extent(&mut self, start: u32, count: u32) -> Result<(), StorageError> {
        for l in start..start + count { self.set_used(l, false); }
        self.flush_bitmap_range(start, count)
    }
    fn zero_sectors(&mut self, start: u32, count: u32) -> Result<(), StorageError> {
        let z = [0u8; SECTOR_SIZE];
        for l in start..start + count { self.disk.write_sector_nf(l, &z)?; }
        Ok(())
    }

    // -------------------------------------------------------------- inodes
    fn raw_inode(&self, ino: u32) -> &[u8] {
        let o = (ino as usize - 1) * INODE_SIZE;
        &self.inodes[o..o + INODE_SIZE]
    }
    fn inode(&self, ino: u32) -> Result<Inode, StorageError> {
        if ino == 0 || ino as usize > INODE_COUNT { return Err(StorageError::NotFound); }
        let r = self.raw_inode(ino);
        let w = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
        let i = Inode { kind: r[0], size: w(4), start: w(8), sectors: w(12) };
        if i.kind == KIND_FREE { Err(StorageError::NotFound) } else { Ok(i) }
    }
    /// Grava o inode na tabela em memoria e persiste o setor que o contem.
    fn put_inode(&mut self, ino: u32, i: Inode) -> Result<(), StorageError> {
        let o = (ino as usize - 1) * INODE_SIZE;
        let r = &mut self.inodes[o..o + INODE_SIZE];
        r.fill(0);
        r[0] = i.kind;
        r[4..8].copy_from_slice(&i.size.to_le_bytes());
        r[8..12].copy_from_slice(&i.start.to_le_bytes());
        r[12..16].copy_from_slice(&i.sectors.to_le_bytes());
        let crc = crc32(&r[..60]);
        r[60..64].copy_from_slice(&crc.to_le_bytes());
        let sector = o / SECTOR_SIZE;
        let mut s = [0u8; SECTOR_SIZE];
        s.copy_from_slice(&self.inodes[sector * SECTOR_SIZE..(sector + 1) * SECTOR_SIZE]);
        // C18: os dados gravados sem flush chegam ao meio fisico ANTES do inode que aponta para eles
        self.disk.flush()?;
        self.disk.write_sector(INODE_LBA + sector as u32, &s)
    }
    fn free_inode(&mut self, ino: u32) -> Result<(), StorageError> {
        self.disk.flush()?; // C18: a entrada de diretorio apagada (sem flush) vai para o disco antes do inode livre
        let o = (ino as usize - 1) * INODE_SIZE;
        self.inodes[o..o + INODE_SIZE].fill(0);
        let sector = o / SECTOR_SIZE;
        let mut s = [0u8; SECTOR_SIZE];
        s.copy_from_slice(&self.inodes[sector * SECTOR_SIZE..(sector + 1) * SECTOR_SIZE]);
        self.disk.write_sector(INODE_LBA + sector as u32, &s)
    }
    fn alloc_inode(&self) -> Option<u32> {
        (2..=INODE_COUNT as u32).find(|&n| self.raw_inode(n)[0] == KIND_FREE)
    }

    // ------------------------------------------------------- dados do extent
    /// Le `buf.len()` bytes a partir de `off` dentro do extent (sem checar `size`).
    fn extent_read(&mut self, start: u32, off: usize, buf: &mut [u8]) -> Result<(), StorageError> {
        let mut done = 0;
        while done < buf.len() {
            let abs = off + done;
            let mut s = [0u8; SECTOR_SIZE];
            self.disk.read_sector(start + (abs / SECTOR_SIZE) as u32, &mut s)?;
            let so = abs % SECTOR_SIZE;
            let take = min(buf.len() - done, SECTOR_SIZE - so);
            buf[done..done + take].copy_from_slice(&s[so..so + take]);
            done += take;
        }
        Ok(())
    }
    fn extent_write(&mut self, start: u32, off: usize, data: &[u8]) -> Result<(), StorageError> {
        let mut done = 0;
        while done < data.len() {
            let abs = off + done;
            let lba = start + (abs / SECTOR_SIZE) as u32;
            let so = abs % SECTOR_SIZE;
            let take = min(data.len() - done, SECTOR_SIZE - so);
            let mut s = [0u8; SECTOR_SIZE];
            if take != SECTOR_SIZE { self.disk.read_sector(lba, &mut s)?; }
            s[so..so + take].copy_from_slice(&data[done..done + take]);
            self.disk.write_sector_nf(lba, &s)?;
            done += take;
        }
        Ok(())
    }
    /// Zera `[from, to)` dentro do extent (usado ao encolher um arquivo).
    fn extent_zero(&mut self, start: u32, from: usize, to: usize) -> Result<(), StorageError> {
        let z = [0u8; SECTOR_SIZE];
        let mut pos = from;
        while pos < to {
            let take = min(to - pos, SECTOR_SIZE - pos % SECTOR_SIZE);
            self.extent_write(start, pos, &z[..take])?;
            pos += take;
        }
        Ok(())
    }

    /// Garante capacidade para `needed` setores, relocando o extent se preciso.
    /// Devolve o inode atualizado (ainda nao persistido quando relocou).
    fn ensure_capacity(&mut self, ino: u32, mut i: Inode, needed: u32, max: u32) -> Result<Inode, StorageError> {
        if needed <= i.sectors { return Ok(i); }
        if needed > max { return Err(StorageError::FileTooLarge); }
        let want = min(max, needed.max(i.sectors.saturating_mul(2)).max(1));
        let new_cap = if want > needed {
            match self.alloc_extent(want) { Ok(s) => (s, want), Err(StorageError::NoSpace) => (self.alloc_extent(needed)?, needed), Err(e) => return Err(e) }
        } else { (self.alloc_extent(needed)?, needed) };
        let (new_start, cap) = new_cap;
        // Copia o conteudo antigo e zera o resto (invariante: alem de `size` e zero).
        // C18: so zera o que NAO vai ser copiado (antes zerava o extent novo inteiro e depois copiava por cima) e grava
        // sem flush setor a setor: o `put_inode` abaixo faz um flush antes do commit.
        let r: Result<(), StorageError> = (|| {
            self.zero_sectors(new_start + i.sectors, cap - i.sectors)?;
            let mut buf = [0u8; SECTOR_SIZE];
            for s in 0..i.sectors {
                self.disk.read_sector(i.start + s, &mut buf)?;
                self.disk.write_sector_nf(new_start + s, &buf)?;
            }
            Ok(())
        })();
        if let Err(e) = r { let _ = self.free_extent(new_start, cap); return Err(e); }
        let old = (i.start, i.sectors);
        i.start = new_start;
        i.sectors = cap;
        // Commit: o inode passa a apontar para o novo extent; so entao libera o antigo.
        self.put_inode(ino, i)?;
        if old.1 != 0 { self.free_extent(old.0, old.1)?; }
        Ok(i)
    }

    // ------------------------------------------------------------ diretorios
    fn valid_name(name: &str) -> Result<(), VfsError> {
        if name.is_empty() || name == "." || name == ".." { return Err(VfsError::InvalidArgument); }
        if name.len() > NAME_MAX { return Err(VfsError::NameTooLong); }
        if name.bytes().any(|b| b < 0x21 || b > 0x7e || b == b'/') { return Err(VfsError::InvalidArgument); }
        Ok(())
    }
    fn dir_inode(&self, dir: Ino) -> Result<Inode, VfsError> {
        let i = self.inode(dir)?;
        if i.kind != KIND_DIR { Err(VfsError::NotDirectory) } else { Ok(i) }
    }
    fn read_dirent(&mut self, d: &Inode, slot: usize) -> Result<(u32, u8, [u8; 56], u8), StorageError> {
        let mut e = [0u8; DIRENT_SIZE];
        self.extent_read(d.start, slot * DIRENT_SIZE, &mut e)?;
        let mut name = [0u8; 56];
        name.copy_from_slice(&e[8..64]);
        Ok((u32::from_le_bytes(e[0..4].try_into().unwrap()), e[4], name, e[5]))
    }
    fn slots(d: &Inode) -> usize { d.size as usize / DIRENT_SIZE }

    /// Procura `name` no diretorio. Devolve `(slot, ino)`.
    fn find_entry(&mut self, d: &Inode, name: &str) -> Result<Option<(usize, u32)>, StorageError> {
        for slot in 0..Self::slots(d) {
            let (ino, _, nm, len) = self.read_dirent(d, slot)?;
            if ino != 0 && &nm[..len as usize] == name.as_bytes() { return Ok(Some((slot, ino))); }
        }
        Ok(None)
    }
    fn write_dirent(&mut self, d: &Inode, slot: usize, ino: u32, kind: u8, name: &str) -> Result<(), StorageError> {
        let mut e = [0u8; DIRENT_SIZE];
        e[0..4].copy_from_slice(&ino.to_le_bytes());
        e[4] = kind;
        e[5] = name.len() as u8;
        e[8..8 + name.len()].copy_from_slice(name.as_bytes());
        self.extent_write(d.start, slot * DIRENT_SIZE, &e)
    }
    /// Insere uma entrada reaproveitando slots livres e crescendo o diretorio se preciso.
    fn add_entry(&mut self, dir: u32, name: &str, ino: u32, kind: u8) -> Result<(), VfsError> {
        let mut d = self.dir_inode(dir)?;
        let mut free = None;
        for slot in 0..Self::slots(&d) {
            if self.read_dirent(&d, slot)?.0 == 0 { free = Some(slot); break; }
        }
        let slot = match free {
            Some(s) => s,
            None => {
                let s = Self::slots(&d);
                let needed = ((s + 1) * DIRENT_SIZE).div_ceil(SECTOR_SIZE) as u32;
                d = self.ensure_capacity(dir, d, needed, MAX_DIR_SECTORS).map_err(|e| match e {
                    StorageError::FileTooLarge => VfsError::NoSpace, o => o.into() })?;
                d.size = ((s + 1) * DIRENT_SIZE) as u32;
                s
            }
        };
        self.write_dirent(&d, slot, ino, kind, name)?;
        self.put_inode(dir, d)?; // persiste o novo tamanho/extent do diretorio
        Ok(())
    }
    fn is_dir_empty(&mut self, d: &Inode) -> Result<bool, StorageError> {
        for slot in 0..Self::slots(d) { if self.read_dirent(d, slot)?.0 != 0 { return Ok(false); } }
        Ok(true)
    }
    fn release(&mut self, ino: u32, i: Inode) -> Result<(), StorageError> {
        self.free_inode(ino)?;
        if i.sectors != 0 { self.free_extent(i.start, i.sectors)?; }
        Ok(())
    }
    fn remove(&mut self, dir: Ino, name: &str, want_dir: bool) -> Result<(), VfsError> {
        let d = self.dir_inode(dir)?;
        let (slot, ino) = self.find_entry(&d, name)?.ok_or(VfsError::NotFound)?;
        let i = self.inode(ino)?;
        if want_dir {
            if i.kind != KIND_DIR { return Err(VfsError::NotDirectory); }
            if !self.is_dir_empty(&i)? { return Err(VfsError::NotEmpty); }
        } else if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        // Primeiro remove a entrada (o nome some), depois libera inode e extent.
        self.extent_write(d.start, slot * DIRENT_SIZE, &[0u8; DIRENT_SIZE])?;
        self.release(ino, i)?;
        Ok(())
    }
}

impl<D: BlockDevice> FileSystem for NextFs2<D> {
    fn name(&self) -> &'static str { "nextfs" }
    fn root(&self) -> Ino { ROOT_INO }

    fn stat(&mut self, ino: Ino) -> Result<Stat, VfsError> {
        let i = self.inode(ino)?;
        Ok(Stat { ino, kind: if i.kind == KIND_DIR { 2 } else { 1 }, size: i.size as u64 })
    }

    fn lookup(&mut self, dir: Ino, name: &str) -> Result<Ino, VfsError> {
        let d = self.dir_inode(dir)?;
        Ok(self.find_entry(&d, name)?.ok_or(VfsError::NotFound)?.1)
    }

    fn create(&mut self, dir: Ino, name: &str, kind: FileKind) -> Result<Ino, VfsError> {
        let d = self.dir_inode(dir)?;
        Self::valid_name(name)?;
        if self.find_entry(&d, name)?.is_some() { return Err(VfsError::Exists); }
        let ino = self.alloc_inode().ok_or(VfsError::NoSpace)?;
        let (k, start, sectors) = match kind {
            FileKind::File => (KIND_FILE, 0, 0),
            FileKind::Dir => {
                let s = self.alloc_extent(1)?;
                if let Err(e) = self.zero_sectors(s, 1) { let _ = self.free_extent(s, 1); return Err(e.into()); }
                (KIND_DIR, s, 1)
            }
        };
        let node = Inode { kind: k, size: 0, start, sectors };
        self.put_inode(ino, node)?;
        if let Err(e) = self.add_entry(dir, name, ino, k) {
            let _ = self.release(ino, node); // desfaz: nao deixa inode orfao
            return Err(e);
        }
        Ok(ino)
    }

    fn read_at(&mut self, ino: Ino, offset: u64, buf: &mut [u8]) -> Result<usize, VfsError> {
        let i = self.inode(ino)?;
        if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        if offset >= i.size as u64 || buf.is_empty() { return Ok(0); }
        let take = min(buf.len(), i.size as usize - offset as usize);
        self.extent_read(i.start, offset as usize, &mut buf[..take])?;
        Ok(take)
    }

    fn write_at(&mut self, ino: Ino, offset: u64, data: &[u8]) -> Result<usize, VfsError> {
        let mut i = self.inode(ino)?;
        if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        if data.is_empty() { return Ok(0); }
        let end = offset.checked_add(data.len() as u64).ok_or(VfsError::FileTooLarge)?;
        if end > MAX_FILE_SECTORS as u64 * SECTOR_SIZE as u64 { return Err(VfsError::FileTooLarge); }
        let needed = (end as usize).div_ceil(SECTOR_SIZE) as u32;
        i = self.ensure_capacity(ino, i, needed, MAX_FILE_SECTORS)?;
        self.extent_write(i.start, offset as usize, data)?;
        if end > i.size as u64 {
            i.size = end as u32;
            self.put_inode(ino, i)?;
        } else {
            self.disk.flush()?; // sobrescrita sem mudar o tamanho: nenhum inode depois para fazer o flush
        }
        Ok(data.len())
    }

    fn truncate(&mut self, ino: Ino, size: u64) -> Result<(), VfsError> {
        let mut i = self.inode(ino)?;
        if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        if size > MAX_FILE_SECTORS as u64 * SECTOR_SIZE as u64 { return Err(VfsError::FileTooLarge); }
        let size = size as u32;
        if size < i.size {
            self.extent_zero(i.start, size as usize, i.size as usize)?;
        } else if size > i.size {
            let needed = (size as usize).div_ceil(SECTOR_SIZE) as u32;
            i = self.ensure_capacity(ino, i, needed, MAX_FILE_SECTORS)?;
        }
        if size != i.size { i.size = size; self.put_inode(ino, i)?; }
        Ok(())
    }

    fn unlink(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> { self.remove(dir, name, false) }
    fn rmdir(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> { self.remove(dir, name, true) }

    fn readdir(&mut self, dir: Ino, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError> {
        let d = self.dir_inode(dir)?;
        let (mut seen, mut count) = (0usize, 0usize);
        'outer: for sec in 0..(Self::slots(&d)).div_ceil(DIRENTS_PER_SECTOR) {
            for k in 0..DIRENTS_PER_SECTOR {
                let slot = sec * DIRENTS_PER_SECTOR + k;
                if slot >= Self::slots(&d) { break 'outer; }
                let (ino, kind, nm, len) = self.read_dirent(&d, slot)?;
                if ino == 0 { continue; }
                if seen < start { seen += 1; continue; }
                if count == out.len() { break 'outer; }
                let name = core::str::from_utf8(&nm[..len as usize]).map_err(|_| VfsError::Io)?;
                out[count] = DirEntry::new(ino, if kind == KIND_DIR { FileKind::Dir } else { FileKind::File }, name);
                count += 1;
            }
        }
        Ok(count)
    }

    fn sync(&mut self) -> Result<(), VfsError> { Ok(()) } // write-through: nada pendente
}

/// C20: o sistema de arquivos do disco: o NextFS **v3** (volume do tamanho da partição, arquivos grandes) para tudo o
/// que é formatado agora; o **v2** (16 MiB, arquivos de até 4 MiB) continua montando os discos instalados antes.
pub enum NextFs<D: BlockDevice> {
    V2(NextFs2<D>),
    V3(super::nextfs3::NextFs3<D>),
}

impl<D: BlockDevice> NextFs<D> {
    /// `true` se o setor 1 do disco é inteiramente zero (disco virgem): só esses são formatados sozinhos.
    pub fn is_blank(disk: &mut D) -> Result<bool, StorageError> { NextFs2::is_blank(disk) }
    /// Monta v3 ou v2 (pela assinatura do superbloco). Nunca grava.
    pub fn mount(mut disk: D) -> Result<Self, StorageError> {
        if super::nextfs3::NextFs3::has_magic(&mut disk) { super::nextfs3::NextFs3::mount(disk).map(NextFs::V3) } else { NextFs2::mount(disk).map(NextFs::V2) }
    }
    /// Formata como v3 (destrutivo).
    pub fn format(disk: D) -> Result<Self, StorageError> { super::nextfs3::NextFs3::format(disk).map(NextFs::V3) }
    pub fn version(&self) -> u32 { match self { NextFs::V2(_) => 2, NextFs::V3(_) => 3 } }
    pub fn into_device(self) -> D { match self { NextFs::V2(f) => f.into_device(), NextFs::V3(f) => f.into_device() } }
    pub fn device_mut(&mut self) -> &mut D { match self { NextFs::V2(f) => f.device_mut(), NextFs::V3(f) => f.device_mut() } }
}

/// C22.8: como o NextFS do disco foi montado (para o log).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JournalInfo { pub region: Option<(u32, u32)>, pub replayed: u32, pub created: bool, pub why_off: &'static str }

impl<D: BlockDevice> NextFs<crate::io::journal::JDisk<D>> {
    /// C22.8: monta com o journal: reaplica a transação pendente (se houver) ANTES de montar, monta, e num v3 sem
    /// journal reserva um (1 MiB). `journal = false` (`fer.disk.journal=0`) monta como na C22.7.
    pub fn mount_journaled(mut disk: crate::io::journal::JDisk<D>, journal: bool) -> Result<(Self, JournalInfo), StorageError> {
        let mut info = JournalInfo::default();
        if !journal { info.why_off = "desligado (fer.disk.journal=0)"; return Self::mount(disk).map(|f| (f, info)); }
        if let Some(r) = super::nextfs3::NextFs3::read_journal_region(&mut disk) {
            match disk.enable(r) { Ok(n) => { info.region = Some(r); info.replayed = n; } Err(_) => info.why_off = "regiao do journal invalida" }
        }
        let mut fs = Self::mount(disk)?;
        if info.region.is_none() && info.why_off.is_empty() {
            match &mut fs {
                NextFs::V2(_) => info.why_off = "NextFS v2 (sem journal)",
                NextFs::V3(f) => match f.reserve_journal(crate::io::journal::JOURNAL_BLOCKS) {
                    Ok(r) => match f.device_mut().enable(r) { Ok(_) => { info.region = Some(r); info.created = true; } Err(_) => info.why_off = "regiao do journal invalida" },
                    Err(_) => info.why_off = "volume pequeno demais para o journal",
                },
            }
        }
        Ok((fs, info))
    }
}

macro_rules! both { ($s:expr, $f:ident => $e:expr) => { match $s { NextFs::V2($f) => $e, NextFs::V3($f) => $e } }; }

impl<D: BlockDevice> FileSystem for NextFs<D> {
    fn name(&self) -> &'static str { "nextfs" }
    fn root(&self) -> Ino { ROOT_INO }
    fn stat(&mut self, ino: Ino) -> Result<Stat, VfsError> { both!(self, f => f.stat(ino)) }
    fn lookup(&mut self, dir: Ino, name: &str) -> Result<Ino, VfsError> { both!(self, f => f.lookup(dir, name)) }
    fn create(&mut self, dir: Ino, name: &str, kind: FileKind) -> Result<Ino, VfsError> { both!(self, f => f.create(dir, name, kind)) }
    fn read_at(&mut self, ino: Ino, offset: u64, buf: &mut [u8]) -> Result<usize, VfsError> { both!(self, f => f.read_at(ino, offset, buf)) }
    fn write_at(&mut self, ino: Ino, offset: u64, data: &[u8]) -> Result<usize, VfsError> { both!(self, f => f.write_at(ino, offset, data)) }
    fn truncate(&mut self, ino: Ino, size: u64) -> Result<(), VfsError> { both!(self, f => f.truncate(ino, size)) }
    fn unlink(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> { both!(self, f => f.unlink(dir, name)) }
    fn rmdir(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> { both!(self, f => f.rmdir(dir, name)) }
    fn readdir(&mut self, dir: Ino, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError> { both!(self, f => f.readdir(dir, start, out)) }
    fn sync(&mut self) -> Result<(), VfsError> { both!(self, f => f.sync()) }
}

#[cfg(test)]
pub(crate) mod testdisk {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use crate::io::storage::{BlockDevice, StorageError, SECTOR_SIZE};
    pub struct MemDisk { pub sectors: std::vec::Vec<[u8; SECTOR_SIZE]>, pub writes: usize }
    impl MemDisk {
        pub fn new(n: usize) -> Self { Self { sectors: std::vec![[0; SECTOR_SIZE]; n], writes: 0 } }
    }
    impl BlockDevice for MemDisk {
        fn sector_count(&self) -> u32 { self.sectors.len() as u32 }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            out.copy_from_slice(self.sectors.get(lba as usize).ok_or(StorageError::OutOfRange)?); Ok(())
        }
        fn write_sector(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            self.sectors.get_mut(lba as usize).ok_or(StorageError::OutOfRange)?.copy_from_slice(d);
            self.writes += 1; Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::testdisk::MemDisk;
    use super::*;
    fn fresh() -> NextFs2<MemDisk> { NextFs2::format(MemDisk::new(4096)).unwrap() }

    #[test]
    fn format_mount_roundtrip_and_blank_detection() {
        let mut d = MemDisk::new(4096);
        assert!(NextFs2::is_blank(&mut d).unwrap());
        let fs = NextFs2::format(d).unwrap();
        let mut d = fs.into_device();
        assert!(!NextFs2::is_blank(&mut d).unwrap());
        let mut fs = NextFs2::mount(d).unwrap();
        assert_eq!(fs.stat(ROOT_INO).unwrap().kind, 2);
    }

    #[test]
    fn mount_rejects_foreign_and_v1_magic_and_corruption() {
        let mut d = MemDisk::new(4096);
        d.sectors[1][..8].copy_from_slice(b"NEXTFS01");
        assert!(matches!(NextFs2::mount(d), Err(StorageError::InvalidFilesystem)));
        let mut d = NextFs2::format(MemDisk::new(4096)).unwrap().into_device();
        d.sectors[1][100] ^= 1; // corrompe o superbloco
        assert!(matches!(NextFs2::mount(d), Err(StorageError::Corrupt)));
        let mut d = NextFs2::format(MemDisk::new(4096)).unwrap().into_device();
        d.sectors[INODE_LBA as usize][5] ^= 1; // corrompe o inode raiz
        assert!(matches!(NextFs2::mount(d), Err(StorageError::Corrupt)));
    }

    #[test]
    fn nested_directories_persist_across_remount() {
        let mut fs = fresh();
        let home = fs.create(ROOT_INO, "home", FileKind::Dir).unwrap();
        let user = fs.create(home, "user", FileKind::Dir).unwrap();
        let f = fs.create(user, "a.txt", FileKind::File).unwrap();
        fs.write_at(f, 0, b"conteudo persistente").unwrap();
        let mut fs = NextFs2::mount(fs.into_device()).unwrap();
        let home = fs.lookup(ROOT_INO, "home").unwrap();
        let user = fs.lookup(home, "user").unwrap();
        let f = fs.lookup(user, "a.txt").unwrap();
        let mut b = [0u8; 64];
        let n = fs.read_at(f, 0, &mut b).unwrap();
        assert_eq!(&b[..n], b"conteudo persistente");
        assert_eq!(fs.stat(user).unwrap().kind, 2);
    }

    #[test]
    fn partial_write_append_and_growth_across_relocation() {
        let mut fs = fresh();
        let f = fs.create(ROOT_INO, "g.bin", FileKind::File).unwrap();
        fs.write_at(f, 0, &[1u8; 100]).unwrap();
        fs.write_at(f, 50, &[2u8; 10]).unwrap(); // in-place parcial
        let mut b = [0u8; 100];
        fs.read_at(f, 0, &mut b).unwrap();
        assert_eq!((b[49], b[50], b[59], b[60]), (1, 2, 2, 1));
        // cresce muito alem da capacidade: relocacao do extent preserva o conteudo
        let big: std::vec::Vec<u8> = (0..5000u32).map(|x| (x % 251) as u8).collect();
        fs.write_at(f, 100, &big).unwrap();
        assert_eq!(fs.stat(f).unwrap().size, 5100);
        let mut out = std::vec![0u8; 5100];
        assert_eq!(fs.read_at(f, 0, &mut out).unwrap(), 5100);
        assert_eq!(&out[..50], &[1u8; 50]);
        assert_eq!(&out[100..], &big[..]);
        // lacuna le como zero
        fs.write_at(f, 6000, b"Z").unwrap();
        let mut gap = [9u8; 4];
        fs.read_at(f, 5200, &mut gap).unwrap();
        assert_eq!(gap, [0; 4]);
    }

    /// C18: disco com cache de escrita volatil, como um disco de verdade: `write_sector_nf` fica no cache; `flush` (ou
    /// um `write_sector`, que e gravar + FLUSH CACHE) leva tudo ao meio fisico. Guarda o meio a cada flush.
    struct CacheDisk { media: Vec<[u8; SECTOR_SIZE]>, pending: Vec<(u32, [u8; SECTOR_SIZE])>, flushes: usize, data_writes: usize, snaps: Vec<Vec<[u8; SECTOR_SIZE]>> }
    impl CacheDisk {
        fn commit(&mut self) { for (l, d) in self.pending.drain(..) { self.media[l as usize] = d; } self.flushes += 1; if self.snaps.len() < 400 { self.snaps.push(self.media.clone()); } }
    }
    impl BlockDevice for CacheDisk {
        fn sector_count(&self) -> u32 { self.media.len() as u32 }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            let v = self.pending.iter().rev().find(|(l, _)| *l == lba).map(|(_, d)| *d).or_else(|| self.media.get(lba as usize).copied());
            *out = v.ok_or(StorageError::OutOfRange)?; Ok(())
        }
        fn write_sector(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.pending.push((lba, *d)); self.commit(); Ok(()) }
        fn write_sector_nf(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.pending.push((lba, *d)); self.data_writes += 1; Ok(()) }
        fn flush(&mut self) -> Result<(), StorageError> { self.commit(); Ok(()) }
    }

    #[test]
    fn c18_big_append_flushes_per_commit_not_per_sector_and_survives_a_crash_at_any_flush() {
        let mut fs = NextFs2::format(CacheDisk { media: std::vec![[0; SECTOR_SIZE]; 8192], pending: Vec::new(), flushes: 0, data_writes: 0, snaps: Vec::new() }).unwrap();
        fs.disk.snaps.clear();
        let f0 = fs.disk.flushes;
        let f = fs.create(ROOT_INO, "r1.bin", FileKind::File).unwrap();
        let body: Vec<u8> = (0..600_000u32).map(|i| (i * 31 % 251) as u8).collect();
        for c in body.chunks(16 * 1024) { let at = fs.stat(f).unwrap().size; fs.write_at(f, at, c).unwrap(); }
        let flushes = fs.disk.flushes - f0;
        // ~1172 setores de dados + as copias das relocacoes: antes era um FLUSH por setor; agora alguns por gravacao
        assert!(fs.disk.data_writes > 1500, "{}", fs.disk.data_writes);
        assert!(flushes < 200, "flushes: {}", flushes);
        let mut back = std::vec![0u8; body.len()];
        assert_eq!(fs.read_at(f, 0, &mut back).unwrap(), body.len());
        assert!(back == body);
        // queda depois de qualquer flush: o volume monta e o arquivo, se existe, tem exatamente o comeco do conteudo
        let snaps = core::mem::take(&mut fs.disk.snaps);
        for (k, m) in snaps.into_iter().enumerate() {
            let mut fs2 = NextFs2::mount(MemDisk { sectors: m, writes: 0 }).unwrap_or_else(|e| panic!("queda no flush {}: {:?}", k, e));
            if let Ok(g) = fs2.lookup(ROOT_INO, "r1.bin") {
                let n = fs2.stat(g).unwrap().size as usize;
                let mut b = std::vec![0u8; n];
                fs2.read_at(g, 0, &mut b).unwrap();
                assert!(b[..] == body[..n], "queda no flush {}: conteudo errado ({} bytes)", k, n);
            }
        }
    }

    #[test]
    fn truncate_zeroes_tail_and_unlink_frees_space() {
        let mut fs = fresh();
        let free0 = fs.free_sectors();
        let f = fs.create(ROOT_INO, "t", FileKind::File).unwrap();
        fs.write_at(f, 0, &[7u8; 900]).unwrap();
        fs.truncate(f, 10).unwrap();
        fs.write_at(f, 20, b"Q").unwrap();
        let mut b = [1u8; 21];
        fs.read_at(f, 0, &mut b).unwrap();
        assert_eq!(&b[10..20], &[0u8; 10]); // nao vaza os 7s antigos
        assert_eq!(b[20], b'Q');
        fs.unlink(ROOT_INO, "t").unwrap();
        assert_eq!(fs.free_sectors(), free0);
        assert_eq!(fs.lookup(ROOT_INO, "t"), Err(VfsError::NotFound));
    }

    #[test]
    fn directory_rules() {
        let mut fs = fresh();
        let d = fs.create(ROOT_INO, "d", FileKind::Dir).unwrap();
        fs.create(d, "f", FileKind::File).unwrap();
        assert_eq!(fs.create(ROOT_INO, "d", FileKind::Dir), Err(VfsError::Exists));
        assert_eq!(fs.rmdir(ROOT_INO, "d"), Err(VfsError::NotEmpty));
        assert_eq!(fs.unlink(ROOT_INO, "d"), Err(VfsError::IsDirectory));
        assert_eq!(fs.rmdir(d, "f"), Err(VfsError::NotDirectory));
        assert_eq!(fs.create(ROOT_INO, "a/b", FileKind::File), Err(VfsError::InvalidArgument));
        assert_eq!(fs.create(ROOT_INO, "..", FileKind::File), Err(VfsError::InvalidArgument));
        assert_eq!(fs.create(ROOT_INO, "has space", FileKind::File), Err(VfsError::InvalidArgument));
        let long = "x".repeat(NAME_MAX + 1);
        assert_eq!(fs.create(ROOT_INO, &long, FileKind::File), Err(VfsError::NameTooLong));
        fs.unlink(d, "f").unwrap();
        fs.rmdir(ROOT_INO, "d").unwrap();
    }

    #[test]
    fn directory_grows_beyond_one_sector_and_readdir_pages() {
        let mut fs = fresh();
        let free0 = fs.free_sectors();
        for i in 0..40 { fs.create(ROOT_INO, &std::format!("file{i:02}"), FileKind::File).unwrap(); }
        let mut all = [DirEntry::EMPTY; 64];
        assert_eq!(fs.readdir(ROOT_INO, 0, &mut all).unwrap(), 40);
        assert_eq!(all[39].name(), "file39");
        let mut page = [DirEntry::EMPTY; 7];
        assert_eq!(fs.readdir(ROOT_INO, 35, &mut page).unwrap(), 5);
        assert_eq!(page[0].name(), "file35");
        // remove um do meio, slot e reaproveitado
        fs.unlink(ROOT_INO, "file10").unwrap();
        fs.create(ROOT_INO, "novo", FileKind::File).unwrap();
        assert_eq!(fs.readdir(ROOT_INO, 0, &mut all).unwrap(), 40);
        assert_eq!(all[10].name(), "novo");
        for i in 0..40 { let n = std::format!("file{i:02}"); let _ = fs.unlink(ROOT_INO, &n); }
        fs.unlink(ROOT_INO, "novo").unwrap();
        assert!(fs.free_sectors() <= free0 && free0 - fs.free_sectors() <= 8); // so o extent do dir cresceu
    }

    #[test]
    fn no_space_and_too_large_are_reported() {
        let mut fs = NextFs2::format(MemDisk::new(DATA_LBA as usize + 16)).unwrap();
        let f = fs.create(ROOT_INO, "big", FileKind::File).unwrap();
        assert_eq!(fs.write_at(f, 0, &[1u8; 20 * SECTOR_SIZE]), Err(VfsError::NoSpace));
        let huge = MAX_FILE_SECTORS as u64 * SECTOR_SIZE as u64;
        assert_eq!(fs.write_at(f, huge, b"x"), Err(VfsError::FileTooLarge));
        assert_eq!(fs.write_at(f, u64::MAX, b"x"), Err(VfsError::FileTooLarge));
        assert_eq!(fs.stat(f).unwrap().size, 0); // falha nao altera o arquivo
    }

    #[test]
    fn a_multi_megabyte_file_grows_by_chunks_and_reads_back_intact() {
        let mut fs = NextFs2::format(MemDisk::new(MAX_SECTORS as usize)).unwrap();
        let f = fs.create(ROOT_INO, "grande", FileKind::File).unwrap();
        let total = 3 * 1024 * 1024 + 777; // > 512 KiB (limite antigo), nao multiplo de setor
        let pat = |i: usize| (i.wrapping_mul(2654435761) >> 7) as u8;
        let mut off = 0usize;
        while off < total {
            let n = (total - off).min(8192);
            let chunk: Vec<u8> = (off..off + n).map(pat).collect();
            assert_eq!(fs.write_at(f, off as u64, &chunk), Ok(n), "off {off}");
            off += n;
        }
        assert_eq!(fs.stat(f).unwrap().size as usize, total);
        let mut back = vec![0u8; total];
        assert_eq!(fs.read_at(f, 0, &mut back), Ok(total));
        assert!(back.iter().enumerate().all(|(i, b)| *b == pat(i)), "conteudo identico");
        // o teto novo (4 MiB) e a borda: um byte alem falha sem alterar o arquivo
        let max = MAX_FILE_SECTORS as u64 * SECTOR_SIZE as u64;
        assert_eq!(fs.write_at(f, max, b"x"), Err(VfsError::FileTooLarge));
        assert_eq!(fs.stat(f).unwrap().size as usize, total);
        // apagar devolve o espaco todo
        let free_before = fs.free_sectors();
        fs.unlink(ROOT_INO, "grande").unwrap();
        assert!(fs.free_sectors() > free_before + 6000);
    }

    #[test]
    fn read_dir_as_file_is_rejected() {
        let mut fs = fresh();
        let mut b = [0u8; 4];
        assert_eq!(fs.read_at(ROOT_INO, 0, &mut b), Err(VfsError::IsDirectory));
        assert_eq!(fs.write_at(ROOT_INO, 0, b"x"), Err(VfsError::IsDirectory));
        assert_eq!(fs.lookup(999, "x"), Err(VfsError::NotFound));
    }

    /// C17: o Instalador (Ring 3, `fer-install`) formata a particao de dados; o kernel tem de montar o resultado e
    /// usa-lo como raiz (criar pasta, gravar e ler arquivo) exatamente como um volume que ele mesmo formatou.
    #[test]
    fn volume_formatted_by_the_installer_mounts_in_the_kernel() {
        struct Flat(std::vec::Vec<u8>);
        impl fer_install::Block for Flat {
            fn block_size(&self) -> u32 { 512 }
            fn blocks(&self) -> u64 { (self.0.len() / 512) as u64 }
            fn read(&mut self, lba: u64, count: u32, out: &mut std::vec::Vec<u8>) -> Result<(), std::string::String> {
                let a = lba as usize * 512; out.extend_from_slice(&self.0[a..a + count as usize * 512]); Ok(())
            }
            fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), std::string::String> {
                let a = lba as usize * 512; self.0[a..a + data.len()].copy_from_slice(data); Ok(())
            }
        }
        let n = 32768usize;
        let mut flat = Flat(std::vec![0xA5u8; n * 512]); // lixo antes: o formatador zera os metadados
        fer_install::nextfs::format_v2(&mut flat, 0, n as u64).unwrap(); // C20: o formato dos discos instalados antes
        let mut disk = MemDisk::new(n);
        for (i, s) in disk.sectors.iter_mut().enumerate() { s.copy_from_slice(&flat.0[i * 512..(i + 1) * 512]); }
        let mut fs = NextFs2::mount(disk).expect("o kernel monta o volume do Instalador");
        let ino = fs.create(ROOT_INO, "ola.txt", FileKind::File).unwrap();
        assert_eq!(fs.write_at(ino, 0, b"instalado pelo Instalador").unwrap(), 25);
        let mut buf = [0u8; 64];
        assert_eq!(fs.read_at(ino, 0, &mut buf).unwrap(), 25);
        assert_eq!(&buf[..25], b"instalado pelo Instalador");
        let fresh = NextFs2::format(MemDisk::new(n)).unwrap();
        assert_eq!(fs.free_sectors() + 1, fresh.free_sectors(), "mesmo espaco livre que um volume do kernel (menos o arquivo)");
    }
}

/// C22.5: ferramenta de teste do lado do host. Grava um arquivo dentro do NextFS de uma imagem de disco (para os testes do
/// QEMU porem um video grande no disco do sistema instalado sem passar pelo pendrive emulado, que e lento):
/// `FER_IMG=disco.img FER_IMG_LBA=<setor da particao> FER_IMG_SECTORS=<setores> FER_PUT=arquivo.mp4 FER_PUT_DST=downloads/x.mp4
///  cargo test -p fer-kernel --lib c225_grava_arquivo_na_imagem -- --ignored`
#[cfg(test)]
mod put_tool {
    use super::*;
    use crate::fs::vfs::{FileKind, FileSystem};
    use crate::io::storage::{BlockDevice, StorageError, SECTOR_SIZE};
    use std::io::{Read, Seek, SeekFrom, Write};

    struct FileDisk { f: std::fs::File, base: u64, n: u32 }
    impl BlockDevice for FileDisk {
        fn sector_count(&self) -> u32 { self.n }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            self.f.seek(SeekFrom::Start((self.base + lba as u64) * 512)).map_err(|_| StorageError::Io)?;
            self.f.read_exact(out).map_err(|_| StorageError::Io)
        }
        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            self.f.seek(SeekFrom::Start((self.base + lba as u64) * 512)).map_err(|_| StorageError::Io)?;
            self.f.write_all(data).map_err(|_| StorageError::Io)
        }
    }

    #[test]
    #[ignore]
    fn c225_grava_arquivo_na_imagem() {
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("falta {k}"));
        let f = std::fs::OpenOptions::new().read(true).write(true).open(env("FER_IMG")).unwrap();
        let disk = FileDisk { f, base: env("FER_IMG_LBA").parse().unwrap(), n: env("FER_IMG_SECTORS").parse().unwrap() };
        let mut fs = NextFs::mount(disk).expect("NextFS na particao");
        let data = std::fs::read(env("FER_PUT")).unwrap();
        let dst = env("FER_PUT_DST");
        let mut dir = fs.root();
        let parts: std::vec::Vec<&str> = dst.split('/').filter(|p| !p.is_empty()).collect();
        for d in &parts[..parts.len() - 1] {
            dir = match fs.lookup(dir, d) { Ok(i) => i, Err(_) => fs.create(dir, d, FileKind::Dir).unwrap() };
        }
        let name = parts[parts.len() - 1];
        let _ = fs.unlink(dir, name);
        let ino = fs.create(dir, name, FileKind::File).unwrap();
        for (k, c) in data.chunks(1 << 20).enumerate() { fs.write_at(ino, (k << 20) as u64, c).unwrap(); }
        fs.sync().unwrap();
        std::println!("gravado {} ({} bytes)", dst, data.len());
    }
}
