//! NextFS v3 (C20) — o disco inteiro e arquivos grandes.
//!
//! O v2 tinha teto de 16 MiB por volume e 4 MiB por arquivo (um extent contíguo por arquivo, bitmap de 8 setores em
//! memória): copiar um vídeo para o disco do sistema falhava. O v3 mantém as ideias do v2 (inodes com CRC, diretórios
//! de entradas de 64 bytes, sem journal, ordem de gravação segura) e muda o que limitava:
//!
//! ```text
//!   bloco = 4 KiB (8 setores); endereços de bloco de 32 bits (até 16 TiB)
//!   bloco 0                 setor 1 = superbloco ("NEXTFS03", CRC32 nos últimos 4 bytes)
//!   1 .. 1+bm               bitmap de blocos (1 bit por bloco), lido e gravado setor a setor (não fica em memória)
//!   ..                      tabela de inodes (128 bytes cada, de 1024 a 65536 conforme o volume)
//!   data_start ..           dados
//! ```
//! Inode (128 bytes): `kind:u8 @0`, `n_ext:u32 @4`, `size:u64 @8`, `blocks:u32 @16` (blocos alocados),
//! `indirect:u32 @20` (bloco com mais 512 extents, 0 = nenhum), 12 extents `(início:u32, blocos:u32)` @24..120,
//! `crc32:u32 @124`. Até 12 + 512 extents por arquivo; crescer tenta primeiro emendar o último extent (cópia sequencial
//! fica com poucos extents).
//!
//! Invariante (a mesma do v2): bytes alocados além de `size` são zero.
//!
//! Durabilidade, sem journal: bitmap e dados gravados sem flush → `flush` → inode (commit) → só então o bitmap libera
//! o que saiu. Uma queda no meio pode vazar blocos; nunca aponta um inode válido para dados que não existem.
use crate::fs::vfs::{DirEntry, FileKind, FileSystem, Ino, Stat, VfsError, NAME_MAX};
use crate::io::storage::{BlockDevice, StorageError, SECTOR_SIZE};
use core::cmp::min;

pub const MAGIC3: &[u8; 8] = b"NEXTFS03";
pub const SUPERBLOCK_LBA: u32 = 1;
pub const BLOCK: usize = 4096;
pub const SPB: u32 = (BLOCK / SECTOR_SIZE) as u32; // setores por bloco
const BITS_PER_SECTOR: u32 = (SECTOR_SIZE * 8) as u32;
pub const INODE_SIZE: usize = 128;
const INODES_PER_SECTOR: u32 = (SECTOR_SIZE / INODE_SIZE) as u32;
const INODES_PER_BLOCK: u32 = (BLOCK / INODE_SIZE) as u32;
pub const MIN_INODES: u32 = 1024;
pub const MAX_INODES: u32 = 65536;
pub const ROOT_INO: Ino = 1;
const INLINE_EXT: usize = 12;
const EXT_PER_SECTOR: usize = SECTOR_SIZE / 8;
const IND_EXT: usize = BLOCK / 8;
pub const MAX_EXT: usize = INLINE_EXT + IND_EXT;
const DIRENT_SIZE: usize = 64;
const KIND_FREE: u8 = 0;
const KIND_FILE: u8 = 1;
const KIND_DIR: u8 = 2;

pub use super::nextfs::crc32;

/// Geometria derivada do tamanho do volume (o formatador do Instalador faz a mesma conta).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry { pub total: u32, pub nblocks: u32, pub bm_start: u32, pub bm_blocks: u32, pub ino_start: u32, pub ino_count: u32, pub data_start: u32 }

impl Geometry {
    pub fn for_sectors(total: u32) -> Option<Geometry> {
        let nblocks = total / SPB;
        let bm_blocks = nblocks.div_ceil(BITS_PER_SECTOR * SPB);
        let ino_count = (nblocks / 64).clamp(MIN_INODES, MAX_INODES).div_ceil(INODES_PER_BLOCK) * INODES_PER_BLOCK;
        let ino_start = 1 + bm_blocks;
        let data_start = ino_start + ino_count / INODES_PER_BLOCK;
        if nblocks < data_start + 16 { return None; }
        Some(Geometry { total, nblocks, bm_start: 1, bm_blocks, ino_start, ino_count, data_start })
    }
    fn words(&self) -> [u32; 10] { [3, self.total, self.nblocks, self.bm_start, self.bm_blocks, self.ino_start, self.ino_count, self.data_start, ROOT_INO, BLOCK as u32] }
}

#[derive(Clone, Copy, Debug)]
struct Ext { start: u32, len: u32 }

#[derive(Clone, Copy)]
struct Inode { kind: u8, n_ext: u32, size: u64, blocks: u32, ind: u32, ext: [Ext; INLINE_EXT] }

impl Inode {
    const EMPTY: Inode = Inode { kind: KIND_FREE, n_ext: 0, size: 0, blocks: 0, ind: 0, ext: [Ext { start: 0, len: 0 }; INLINE_EXT] };
    fn new(kind: u8) -> Inode { Inode { kind, ..Inode::EMPTY } }
}

pub struct NextFs3<D: BlockDevice> {
    disk: D,
    g: Geometry,
    /// Onde começar a procurar bloco livre (fim da última alocação).
    hint: u32,
    ino_hint: u32,
}

fn le32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }

impl<D: BlockDevice> NextFs3<D> {
    /// `true` se o setor 1 tem a assinatura do v3 (sem conferir o resto).
    pub fn has_magic(disk: &mut D) -> bool {
        let mut s = [0u8; SECTOR_SIZE];
        disk.read_sector(SUPERBLOCK_LBA, &mut s).is_ok() && &s[0..8] == MAGIC3
    }

    /// Monta um volume existente. Nunca formata nem grava.
    pub fn mount(mut disk: D) -> Result<Self, StorageError> {
        let mut sb = [0u8; SECTOR_SIZE];
        disk.read_sector(SUPERBLOCK_LBA, &mut sb)?;
        if &sb[0..8] != MAGIC3 { return Err(StorageError::InvalidFilesystem); }
        if crc32(&sb[..508]) != le32(&sb, 508) { return Err(StorageError::Corrupt); }
        let g = Geometry::for_sectors(le32(&sb, 12)).ok_or(StorageError::InvalidFilesystem)?;
        // o volume precisa caber no dispositivo e bater com a conta da geometria
        if g.total > disk.sector_count() || (0..10).any(|k| le32(&sb, 8 + 4 * k) != g.words()[k]) { return Err(StorageError::InvalidFilesystem); }
        let mut fs = Self { disk, g, hint: g.data_start, ino_hint: 2 };
        match fs.inode(ROOT_INO as u32) {
            Ok(r) if r.kind == KIND_DIR => Ok(fs),
            _ => Err(StorageError::Corrupt),
        }
    }

    /// Formata o volume inteiro do dispositivo (destrutivo).
    pub fn format(mut disk: D) -> Result<Self, StorageError> {
        let g = Geometry::for_sectors(disk.sector_count()).ok_or(StorageError::OutOfRange)?;
        let zero = [0u8; SECTOR_SIZE];
        // metadados zerados (bitmap e inodes); o superbloco vai por último
        for lba in 0..g.data_start * SPB { disk.write_sector_nf(lba, &zero)?; }
        let mut fs = Self { disk, g, hint: g.data_start, ino_hint: 2 };
        fs.set_bits(0, g.data_start, true)?;
        // bits além do fim do volume, no último setor do bitmap, ficam "usados"
        let bits_total = g.bm_blocks * SPB * BITS_PER_SECTOR;
        let tail_first = g.nblocks;
        let tail_last = bits_total;
        if tail_last > tail_first { fs.set_bits(tail_first, tail_last - tail_first, true)?; }
        fs.disk.flush()?;
        fs.write_inode(ROOT_INO as u32, &Inode::new(KIND_DIR))?;
        let mut sb = [0u8; SECTOR_SIZE];
        sb[0..8].copy_from_slice(MAGIC3);
        for (k, w) in g.words().iter().enumerate() { sb[8 + 4 * k..12 + 4 * k].copy_from_slice(&w.to_le_bytes()); }
        let c = crc32(&sb[..508]);
        sb[508..512].copy_from_slice(&c.to_le_bytes());
        fs.disk.flush()?;
        fs.disk.write_sector(SUPERBLOCK_LBA, &sb)?;
        Ok(fs)
    }

    pub fn into_device(self) -> D { self.disk }
    pub fn device(&self) -> &D { &self.disk }
    pub fn device_mut(&mut self) -> &mut D { &mut self.disk }

    /// C22.8: região do journal gravada no superbloco (`"JRNL" @64`, LBA @68, setores @72), se houver. Lê o setor 1
    /// cru (antes de montar: a transação pendente tem que ser reaplicada antes de qualquer leitura do NextFS).
    pub fn read_journal_region(disk: &mut D) -> Option<(u32, u32)> {
        let mut sb = [0u8; SECTOR_SIZE];
        disk.read_sector(SUPERBLOCK_LBA, &mut sb).ok()?;
        if &sb[0..8] != MAGIC3 || crc32(&sb[..508]) != le32(&sb, 508) || &sb[64..68] != b"JRNL" { return None; }
        Some((le32(&sb, 68), le32(&sb, 72)))
    }

    /// C22.8: reserva `blocks` blocos seguidos para o journal (procura do fim do volume para trás, só no último quarto)
    /// e grava a região no superbloco. Já reservado: devolve a região. Volumes com menos de 16x isso livre: `NoSpace`.
    /// Os blocos ficam marcados no bitmap: um kernel antigo vê só 1 MiB a menos.
    pub fn reserve_journal(&mut self, blocks: u32) -> Result<(u32, u32), StorageError> {
        if let Some(r) = Self::read_journal_region(&mut self.disk) { return Ok(r); }
        if self.free_blocks()? < blocks * 16 { return Err(StorageError::NoSpace); }
        let floor = self.g.data_start.max(self.g.nblocks - (self.g.nblocks - self.g.data_start) / 4);
        let mut c = (u32::MAX, [0u8; SECTOR_SIZE]);
        let (mut run, mut b, mut found) = (0u32, self.g.nblocks, None);
        while b > floor {
            b -= 1;
            if self.is_free(b, &mut c)? { run += 1; if run == blocks { found = Some(b); break; } } else { run = 0; }
        }
        let start = found.ok_or(StorageError::NoSpace)?;
        self.set_bits(start, blocks, true)?;
        let zero = [0u8; SECTOR_SIZE];
        self.disk.write_sector_nf(start * SPB, &zero)?; // cabeçalho do journal vazio
        self.disk.flush()?;
        let mut sb = [0u8; SECTOR_SIZE];
        self.disk.read_sector(SUPERBLOCK_LBA, &mut sb)?;
        sb[64..68].copy_from_slice(b"JRNL");
        sb[68..72].copy_from_slice(&(start * SPB).to_le_bytes());
        sb[72..76].copy_from_slice(&(blocks * SPB).to_le_bytes());
        let c = crc32(&sb[..508]);
        sb[508..512].copy_from_slice(&c.to_le_bytes());
        self.disk.write_sector(SUPERBLOCK_LBA, &sb)?;
        self.disk.flush()?;
        Ok((start * SPB, blocks * SPB))
    }
    pub fn geometry(&self) -> Geometry { self.g }

    /// Blocos livres (varre o bitmap: só para diagnóstico e testes).
    pub fn free_blocks(&mut self) -> Result<u32, StorageError> {
        let mut n = 0;
        let mut s = [0u8; SECTOR_SIZE];
        for k in 0..self.g.bm_blocks * SPB {
            self.disk.read_sector(self.g.bm_start * SPB + k, &mut s)?;
            n += s.iter().map(|b| b.count_zeros()).sum::<u32>();
        }
        Ok(n)
    }

    // ------------------------------------------------------------------ bitmap (setor a setor, pelo cache do disco)
    fn bm_lba(&self, blk: u32) -> u32 { self.g.bm_start * SPB + blk / BITS_PER_SECTOR }
    fn set_bits(&mut self, first: u32, count: u32, used: bool) -> Result<(), StorageError> {
        let mut b = first;
        let end = first + count;
        let mut s = [0u8; SECTOR_SIZE];
        while b < end {
            let lba = self.bm_lba(b);
            self.disk.read_sector(lba, &mut s)?;
            let sec_end = min(end, (b / BITS_PER_SECTOR + 1) * BITS_PER_SECTOR);
            for x in b..sec_end {
                let bit = (x % BITS_PER_SECTOR) as usize;
                if used { s[bit / 8] |= 1 << (bit % 8) } else { s[bit / 8] &= !(1 << (bit % 8)) }
            }
            if !used { self.disk.note_free(); }
            self.disk.write_sector_nf(lba, &s)?;
            b = sec_end;
        }
        Ok(())
    }
    fn is_free(&mut self, blk: u32, cache: &mut (u32, [u8; SECTOR_SIZE])) -> Result<bool, StorageError> {
        let lba = self.bm_lba(blk);
        if cache.0 != lba { self.disk.read_sector(lba, &mut cache.1)?; cache.0 = lba; }
        let bit = (blk % BITS_PER_SECTOR) as usize;
        Ok(cache.1[bit / 8] & (1 << (bit % 8)) == 0)
    }
    /// Quantos blocos livres seguidos a partir de `blk` (até `want`); marca-os usados.
    fn take_at(&mut self, blk: u32, want: u32) -> Result<u32, StorageError> {
        let mut c = (u32::MAX, [0u8; SECTOR_SIZE]);
        let mut n = 0;
        while n < want && blk + n < self.g.nblocks && self.is_free(blk + n, &mut c)? { n += 1; }
        if n > 0 { self.set_bits(blk, n, true)?; self.hint = blk + n; }
        Ok(n)
    }
    /// Primeiro bloco livre a partir da dica (dá a volta uma vez) e a corrida livre a partir dele, até `want`.
    fn alloc_run(&mut self, want: u32) -> Result<Ext, StorageError> {
        let (d0, n) = (self.g.data_start, self.g.nblocks);
        let mut c = (u32::MAX, [0u8; SECTOR_SIZE]);
        let start = if self.hint < d0 || self.hint >= n { d0 } else { self.hint };
        let mut b = start;
        let mut wrapped = false;
        loop {
            if b >= n { if wrapped { break; } wrapped = true; b = d0; }
            if wrapped && b >= start { break; }
            // setor inteiro ocupado: pula 4096 blocos de uma vez
            let lba = self.bm_lba(b);
            if c.0 != lba { self.disk.read_sector(lba, &mut c.1)?; c.0 = lba; }
            if b % BITS_PER_SECTOR == 0 && c.1.iter().all(|&x| x == 0xFF) { b += BITS_PER_SECTOR; continue; }
            if self.is_free(b, &mut c)? {
                let got = self.take_at(b, want)?;
                return Ok(Ext { start: b, len: got });
            }
            b += 1;
        }
        Err(StorageError::NoSpace)
    }

    // ------------------------------------------------------------------ inodes
    fn ino_lba(&self, ino: u32) -> u32 { self.g.ino_start * SPB + (ino - 1) / INODES_PER_SECTOR }
    fn inode_raw(&mut self, ino: u32) -> Result<([u8; SECTOR_SIZE], usize), StorageError> {
        if ino == 0 || ino > self.g.ino_count { return Err(StorageError::NotFound); }
        let mut s = [0u8; SECTOR_SIZE];
        self.disk.read_sector(self.ino_lba(ino), &mut s)?;
        Ok((s, ((ino - 1) % INODES_PER_SECTOR) as usize * INODE_SIZE))
    }
    fn inode(&mut self, ino: u32) -> Result<Inode, StorageError> {
        let (s, o) = self.inode_raw(ino)?;
        let r = &s[o..o + INODE_SIZE];
        if r[0] == KIND_FREE { return Err(StorageError::NotFound); }
        if crc32(&r[..124]) != le32(r, 124) || (r[0] != KIND_FILE && r[0] != KIND_DIR) { return Err(StorageError::Corrupt); }
        let mut i = Inode { kind: r[0], n_ext: le32(r, 4), size: u64::from_le_bytes(r[8..16].try_into().unwrap()), blocks: le32(r, 16), ind: le32(r, 20), ext: Inode::EMPTY.ext };
        for k in 0..INLINE_EXT { i.ext[k] = Ext { start: le32(r, 24 + 8 * k), len: le32(r, 28 + 8 * k) }; }
        let bad_blk = |b: u32| b < self.g.data_start || b >= self.g.nblocks;
        if i.n_ext as usize > MAX_EXT || (i.n_ext as usize > INLINE_EXT && bad_blk(i.ind)) || i.size > i.blocks as u64 * BLOCK as u64 {
            return Err(StorageError::Corrupt);
        }
        Ok(i)
    }
    /// Grava o inode (com flush ANTES: os dados e o bitmap gravados sem flush chegam ao disco antes do commit).
    fn write_inode(&mut self, ino: u32, i: &Inode) -> Result<(), StorageError> {
        let (mut s, o) = self.inode_raw(ino)?;
        let r = &mut s[o..o + INODE_SIZE];
        r.fill(0);
        if i.kind != KIND_FREE {
            r[0] = i.kind;
            r[4..8].copy_from_slice(&i.n_ext.to_le_bytes());
            r[8..16].copy_from_slice(&i.size.to_le_bytes());
            r[16..20].copy_from_slice(&i.blocks.to_le_bytes());
            r[20..24].copy_from_slice(&i.ind.to_le_bytes());
            for k in 0..INLINE_EXT {
                r[24 + 8 * k..28 + 8 * k].copy_from_slice(&i.ext[k].start.to_le_bytes());
                r[28 + 8 * k..32 + 8 * k].copy_from_slice(&i.ext[k].len.to_le_bytes());
            }
            let c = crc32(&r[..124]);
            r[124..128].copy_from_slice(&c.to_le_bytes());
        }
        self.disk.flush()?;
        self.disk.write_sector(self.ino_lba(ino), &s)
    }
    fn alloc_inode(&mut self) -> Result<u32, StorageError> {
        let n = self.g.ino_count;
        let start = self.ino_hint.clamp(2, n);
        let mut ino = start;
        loop {
            let (s, o) = self.inode_raw(ino)?;
            if s[o] == KIND_FREE { self.ino_hint = ino + 1; return Ok(ino); }
            ino = if ino >= n { 2 } else { ino + 1 };
            if ino == start { return Err(StorageError::NoSpace); }
        }
    }

    // ------------------------------------------------------------------ extents
    fn ind_lba(i: &Inode, k: usize) -> u32 { i.ind * SPB + ((k - INLINE_EXT) / EXT_PER_SECTOR) as u32 }
    fn ext_get(&mut self, i: &Inode, k: usize) -> Result<Ext, StorageError> {
        let e = if k < INLINE_EXT { i.ext[k] } else {
            let mut s = [0u8; SECTOR_SIZE];
            self.disk.read_sector(Self::ind_lba(i, k), &mut s)?;
            let o = ((k - INLINE_EXT) % EXT_PER_SECTOR) * 8;
            Ext { start: le32(&s, o), len: le32(&s, o + 4) }
        };
        if e.len == 0 || e.start < self.g.data_start || e.start.checked_add(e.len).is_none_or(|x| x > self.g.nblocks) { return Err(StorageError::Corrupt); }
        Ok(e)
    }
    /// Muda o extent `k` (inline: no inode em memória; senão no bloco indireto, gravado sem flush antes do commit).
    fn ext_set(&mut self, i: &mut Inode, k: usize, e: Ext) -> Result<(), StorageError> {
        if k < INLINE_EXT { i.ext[k] = e; return Ok(()); }
        let lba = Self::ind_lba(i, k);
        let mut s = [0u8; SECTOR_SIZE];
        self.disk.read_sector(lba, &mut s)?;
        let o = ((k - INLINE_EXT) % EXT_PER_SECTOR) * 8;
        s[o..o + 4].copy_from_slice(&e.start.to_le_bytes());
        s[o + 4..o + 8].copy_from_slice(&e.len.to_le_bytes());
        self.disk.write_sector_nf(lba, &s)
    }
    /// Bloco do disco do bloco `fblk` do arquivo e quantos seguem contíguos no mesmo extent.
    fn map(&mut self, i: &Inode, fblk: u32) -> Result<(u32, u32), StorageError> {
        let mut acc = 0u32;
        for k in 0..i.n_ext as usize {
            let e = self.ext_get(i, k)?;
            if fblk < acc + e.len { return Ok((e.start + (fblk - acc), e.len - (fblk - acc))); }
            acc += e.len;
        }
        Err(StorageError::Corrupt)
    }
    /// Cresce até `need` blocos alocados. Em erro devolve os blocos novos (o inode em memória volta ao que era).
    fn grow(&mut self, i: &mut Inode, need: u32) -> Result<(), StorageError> {
        let old = *i;
        let r = self.grow_inner(i, need);
        if r.is_err() { let _ = self.shrink_blocks(i, old.blocks); *i = old; }
        r
    }
    fn grow_inner(&mut self, i: &mut Inode, need: u32) -> Result<(), StorageError> {
        while i.blocks < need {
            let want = need - i.blocks;
            if i.n_ext > 0 {
                let k = i.n_ext as usize - 1;
                let mut last = self.ext_get(i, k)?;
                let got = self.take_at(last.start + last.len, want)?;
                if got > 0 { last.len += got; self.ext_set(i, k, last)?; i.blocks += got; continue; }
            }
            if i.n_ext as usize == MAX_EXT { return Err(StorageError::FileTooLarge); }
            if i.n_ext as usize == INLINE_EXT && i.ind == 0 {
                let b = self.alloc_run(1)?;
                i.ind = b.start;
                let z = [0u8; SECTOR_SIZE];
                for s in 0..SPB { self.disk.write_sector_nf(b.start * SPB + s, &z)?; }
            }
            let e = self.alloc_run(want)?;
            let k = i.n_ext as usize;
            i.n_ext += 1;
            self.ext_set(i, k, e)?;
            i.blocks += e.len;
        }
        Ok(())
    }
    /// Libera (no bitmap, na hora) os blocos a partir do bloco `keep` do arquivo; a tabela do `i` passa a terminar em
    /// `keep`. Para o que nunca foi gravado num inode (desfazer um crescimento) ou depois de o inode já ter saído.
    fn shrink_blocks(&mut self, i: &mut Inode, keep: u32) -> Result<(), StorageError> {
        let mut acc = 0u32;
        let mut k = 0usize;
        let n = i.n_ext as usize;
        let mut new_n = n;
        while k < n {
            let e = self.ext_get(i, k)?;
            if acc + e.len <= keep { acc += e.len; k += 1; continue; }
            let keep_here = keep.saturating_sub(acc);
            if keep_here > 0 {
                self.set_bits(e.start + keep_here, e.len - keep_here, false)?;
                self.ext_set(i, k, Ext { start: e.start, len: keep_here })?;
                if new_n == n { new_n = k + 1; }
            } else {
                self.set_bits(e.start, e.len, false)?;
                if new_n == n { new_n = k; }
            }
            acc += e.len;
            k += 1;
        }
        i.n_ext = new_n as u32;
        i.blocks = min(i.blocks, keep);
        if i.n_ext as usize <= INLINE_EXT && i.ind != 0 { self.set_bits(i.ind, 1, false)?; i.ind = 0; }
        Ok(())
    }

    // ------------------------------------------------------------------ dados
    fn data_read(&mut self, i: &Inode, off: u64, buf: &mut [u8]) -> Result<(), StorageError> {
        let mut done = 0usize;
        let mut s = [0u8; SECTOR_SIZE];
        while done < buf.len() {
            let pos = off + done as u64;
            let (dblk, run) = self.map(i, (pos / BLOCK as u64) as u32)?;
            let mut p = pos;
            let run_end = (pos / BLOCK as u64 + run as u64) * BLOCK as u64;
            while done < buf.len() && p < run_end {
                let lba = dblk * SPB + ((p - (pos / BLOCK as u64) * BLOCK as u64) / SECTOR_SIZE as u64) as u32;
                // C22: setores inteiros seguidos vão direto para `buf`, em lote (uma ida ao driver por até 8 KiB)
                if p % SECTOR_SIZE as u64 == 0 {
                    let whole = (min((buf.len() - done) as u64, run_end - p) / SECTOR_SIZE as u64) as usize;
                    if whole >= 2 {
                        let bytes = whole * SECTOR_SIZE;
                        self.disk.read_sectors(lba, &mut buf[done..done + bytes])?;
                        done += bytes;
                        p += bytes as u64;
                        continue;
                    }
                }
                self.disk.read_sector(lba, &mut s)?;
                let so = (p % SECTOR_SIZE as u64) as usize;
                let take = min(buf.len() - done, SECTOR_SIZE - so);
                buf[done..done + take].copy_from_slice(&s[so..so + take]);
                done += take;
                p += take as u64;
            }
        }
        Ok(())
    }
    /// Grava `data` em `off` (já alocado). Setores dos blocos novos (a partir de `new_from` bytes) começam zerados.
    fn data_write(&mut self, i: &Inode, off: u64, data: &[u8], new_from: u64) -> Result<(), StorageError> {
        let mut done = 0usize;
        let mut s = [0u8; SECTOR_SIZE];
        while done < data.len() {
            let pos = off + done as u64;
            let fblk = pos / BLOCK as u64;
            let (dblk, run) = self.map(i, fblk as u32)?;
            let run_end = (fblk + run as u64) * BLOCK as u64;
            let mut p = pos;
            while done < data.len() && p < run_end {
                let sec_start = p - p % SECTOR_SIZE as u64;
                let lba = dblk * SPB + ((sec_start - fblk * BLOCK as u64) / SECTOR_SIZE as u64) as u32;
                // C22: setores inteiros seguidos vão do `data` ao driver em lote
                if p % SECTOR_SIZE as u64 == 0 {
                    let whole = (min((data.len() - done) as u64, run_end - p) / SECTOR_SIZE as u64) as usize;
                    if whole >= 2 {
                        let bytes = whole * SECTOR_SIZE;
                        self.disk.write_sectors_nf(lba, &data[done..done + bytes])?;
                        done += bytes;
                        p += bytes as u64;
                        continue;
                    }
                }
                let so = (p % SECTOR_SIZE as u64) as usize;
                let take = min(data.len() - done, SECTOR_SIZE - so);
                if take != SECTOR_SIZE {
                    if sec_start >= new_from { s = [0u8; SECTOR_SIZE]; } else { self.disk.read_sector(lba, &mut s)?; }
                }
                s[so..so + take].copy_from_slice(&data[done..done + take]);
                self.disk.write_sector_nf(lba, &s)?;
                done += take;
                p += take as u64;
            }
        }
        Ok(())
    }
    /// Zera os setores dos blocos `[from_blk, to_blk)` fora da faixa de bytes `[skip_a, skip_b)` (os blocos novos).
    fn zero_new(&mut self, i: &Inode, from_blk: u32, to_blk: u32, skip_a: u64, skip_b: u64) -> Result<(), StorageError> {
        let z = [0u8; SECTOR_SIZE];
        let mut f = from_blk;
        while f < to_blk {
            let (dblk, run) = self.map(i, f)?;
            let n = min(run, to_blk - f);
            for b in 0..n {
                for s in 0..SPB {
                    let a = (f + b) as u64 * BLOCK as u64 + s as u64 * SECTOR_SIZE as u64;
                    if a + SECTOR_SIZE as u64 <= skip_a || a >= skip_b { self.disk.write_sector_nf((dblk + b) * SPB + s, &z)?; }
                }
            }
            f += n;
        }
        Ok(())
    }
    /// Zera os bytes `[from, to)` já alocados (encolher um arquivo).
    fn zero_range(&mut self, i: &Inode, from: u64, to: u64) -> Result<(), StorageError> {
        let z = [0u8; SECTOR_SIZE];
        let mut p = from;
        while p < to {
            let take = min(to - p, SECTOR_SIZE as u64 - p % SECTOR_SIZE as u64) as usize;
            self.data_write(i, p, &z[..take], u64::MAX)?;
            p += take as u64;
        }
        Ok(())
    }
    /// Escreve com crescimento; devolve o inode (já gravado se mudou tamanho ou alocação).
    fn write_inode_data(&mut self, ino: u32, i: &mut Inode, off: u64, data: &[u8]) -> Result<(), VfsError> {
        if data.is_empty() { return Ok(()); }
        let end = off.checked_add(data.len() as u64).ok_or(VfsError::FileTooLarge)?;
        let need = end.div_ceil(BLOCK as u64);
        if need > u32::MAX as u64 { return Err(VfsError::FileTooLarge); }
        let old_blocks = i.blocks;
        if need as u32 > i.blocks { self.grow(i, need as u32)?; }
        let new_from = old_blocks as u64 * BLOCK as u64;
        let r = (|| {
            if i.blocks > old_blocks { self.zero_new(i, old_blocks, i.blocks, off, end)?; }
            self.data_write(i, off, data, new_from)
        })();
        if let Err(e) = r {
            if i.blocks > old_blocks { let mut j = *i; let _ = self.shrink_blocks(&mut j, old_blocks); }
            return Err(e.into());
        }
        if end > i.size || i.blocks != old_blocks {
            i.size = i.size.max(end);
            self.write_inode(ino, i)?;
        } else {
            self.disk.flush()?; // sobrescrita sem mudar o inode
        }
        Ok(())
    }
    /// Muda o tamanho (encolher libera blocos depois do commit; crescer aloca blocos zerados).
    fn set_size(&mut self, ino: u32, i: &mut Inode, size: u64) -> Result<(), VfsError> {
        let need = size.div_ceil(BLOCK as u64);
        if need > u32::MAX as u64 { return Err(VfsError::FileTooLarge); }
        if size < i.size {
            let keep_end = min(i.size, need * BLOCK as u64);
            let keep = need as u32;
            let old = *i;
            // onde a tabela é cortada (extent `k`, que fica com `keep - acc` blocos)
            let mut acc = 0u32;
            let mut cut = None;
            for k in 0..old.n_ext as usize {
                let e = self.ext_get(&old, k)?;
                if acc + e.len > keep { cut = Some((k, e, keep - acc)); break; }
                acc += e.len;
            }
            let mut j = old;
            j.size = size;
            if let Some((k, e, here)) = cut {
                if here > 0 { self.ext_set(&mut j, k, Ext { start: e.start, len: here })?; j.n_ext = k as u32 + 1; } else { j.n_ext = k as u32; }
                j.blocks = keep;
                if j.n_ext as usize <= INLINE_EXT { j.ind = 0; }
            }
            // commit primeiro (o arquivo nunca aparece com o tamanho antigo e o fim zerado); depois os bytes além do
            // novo fim, no último bloco mantido, viram zero (invariante) e o bitmap libera o que saiu
            self.write_inode(ino, &j)?;
            if keep_end > size { self.zero_range(&j, size, keep_end)?; }
            if let Some((k, e, here)) = cut {
                if here < e.len { self.set_bits(e.start + here, e.len - here, false)?; }
                for k2 in k + 1..old.n_ext as usize { let e2 = self.ext_get(&old, k2)?; self.set_bits(e2.start, e2.len, false)?; }
                if old.ind != 0 && j.ind == 0 { self.set_bits(old.ind, 1, false)?; }
            }
            *i = j;
        } else if size > i.size {
            let old_blocks = i.blocks;
            if need as u32 > i.blocks {
                self.grow(i, need as u32)?;
                self.zero_new(i, old_blocks, i.blocks, 0, 0)?;
            }
            i.size = size;
            self.write_inode(ino, i)?;
        }
        Ok(())
    }
    // ------------------------------------------------------------------ diretórios
    fn valid_name(name: &str) -> Result<(), VfsError> {
        if name.is_empty() || name == "." || name == ".." { return Err(VfsError::InvalidArgument); }
        if name.len() > NAME_MAX { return Err(VfsError::NameTooLong); }
        if name.bytes().any(|b| !(0x21..=0x7e).contains(&b) || b == b'/') { return Err(VfsError::InvalidArgument); }
        Ok(())
    }
    fn dir_inode(&mut self, dir: Ino) -> Result<Inode, VfsError> {
        let i = self.inode(dir as u32)?;
        if i.kind != KIND_DIR { Err(VfsError::NotDirectory) } else { Ok(i) }
    }
    fn slots(d: &Inode) -> usize { (d.size / DIRENT_SIZE as u64) as usize }
    fn read_dirent(&mut self, d: &Inode, slot: usize) -> Result<(u32, u8, [u8; 56], u8), StorageError> {
        let mut e = [0u8; DIRENT_SIZE];
        self.data_read(d, (slot * DIRENT_SIZE) as u64, &mut e)?;
        let mut name = [0u8; 56];
        name.copy_from_slice(&e[8..64]);
        Ok((le32(&e, 0), e[4], name, e[5]))
    }
    fn find_entry(&mut self, d: &Inode, name: &str) -> Result<Option<(usize, u32)>, StorageError> {
        for slot in 0..Self::slots(d) {
            let (ino, _, nm, len) = self.read_dirent(d, slot)?;
            if ino != 0 && &nm[..len as usize] == name.as_bytes() { return Ok(Some((slot, ino))); }
        }
        Ok(None)
    }
    fn dirent_bytes(ino: u32, kind: u8, name: &str) -> [u8; DIRENT_SIZE] {
        let mut e = [0u8; DIRENT_SIZE];
        e[0..4].copy_from_slice(&ino.to_le_bytes());
        e[4] = kind;
        e[5] = name.len() as u8;
        e[8..8 + name.len()].copy_from_slice(name.as_bytes());
        e
    }
    fn add_entry(&mut self, dir: u32, name: &str, ino: u32, kind: u8) -> Result<(), VfsError> {
        let mut d = self.dir_inode(dir as Ino)?;
        let mut slot = Self::slots(&d);
        for s in 0..Self::slots(&d) { if self.read_dirent(&d, s)?.0 == 0 { slot = s; break; } }
        let e = Self::dirent_bytes(ino, kind, name);
        self.write_inode_data(dir, &mut d, (slot * DIRENT_SIZE) as u64, &e)
    }
    fn is_dir_empty(&mut self, d: &Inode) -> Result<bool, StorageError> {
        for s in 0..Self::slots(d) { if self.read_dirent(d, s)?.0 != 0 { return Ok(false); } }
        Ok(true)
    }
    /// Libera inode e todos os blocos (depois de o nome sumir).
    fn release(&mut self, ino: u32, i: &Inode) -> Result<(), StorageError> {
        self.write_inode(ino, &Inode::EMPTY)?; // flush antes: a entrada apagada vai para o disco primeiro
        let mut j = *i;
        self.shrink_blocks(&mut j, 0)?;
        if ino < self.ino_hint { self.ino_hint = ino.max(2); }
        Ok(())
    }
    fn remove(&mut self, dir: Ino, name: &str, want_dir: bool) -> Result<(), VfsError> {
        let mut d = self.dir_inode(dir)?;
        let (slot, ino) = self.find_entry(&d, name)?.ok_or(VfsError::NotFound)?;
        let i = self.inode(ino)?;
        if want_dir {
            if i.kind != KIND_DIR { return Err(VfsError::NotDirectory); }
            if !self.is_dir_empty(&i)? { return Err(VfsError::NotEmpty); }
        } else if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        self.write_inode_data(dir as u32, &mut d, (slot * DIRENT_SIZE) as u64, &[0u8; DIRENT_SIZE])?;
        self.release(ino, &i)?;
        Ok(())
    }
}

impl<D: BlockDevice> FileSystem for NextFs3<D> {
    fn name(&self) -> &'static str { "nextfs" }
    fn root(&self) -> Ino { ROOT_INO }
    fn stat(&mut self, ino: Ino) -> Result<Stat, VfsError> {
        let i = self.inode(ino as u32)?;
        Ok(Stat { ino, kind: if i.kind == KIND_DIR { 2 } else { 1 }, size: i.size })
    }
    fn lookup(&mut self, dir: Ino, name: &str) -> Result<Ino, VfsError> {
        let d = self.dir_inode(dir)?;
        Ok(self.find_entry(&d, name)?.ok_or(VfsError::NotFound)?.1 as Ino)
    }
    fn create(&mut self, dir: Ino, name: &str, kind: FileKind) -> Result<Ino, VfsError> {
        let d = self.dir_inode(dir)?;
        Self::valid_name(name)?;
        if self.find_entry(&d, name)?.is_some() { return Err(VfsError::Exists); }
        let ino = self.alloc_inode()?;
        let k = if kind == FileKind::Dir { KIND_DIR } else { KIND_FILE };
        let node = Inode::new(k);
        self.write_inode(ino, &node)?;
        if let Err(e) = self.add_entry(dir as u32, name, ino, k) {
            let _ = self.write_inode(ino, &Inode::EMPTY); // não deixa inode órfão
            return Err(e);
        }
        Ok(ino as Ino)
    }
    fn read_at(&mut self, ino: Ino, offset: u64, buf: &mut [u8]) -> Result<usize, VfsError> {
        let i = self.inode(ino as u32)?;
        if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        if offset >= i.size || buf.is_empty() { return Ok(0); }
        let take = min(buf.len() as u64, i.size - offset) as usize;
        self.data_read(&i, offset, &mut buf[..take])?;
        Ok(take)
    }
    fn write_at(&mut self, ino: Ino, offset: u64, data: &[u8]) -> Result<usize, VfsError> {
        let mut i = self.inode(ino as u32)?;
        if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        self.write_inode_data(ino as u32, &mut i, offset, data)?;
        Ok(data.len())
    }
    fn truncate(&mut self, ino: Ino, size: u64) -> Result<(), VfsError> {
        let mut i = self.inode(ino as u32)?;
        if i.kind == KIND_DIR { return Err(VfsError::IsDirectory); }
        self.set_size(ino as u32, &mut i, size)
    }
    fn unlink(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> { self.remove(dir, name, false) }
    fn rmdir(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> { self.remove(dir, name, true) }
    fn readdir(&mut self, dir: Ino, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError> {
        let d = self.dir_inode(dir)?;
        let (mut seen, mut count) = (0usize, 0usize);
        for slot in 0..Self::slots(&d) {
            if count == out.len() { break; }
            let (ino, kind, nm, len) = self.read_dirent(&d, slot)?;
            if ino == 0 { continue; }
            if seen < start { seen += 1; continue; }
            let name = core::str::from_utf8(&nm[..len as usize]).map_err(|_| VfsError::Io)?;
            out[count] = DirEntry::new(ino as Ino, if kind == KIND_DIR { FileKind::Dir } else { FileKind::File }, name);
            count += 1;
        }
        Ok(count)
    }
    fn sync(&mut self) -> Result<(), VfsError> { self.disk.durable()?; Ok(()) }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::fs::nextfs::{testdisk::MemDisk, NextFs, NextFs2};

    fn pat(n: usize, seed: u8) -> Vec<u8> { (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed).wrapping_add((i >> 13) as u8)).collect() }
    fn fresh(sectors: usize) -> NextFs3<MemDisk> { NextFs3::format(MemDisk::new(sectors)).unwrap() }
    fn put(fs: &mut NextFs3<MemDisk>, dir: Ino, name: &str, data: &[u8], chunk: usize) -> Ino {
        let f = fs.create(dir, name, FileKind::File).unwrap();
        for (k, c) in data.chunks(chunk).enumerate() { assert_eq!(fs.write_at(f, (k * chunk) as u64, c).unwrap(), c.len()); }
        f
    }
    fn get(fs: &mut NextFs3<MemDisk>, f: Ino, len: usize) -> Vec<u8> {
        let mut out = std::vec![0u8; len];
        let mut off = 0;
        while off < len { let n = fs.read_at(f, off as u64, &mut out[off..(off + 70_001).min(len)]).unwrap(); assert!(n > 0); off += n; }
        out
    }

    #[test]
    fn geometry_scales_with_the_disk() {
        let small = Geometry::for_sectors(4096).unwrap(); // 2 MiB
        assert_eq!((small.nblocks, small.bm_blocks, small.ino_count), (512, 1, MIN_INODES));
        let big = Geometry::for_sectors(250_069_680).unwrap(); // SSD de 128 GB
        assert_eq!(big.ino_count, MAX_INODES);
        assert!(big.bm_blocks * SPB * BITS_PER_SECTOR >= big.nblocks);
        assert!(big.data_start < 3200, "metadados ~12 MiB num disco de 128 GB: {}", big.data_start);
        assert!(Geometry::for_sectors(200).is_none());
    }

    #[test]
    fn a_40_mib_file_copied_in_16k_chunks_reads_back_and_uses_one_extent() {
        let mut fs = fresh(256 * 2048); // 256 MiB
        fs.create(ROOT_INO, "Documentos", FileKind::Dir).unwrap(); // a raiz ganha seu bloco de entradas
        let free0 = fs.free_blocks().unwrap();
        let data = pat(40 << 20, 7);
        let f = put(&mut fs, ROOT_INO, "filme.mp4", &data, 16 * 1024);
        assert_eq!(fs.stat(f).unwrap().size, data.len() as u64);
        let i = fs.inode(f as u32).unwrap();
        assert_eq!(i.n_ext, 1, "cópia sequencial emenda o último extent");
        assert_eq!(fs.free_blocks().unwrap(), free0 - (40 << 20) / BLOCK as u32);
        // remonta e confere
        let mut fs = NextFs3::mount(fs.into_device()).unwrap();
        let f = fs.lookup(ROOT_INO, "filme.mp4").unwrap();
        assert!(get(&mut fs, f, data.len()) == data);
        // apagar devolve tudo
        fs.unlink(ROOT_INO, "filme.mp4").unwrap();
        assert_eq!(fs.free_blocks().unwrap(), free0);
    }

    #[test]
    fn interleaved_writers_fragment_into_indirect_extents_and_stay_intact() {
        let mut fs = fresh(64 * 2048);
        fs.create(ROOT_INO, "Documentos", FileKind::Dir).unwrap();
        let free0 = fs.free_blocks().unwrap();
        let (a, b) = (fs.create(ROOT_INO, "a", FileKind::File).unwrap(), fs.create(ROOT_INO, "b", FileKind::File).unwrap());
        let (da, db) = (pat(100 * BLOCK + 123, 1), pat(100 * BLOCK, 2));
        // um bloco de cada vez, alternando: cada arquivo vira ~100 extents (12 no inode, o resto no bloco indireto)
        for k in 0..101 {
            let ca = &da[k * BLOCK..((k + 1) * BLOCK).min(da.len())];
            fs.write_at(a, (k * BLOCK) as u64, ca).unwrap();
            if k < 100 { fs.write_at(b, (k * BLOCK) as u64, &db[k * BLOCK..(k + 1) * BLOCK]).unwrap(); }
        }
        let ia = fs.inode(a as u32).unwrap();
        assert!(ia.n_ext as usize > INLINE_EXT && ia.ind != 0, "{} extents", ia.n_ext);
        assert!(get(&mut fs, a, da.len()) == da && get(&mut fs, b, db.len()) == db);
        // encolher para dentro do inode (o bloco indireto sai) e crescer de novo: o que volta é zero
        fs.truncate(a, 5 * BLOCK as u64 + 10).unwrap();
        let ia = fs.inode(a as u32).unwrap();
        assert!(ia.n_ext as usize <= INLINE_EXT && ia.ind == 0 && ia.blocks == 6);
        fs.truncate(a, 9 * BLOCK as u64).unwrap();
        let back = get(&mut fs, a, 9 * BLOCK);
        assert!(back[..5 * BLOCK + 10] == da[..5 * BLOCK + 10] && back[5 * BLOCK + 10..].iter().all(|&x| x == 0));
        fs.unlink(ROOT_INO, "a").unwrap();
        fs.unlink(ROOT_INO, "b").unwrap();
        assert_eq!(fs.free_blocks().unwrap(), free0, "nada vazou");
    }

    #[test]
    fn holes_partial_sectors_and_overwrite() {
        let mut fs = fresh(8 * 2048);
        let f = fs.create(ROOT_INO, "x", FileKind::File).unwrap();
        fs.write_at(f, 10_000, b"meio").unwrap();
        let v = get(&mut fs, f, 10_004);
        assert!(v[..10_000].iter().all(|&x| x == 0) && &v[10_000..] == b"meio");
        fs.write_at(f, 3, b"abc").unwrap();
        fs.write_at(f, 10_001, b"EI").unwrap();
        let v = get(&mut fs, f, 10_004);
        assert_eq!((&v[3..6], &v[10_000..]), (&b"abc"[..], &b"mEIo"[..]));
        fs.truncate(f, 2).unwrap();
        fs.truncate(f, 20_000).unwrap();
        assert!(get(&mut fs, f, 20_000)[2..].iter().all(|&x| x == 0), "encolher e crescer não ressuscita bytes antigos");
    }

    #[test]
    fn directories_grow_without_the_old_128_entry_limit() {
        let mut fs = fresh(16 * 2048);
        let d = fs.create(ROOT_INO, "Fotos", FileKind::Dir).unwrap();
        for k in 0..600 { fs.create(d, &std::format!("foto-{k:04}.jpg"), FileKind::File).unwrap(); }
        let mut fs = NextFs3::mount(fs.into_device()).unwrap();
        let mut seen = 0;
        let mut out = [DirEntry::EMPTY; 64];
        loop { let n = fs.readdir(d, seen, &mut out).unwrap(); if n == 0 { break; } seen += n; }
        assert_eq!(seen, 600);
        assert_eq!(fs.lookup(d, "foto-0599.jpg").is_ok(), true);
        assert_eq!(fs.rmdir(ROOT_INO, "Fotos"), Err(VfsError::NotEmpty));
        for k in 0..600 { fs.unlink(d, &std::format!("foto-{k:04}.jpg")).unwrap(); }
        fs.rmdir(ROOT_INO, "Fotos").unwrap();
        assert_eq!(fs.lookup(ROOT_INO, "Fotos"), Err(VfsError::NotFound));
    }

    #[test]
    fn running_out_of_space_fails_cleanly_and_keeps_the_rest() {
        let mut fs = fresh(4 * 2048); // 4 MiB
        fs.create(ROOT_INO, "Documentos", FileKind::Dir).unwrap();
        let free0 = fs.free_blocks().unwrap();
        let ok = put(&mut fs, ROOT_INO, "pequeno", &pat(100_000, 3), 16 * 1024);
        let free1 = fs.free_blocks().unwrap();
        let big = fs.create(ROOT_INO, "grande", FileKind::File).unwrap();
        let r = fs.write_at(big, 0, &pat(8 << 20, 4));
        assert_eq!(r, Err(VfsError::NoSpace));
        assert_eq!(fs.stat(big).unwrap().size, 0);
        assert_eq!(fs.free_blocks().unwrap(), free1, "o que foi reservado para a escrita que falhou voltou");
        assert!(get(&mut fs, ok, 100_000) == pat(100_000, 3));
        fs.unlink(ROOT_INO, "grande").unwrap();
        fs.unlink(ROOT_INO, "pequeno").unwrap();
        assert_eq!(fs.free_blocks().unwrap(), free0);
    }

    #[test]
    fn mount_rejects_corruption_and_the_wrapper_picks_the_version() {
        let fs = fresh(4096);
        let mut d = fs.into_device();
        d.sectors[1][40] ^= 1;
        assert!(matches!(NextFs3::mount(MemDisk { sectors: d.sectors.clone(), writes: 0 }), Err(StorageError::Corrupt)));
        d.sectors[1][40] ^= 1;
        let w = NextFs::mount(d).unwrap();
        assert_eq!(w.version(), 3);
        // um disco v2 (instalado antes da C20) continua montando, como v2
        let v2 = NextFs2::format(MemDisk::new(4096)).unwrap().into_device();
        assert_eq!(NextFs::mount(v2).unwrap().version(), 2);
        assert_eq!(NextFs::format(MemDisk::new(4096)).unwrap().version(), 3);
    }

    /// Disco que só torna as gravações permanentes no `flush` (como um SSD com cache), com fotos de cada flush.
    struct CrashDisk { media: Vec<[u8; SECTOR_SIZE]>, pending: Vec<(u32, [u8; SECTOR_SIZE])>, snaps: Vec<Vec<[u8; SECTOR_SIZE]>> }
    impl CrashDisk {
        fn commit(&mut self) { for (l, d) in self.pending.drain(..) { self.media[l as usize] = d; } if self.snaps.len() < 600 { self.snaps.push(self.media.clone()); } }
    }
    impl BlockDevice for CrashDisk {
        fn sector_count(&self) -> u32 { self.media.len() as u32 }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            *out = self.pending.iter().rev().find(|p| p.0 == lba).map(|p| p.1).unwrap_or(self.media[lba as usize]); Ok(())
        }
        fn write_sector(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.pending.push((lba, *d)); self.commit(); Ok(()) }
        fn write_sector_nf(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.pending.push((lba, *d)); Ok(()) }
        fn flush(&mut self) -> Result<(), StorageError> { self.commit(); Ok(()) }
    }

    #[test]
    fn a_crash_at_any_flush_mounts_and_never_shows_garbage() {
        let mut fs = NextFs3::format(CrashDisk { media: std::vec![[0; SECTOR_SIZE]; 4 * 2048], pending: Vec::new(), snaps: Vec::new() }).unwrap();
        let data = pat(300_000, 9);
        let f = fs.create(ROOT_INO, "v.bin", FileKind::File).unwrap();
        for (k, c) in data.chunks(16 * 1024).enumerate() { fs.write_at(f, (k * 16 * 1024) as u64, c).unwrap(); }
        fs.truncate(f, 70_000).unwrap();
        fs.unlink(ROOT_INO, "v.bin").unwrap();
        let snaps = fs.into_device().snaps;
        assert!(snaps.len() > 20);
        for (n, s) in snaps.into_iter().enumerate() {
            let Ok(mut m) = NextFs3::mount(MemDisk { sectors: s, writes: 0 }) else { continue }; // antes do superbloco
            if let Ok(f) = m.lookup(ROOT_INO, "v.bin") {
                let size = m.stat(f).unwrap().size as usize;
                let mut got = std::vec![0u8; size];
                let mut off = 0;
                while off < size { let k = m.read_at(f, off as u64, &mut got[off..]).unwrap(); off += k; }
                // o que o inode diz que existe é exatamente o que foi gravado (prefixo do arquivo)
                assert!(got == data[..size], "queda no flush {n}: conteúdo diferente com {size} bytes");
            }
        }
    }

    #[test]
    fn volume_formatted_by_the_installer_mounts_in_the_kernel() {
        struct Flat(Vec<u8>);
        impl fer_install::Block for Flat {
            fn block_size(&self) -> u32 { 512 }
            fn blocks(&self) -> u64 { (self.0.len() / 512) as u64 }
            fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
                let a = lba as usize * 512; out.extend_from_slice(&self.0[a..a + count as usize * 512]); Ok(())
            }
            fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String> {
                let a = lba as usize * 512; self.0[a..a + data.len()].copy_from_slice(data); Ok(())
            }
        }
        for n in [32_768usize, 300_000, 1_000_003] {
            let mut flat = Flat(std::vec![0xA5u8; n * 512]); // lixo antes: o formatador zera os metadados
            fer_install::nextfs::format(&mut flat, 0, n as u64).unwrap();
            let mut disk = MemDisk::new(n);
            for (i, s) in disk.sectors.iter_mut().enumerate() { s.copy_from_slice(&flat.0[i * 512..(i + 1) * 512]); }
            assert_eq!(fer_install::nextfs::v3::geometry(n as u64).unwrap().data_start, Geometry::for_sectors(n as u32).unwrap().data_start as u64);
            let mut fs = NextFs::mount(disk).expect("o kernel monta o volume do Instalador");
            assert_eq!(fs.version(), 3);
            let NextFs::V3(ref mut f3) = fs else { unreachable!() };
            let kernel = NextFs3::format(MemDisk::new(n)).unwrap();
            let mut kernel = kernel;
            assert_eq!(f3.free_blocks().unwrap(), kernel.free_blocks().unwrap(), "mesmo espaco livre que um volume do kernel ({n} setores)");
            let ino = fs.create(ROOT_INO, "ola.txt", FileKind::File).unwrap();
            assert_eq!(fs.write_at(ino, 0, b"instalado pelo Instalador").unwrap(), 25);
            let mut buf = [0u8; 64];
            assert_eq!(fs.read_at(ino, 0, &mut buf).unwrap(), 25);
            assert_eq!(&buf[..25], b"instalado pelo Instalador");
        }
    }
}
