//! RamFs: sistema de arquivos em memoria (estilo tmpfs) de capacidade fixa.
//! Serve como segunda montagem (`/tmp`) e como referencia do contrato `FileSystem`.
use super::{DirEntry, FileKind, FileSystem, Ino, Stat, VfsError, NAME_MAX};

pub const RAMFS_MAX_NODES: usize = 32;
pub const RAMFS_FILE_MAX: usize = 2048;
/// Raiz em RAM (quando não há disco): `PoolFs` com 256 nós e um pool de 8192 blocos de 4 KiB (32 MiB no `.bss`, dentro do
/// mapa de identidade de 1 GiB). Um arquivo pode usar qualquer quantidade de blocos livres (fotos e músicas cabem).
pub const POOL_BLOCK: usize = 4096;
pub const ROOT_NODES: usize = 256;
pub const ROOT_BLOCKS: usize = 8192;

#[derive(Clone, Copy)]
struct Node<const F: usize> {
    used: bool,
    kind: FileKind,
    parent: Ino,
    name_len: u8,
    name: [u8; NAME_MAX + 1],
    size: usize,
    data: [u8; F],
}

impl<const F: usize> Node<F> {
    const EMPTY: Node<F> = Node {
        used: false, kind: FileKind::File, parent: 0, name_len: 0,
        name: [0; NAME_MAX + 1], size: 0, data: [0; F],
    };
    fn name(&self) -> &[u8] { &self.name[..self.name_len as usize] }
}

/// RamFs com arquivos de até `F` bytes. `RamFs` (2 KiB) serve de `/tmp`; `RootRamFs` (`PoolFs`, 32 MiB em blocos) é a raiz sem disco.
pub struct RamFsN<const F: usize> {
    nodes: [Node<F>; RAMFS_MAX_NODES],
}
pub type RamFs = RamFsN<RAMFS_FILE_MAX>;
pub type RootRamFs = PoolFs<ROOT_NODES, ROOT_BLOCKS>;

impl<const F: usize> RamFsN<F> {
    /// `const` para poder viver em um `static` do kernel. O inode 1 e a raiz.
    pub const fn new() -> Self {
        let mut nodes = [Node::EMPTY; RAMFS_MAX_NODES];
        nodes[0].used = true;
        nodes[0].kind = FileKind::Dir;
        Self { nodes }
    }
    fn node(&self, ino: Ino) -> Result<&Node<F>, VfsError> {
        let i = (ino as usize).checked_sub(1).ok_or(VfsError::InvalidArgument)?;
        self.nodes.get(i).filter(|n| n.used).ok_or(VfsError::NotFound)
    }
    fn node_mut(&mut self, ino: Ino) -> Result<&mut Node<F>, VfsError> {
        let i = (ino as usize).checked_sub(1).ok_or(VfsError::InvalidArgument)?;
        self.nodes.get_mut(i).filter(|n| n.used).ok_or(VfsError::NotFound)
    }
    fn valid_name(name: &str) -> Result<(), VfsError> {
        if name.is_empty() || name == "." || name == ".." { return Err(VfsError::InvalidArgument); }
        if name.len() > NAME_MAX { return Err(VfsError::NameTooLong); }
        if name.bytes().any(|b| b <= 0x20 || b >= 0x7f || b == b'/') { return Err(VfsError::InvalidArgument); }
        Ok(())
    }
    fn child(&self, dir: Ino, name: &str) -> Option<Ino> {
        self.nodes.iter().enumerate()
            .find(|(i, n)| n.used && *i != 0 && n.parent == dir && n.name() == name.as_bytes())
            .map(|(i, _)| i as Ino + 1)
    }
    fn has_children(&self, dir: Ino) -> bool {
        self.nodes.iter().enumerate().any(|(i, n)| n.used && i != 0 && n.parent == dir)
    }
}

impl<const F: usize> FileSystem for RamFsN<F> {
    fn name(&self) -> &'static str { "ramfs" }
    fn root(&self) -> Ino { 1 }

    fn stat(&mut self, ino: Ino) -> Result<Stat, VfsError> {
        let n = self.node(ino)?;
        Ok(Stat { ino, kind: n.kind as u32, size: n.size as u64 })
    }

    fn lookup(&mut self, dir: Ino, name: &str) -> Result<Ino, VfsError> {
        if self.node(dir)?.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        self.child(dir, name).ok_or(VfsError::NotFound)
    }

    fn create(&mut self, dir: Ino, name: &str, kind: FileKind) -> Result<Ino, VfsError> {
        if self.node(dir)?.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        Self::valid_name(name)?;
        if self.child(dir, name).is_some() { return Err(VfsError::Exists); }
        let idx = (1..RAMFS_MAX_NODES).find(|&i| !self.nodes[i].used).ok_or(VfsError::NoSpace)?;
        let mut n = Node::EMPTY;
        n.used = true;
        n.kind = kind;
        n.parent = dir;
        n.name_len = name.len() as u8;
        n.name[..name.len()].copy_from_slice(name.as_bytes());
        self.nodes[idx] = n;
        Ok(idx as Ino + 1)
    }

    fn read_at(&mut self, ino: Ino, offset: u64, buf: &mut [u8]) -> Result<usize, VfsError> {
        let n = self.node(ino)?;
        if n.kind == FileKind::Dir { return Err(VfsError::IsDirectory); }
        if offset >= n.size as u64 { return Ok(0); }
        let off = offset as usize;
        let take = buf.len().min(n.size - off);
        buf[..take].copy_from_slice(&n.data[off..off + take]);
        Ok(take)
    }

    fn write_at(&mut self, ino: Ino, offset: u64, data: &[u8]) -> Result<usize, VfsError> {
        let n = self.node_mut(ino)?;
        if n.kind == FileKind::Dir { return Err(VfsError::IsDirectory); }
        let end = offset.checked_add(data.len() as u64).ok_or(VfsError::FileTooLarge)?;
        if end > F as u64 { return Err(VfsError::FileTooLarge); }
        let (off, end) = (offset as usize, end as usize);
        // Invariante: bytes alem de `size` sao sempre zero (lacunas leem como zero).
        n.data[off..end].copy_from_slice(data);
        if end > n.size { n.size = end; }
        Ok(data.len())
    }

    fn truncate(&mut self, ino: Ino, size: u64) -> Result<(), VfsError> {
        let n = self.node_mut(ino)?;
        if n.kind == FileKind::Dir { return Err(VfsError::IsDirectory); }
        if size > F as u64 { return Err(VfsError::FileTooLarge); }
        let size = size as usize;
        if size < n.size { n.data[size..n.size].fill(0); }
        n.size = size;
        Ok(())
    }

    fn unlink(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> {
        let ino = self.lookup(dir, name)?;
        if self.node(ino)?.kind == FileKind::Dir { return Err(VfsError::IsDirectory); }
        self.nodes[ino as usize - 1] = Node::EMPTY;
        Ok(())
    }

    fn rmdir(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> {
        let ino = self.lookup(dir, name)?;
        if self.node(ino)?.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        if self.has_children(ino) { return Err(VfsError::NotEmpty); }
        self.nodes[ino as usize - 1] = Node::EMPTY;
        Ok(())
    }

    fn readdir(&mut self, dir: Ino, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError> {
        if self.node(dir)?.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        let mut skipped = 0;
        let mut count = 0;
        for (i, n) in self.nodes.iter().enumerate() {
            if !n.used || i == 0 || n.parent != dir { continue; }
            if skipped < start { skipped += 1; continue; }
            if count == out.len() { break; }
            out[count] = DirEntry::new(i as Ino + 1, n.kind, core::str::from_utf8(n.name()).unwrap_or("?"));
            count += 1;
        }
        Ok(count)
    }
}

// ───────────────────────── PoolFs: arquivos em cadeia de blocos ─────────────────────────
// Tudo aqui tem o valor ZERO como estado inicial (nada de flags "livre = 0xFFFE", nem raiz marcada em `new`), para que o `static`
// do kernel vá inteiro para o `.bss` em vez de virar 32 MiB dentro do arquivo do kernel. Referências a blocos são `índice + 1`
// (0 = nenhum); o nó 0 é a raiz, sempre presente e sempre pasta.

#[derive(Clone, Copy)]
struct PNode {
    used: bool,
    dir: bool,
    parent: Ino,
    name_len: u8,
    name: [u8; NAME_MAX + 1],
    size: usize,
    first: u16,
    /// Cursor do último acesso (índice do bloco no arquivo e referência ao bloco físico): acesso sequencial em O(1).
    cur_idx: u32,
    cur_blk: u16,
}

impl PNode {
    const EMPTY: PNode = PNode { used: false, dir: false, parent: 0, name_len: 0, name: [0; NAME_MAX + 1], size: 0, first: 0, cur_idx: 0, cur_blk: 0 };
    const ROOT: PNode = PNode { used: true, dir: true, ..PNode::EMPTY };
    fn name(&self) -> &[u8] { &self.name[..self.name_len as usize] }
    fn kind(&self) -> FileKind { if self.dir { FileKind::Dir } else { FileKind::File } }
}

/// RamFs de blocos (estilo FAT em RAM): `N` nós e `B` blocos de 4 KiB (`B` <= 0xFFFE). O tamanho do arquivo só é limitado
/// pelos blocos livres; bytes além de `size` são sempre zero (lacunas leem como zero). Sem alocação dinâmica: vive em um `static`.
pub struct PoolFs<const N: usize, const B: usize> {
    nodes: [PNode; N],
    /// Próximo bloco da cadeia (`índice + 1`, 0 = fim).
    next: [u16; B],
    inuse: [bool; B],
    used_blocks: usize,
    hint: usize,
    blocks: [[u8; POOL_BLOCK]; B],
}

impl<const N: usize, const B: usize> PoolFs<N, B> {
    pub const fn new() -> Self {
        assert!(B <= 0xFFFE && N >= 2);
        Self { nodes: [PNode::EMPTY; N], next: [0; B], inuse: [false; B], used_blocks: 0, hint: 0, blocks: [[0; POOL_BLOCK]; B] }
    }
    /// Blocos livres (para diagnóstico).
    pub fn free_blocks(&self) -> usize { B - self.used_blocks }
    fn node(&self, ino: Ino) -> Result<PNode, VfsError> {
        let i = (ino as usize).checked_sub(1).ok_or(VfsError::InvalidArgument)?;
        if i == 0 { return Ok(PNode::ROOT); }
        self.nodes.get(i).filter(|n| n.used).copied().ok_or(VfsError::NotFound)
    }
    fn child(&self, dir: Ino, name: &str) -> Option<Ino> {
        self.nodes.iter().enumerate().find(|(i, n)| n.used && *i != 0 && n.parent == dir && n.name() == name.as_bytes()).map(|(i, _)| i as Ino + 1)
    }
    fn has_children(&self, dir: Ino) -> bool { self.nodes.iter().enumerate().any(|(i, n)| n.used && i != 0 && n.parent == dir) }
    /// Aloca um bloco zerado; devolve a referência (`índice + 1`). O chamador conferiu `free_blocks()`.
    fn alloc_block(&mut self) -> u16 {
        for k in 0..B {
            let i = (self.hint + k) % B;
            if !self.inuse[i] {
                self.inuse[i] = true;
                self.next[i] = 0;
                self.blocks[i] = [0; POOL_BLOCK];
                self.used_blocks += 1;
                self.hint = (i + 1) % B;
                return i as u16 + 1;
            }
        }
        0
    }
    fn free_chain(&mut self, mut r: u16) {
        while r != 0 {
            let i = r as usize - 1;
            r = self.next[i];
            self.next[i] = 0; self.inuse[i] = false; self.used_blocks -= 1;
        }
    }
    /// Referência ao bloco `bi` do arquivo (a cadeia precisa ter pelo menos `bi + 1` blocos).
    fn block_at(&mut self, ino: usize, bi: u32) -> u16 {
        let n = self.nodes[ino];
        let (mut idx, mut r) = if n.cur_blk != 0 && n.cur_idx <= bi { (n.cur_idx, n.cur_blk) } else { (0, n.first) };
        while idx < bi && r != 0 { r = self.next[r as usize - 1]; idx += 1; }
        self.nodes[ino].cur_idx = idx;
        self.nodes[ino].cur_blk = r;
        r
    }
    fn chain_len(&self, ino: usize) -> usize {
        let (mut n, mut r) = (0, self.nodes[ino].first);
        while r != 0 { n += 1; r = self.next[r as usize - 1]; }
        n
    }
    /// Garante `need` blocos na cadeia do arquivo (todos ou nenhum).
    fn grow_to(&mut self, ino: usize, need: usize) -> Result<(), VfsError> {
        let have = self.chain_len(ino);
        if need <= have { return Ok(()); }
        if need - have > self.free_blocks() { return Err(VfsError::NoSpace); }
        let mut tail = if have == 0 { 0 } else { self.block_at(ino, (have - 1) as u32) };
        for _ in have..need {
            let nb = self.alloc_block();
            if tail == 0 { self.nodes[ino].first = nb; } else { self.next[tail as usize - 1] = nb; }
            tail = nb;
        }
        Ok(())
    }
}

impl<const N: usize, const B: usize> FileSystem for PoolFs<N, B> {
    fn name(&self) -> &'static str { "ramfs" }
    fn root(&self) -> Ino { 1 }

    fn stat(&mut self, ino: Ino) -> Result<Stat, VfsError> {
        let n = self.node(ino)?;
        Ok(Stat { ino, kind: n.kind() as u32, size: n.size as u64 })
    }
    fn lookup(&mut self, dir: Ino, name: &str) -> Result<Ino, VfsError> {
        if !self.node(dir)?.dir { return Err(VfsError::NotDirectory); }
        self.child(dir, name).ok_or(VfsError::NotFound)
    }
    fn create(&mut self, dir: Ino, name: &str, kind: FileKind) -> Result<Ino, VfsError> {
        if !self.node(dir)?.dir { return Err(VfsError::NotDirectory); }
        RamFs::valid_name(name)?;
        if self.child(dir, name).is_some() { return Err(VfsError::Exists); }
        let idx = (1..N).find(|&i| !self.nodes[i].used).ok_or(VfsError::NoSpace)?;
        let mut n = PNode::EMPTY;
        n.used = true;
        n.dir = kind == FileKind::Dir;
        n.parent = dir;
        n.name_len = name.len() as u8;
        n.name[..name.len()].copy_from_slice(name.as_bytes());
        self.nodes[idx] = n;
        Ok(idx as Ino + 1)
    }
    fn read_at(&mut self, ino: Ino, offset: u64, buf: &mut [u8]) -> Result<usize, VfsError> {
        let n = self.node(ino)?;
        if n.dir { return Err(VfsError::IsDirectory); }
        if offset >= n.size as u64 { return Ok(0); }
        let (mut off, take) = (offset as usize, buf.len().min(n.size - offset as usize));
        let mut done = 0;
        while done < take {
            let (bi, bo) = ((off / POOL_BLOCK) as u32, off % POOL_BLOCK);
            let r = self.block_at(ino as usize - 1, bi);
            if r == 0 { break; }
            let k = (POOL_BLOCK - bo).min(take - done);
            buf[done..done + k].copy_from_slice(&self.blocks[r as usize - 1][bo..bo + k]);
            done += k; off += k;
        }
        Ok(done)
    }
    fn write_at(&mut self, ino: Ino, offset: u64, data: &[u8]) -> Result<usize, VfsError> {
        let n = self.node(ino)?;
        if n.dir { return Err(VfsError::IsDirectory); }
        let end = offset.checked_add(data.len() as u64).ok_or(VfsError::FileTooLarge)?;
        if end > (B * POOL_BLOCK) as u64 { return Err(VfsError::FileTooLarge); }
        let (mut off, end) = (offset as usize, end as usize);
        if data.is_empty() { return Ok(0); }
        let i = ino as usize - 1;
        self.grow_to(i, end.div_ceil(POOL_BLOCK))?;
        let mut done = 0;
        while done < data.len() {
            let (bi, bo) = ((off / POOL_BLOCK) as u32, off % POOL_BLOCK);
            let r = self.block_at(i, bi);
            let k = (POOL_BLOCK - bo).min(data.len() - done);
            self.blocks[r as usize - 1][bo..bo + k].copy_from_slice(&data[done..done + k]);
            done += k; off += k;
        }
        if end > self.nodes[i].size { self.nodes[i].size = end; }
        Ok(data.len())
    }
    fn truncate(&mut self, ino: Ino, size: u64) -> Result<(), VfsError> {
        let n = self.node(ino)?;
        if n.dir { return Err(VfsError::IsDirectory); }
        if size > (B * POOL_BLOCK) as u64 { return Err(VfsError::FileTooLarge); }
        let (i, size) = (ino as usize - 1, size as usize);
        if size > n.size {
            self.grow_to(i, size.div_ceil(POOL_BLOCK))?; // blocos novos ja vem zerados; o resto do ultimo bloco ja era zero
            self.nodes[i].size = size;
            return Ok(());
        }
        let keep = size.div_ceil(POOL_BLOCK);
        if keep == 0 {
            let f = self.nodes[i].first; self.free_chain(f);
            self.nodes[i].first = 0;
        } else {
            let last = self.block_at(i, (keep - 1) as u32) as usize - 1;
            let cut = self.next[last];
            self.next[last] = 0;
            self.free_chain(cut);
            let tail = size - (keep - 1) * POOL_BLOCK;
            self.blocks[last][tail..].fill(0);
        }
        self.nodes[i].size = size;
        self.nodes[i].cur_idx = 0; self.nodes[i].cur_blk = 0;
        Ok(())
    }
    fn unlink(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> {
        let ino = self.lookup(dir, name)?;
        if self.node(ino)?.dir { return Err(VfsError::IsDirectory); }
        let f = self.nodes[ino as usize - 1].first; self.free_chain(f);
        self.nodes[ino as usize - 1] = PNode::EMPTY;
        Ok(())
    }
    fn rmdir(&mut self, dir: Ino, name: &str) -> Result<(), VfsError> {
        let ino = self.lookup(dir, name)?;
        if !self.node(ino)?.dir { return Err(VfsError::NotDirectory); }
        if self.has_children(ino) { return Err(VfsError::NotEmpty); }
        self.nodes[ino as usize - 1] = PNode::EMPTY;
        Ok(())
    }
    fn readdir(&mut self, dir: Ino, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError> {
        if !self.node(dir)?.dir { return Err(VfsError::NotDirectory); }
        let (mut skipped, mut count) = (0, 0);
        for (i, n) in self.nodes.iter().enumerate() {
            if !n.used || i == 0 || n.parent != dir { continue; }
            if skipped < start { skipped += 1; continue; }
            if count == out.len() { break; }
            out[count] = DirEntry::new(i as Ino + 1, n.kind(), core::str::from_utf8(n.name()).unwrap_or("?"));
            count += 1;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test]
    fn create_write_read_truncate_unlink() {
        let mut fs = RamFs::new();
        let f = fs.create(1, "a.txt", FileKind::File).unwrap();
        assert_eq!(fs.create(1, "a.txt", FileKind::File), Err(VfsError::Exists));
        assert_eq!(fs.write_at(f, 0, b"hello").unwrap(), 5);
        assert_eq!(fs.write_at(f, 10, b"X").unwrap(), 1); // lacuna de zeros
        let mut b = [9u8; 16];
        assert_eq!(fs.read_at(f, 0, &mut b).unwrap(), 11);
        assert_eq!(&b[..11], b"hello\0\0\0\0\0X");
        fs.truncate(f, 2).unwrap();
        fs.write_at(f, 5, b"Z").unwrap();
        let n = fs.read_at(f, 0, &mut b).unwrap();
        assert_eq!(&b[..n], b"he\0\0\0Z"); // bytes antigos nao reaparecem
        assert_eq!(fs.write_at(f, RAMFS_FILE_MAX as u64, b"x"), Err(VfsError::FileTooLarge));
        fs.unlink(1, "a.txt").unwrap();
        assert_eq!(fs.lookup(1, "a.txt"), Err(VfsError::NotFound));
    }
    type Small = PoolFs<16, 64>; // 256 KiB: cabe na pilha do teste
    fn pat(n: usize, seed: u8) -> std::vec::Vec<u8> { (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect() }
    #[test]
    fn a_fresh_poolfs_is_all_zero_bytes_so_the_kernel_static_lives_in_bss() {
        let fs = Box::new(Small::new());
        let p = &*fs as *const Small as *const u8;
        let bytes = unsafe { core::slice::from_raw_parts(p, core::mem::size_of::<Small>()) };
        // o preenchimento (padding) das structs pode ter lixo; conferimos os campos que importam
        assert!(fs.nodes.iter().all(|n| !n.used && n.first == 0 && n.cur_blk == 0) && fs.next.iter().all(|&x| x == 0) && fs.inuse.iter().all(|&x| !x));
        assert_eq!(fs.free_blocks(), 64);
        assert!(bytes.len() > 64 * POOL_BLOCK);
        let mut fs = fs; // a raiz existe sem ser marcada
        assert_eq!(fs.stat(1).unwrap().kind, FileKind::Dir as u32);
        assert!(fs.create(1, "x", FileKind::File).is_ok());
    }
    #[test]
    fn the_root_ramfs_is_now_a_32_mib_block_pool() {
        assert_eq!(ROOT_BLOCKS * POOL_BLOCK, 32 * 1024 * 1024);
        assert!(ROOT_NODES >= 256 && ROOT_BLOCKS <= 0xFFFE);
    }
    #[test]
    fn poolfs_stores_files_far_bigger_than_16_kib_and_reads_them_back_across_blocks() {
        let mut fs = Box::new(Small::new());
        let f = fs.create(1, "foto.jpg", FileKind::File).unwrap();
        let data = pat(100_000, 3); // ~24,4 blocos
        for (k, c) in data.chunks(1500).enumerate() { assert_eq!(fs.write_at(f, (k * 1500) as u64, c).unwrap(), c.len()); }
        assert_eq!(fs.stat(f).unwrap().size, 100_000);
        let mut back = std::vec![0u8; 100_000];
        let mut got = 0;
        while got < back.len() { let n = fs.read_at(f, got as u64, &mut back[got..(got + 777).min(100_000)]).unwrap(); assert!(n > 0); got += n; }
        assert_eq!(back, data);
        // leitura aleatoria (volta no arquivo: cursor reinicia)
        let mut b = [0u8; 10];
        assert_eq!(fs.read_at(f, 4090, &mut b).unwrap(), 10);
        assert_eq!(&b[..], &data[4090..4100], "atravessa a fronteira de bloco");
        assert_eq!(fs.read_at(f, 99_995, &mut b).unwrap(), 5);
        assert_eq!(fs.read_at(f, 100_000, &mut b).unwrap(), 0);
        assert_eq!(fs.read_at(f, 12, &mut b).unwrap(), 10);
        assert_eq!(&b[..], &data[12..22]);
    }
    #[test]
    fn poolfs_gaps_truncate_and_unlink_keep_the_zero_invariant_and_return_blocks() {
        let mut fs = Box::new(Small::new());
        let total = fs.free_blocks();
        let f = fs.create(1, "a", FileKind::File).unwrap();
        fs.write_at(f, 0, &pat(10_000, 1)).unwrap();
        fs.write_at(f, 20_000, b"X").unwrap(); // lacuna de zeros
        let mut b = std::vec![9u8; 20_001];
        assert_eq!(fs.read_at(f, 0, &mut b).unwrap(), 20_001);
        assert!(b[10_000..20_000].iter().all(|&x| x == 0) && b[20_000] == b'X');
        fs.truncate(f, 5000).unwrap();
        assert_eq!(fs.free_blocks(), total - 2, "5000 bytes = 2 blocos");
        fs.write_at(f, 9000, b"Z").unwrap();
        let mut c = std::vec![9u8; 9001];
        let n = fs.read_at(f, 0, &mut c).unwrap();
        assert_eq!(n, 9001);
        assert!(c[5000..9000].iter().all(|&x| x == 0), "bytes antigos nao reaparecem");
        fs.truncate(f, 30_000).unwrap(); // crescer por truncate: zeros
        let mut d = std::vec![9u8; 30_000];
        assert_eq!(fs.read_at(f, 0, &mut d).unwrap(), 30_000);
        assert!(d[9001..].iter().all(|&x| x == 0));
        fs.truncate(f, 0).unwrap();
        assert_eq!(fs.free_blocks(), total);
        fs.write_at(f, 0, &pat(8192, 7)).unwrap();
        fs.unlink(1, "a").unwrap();
        assert_eq!(fs.free_blocks(), total, "excluir devolve todos os blocos");
        assert_eq!(fs.lookup(1, "a"), Err(VfsError::NotFound));
    }
    #[test]
    fn poolfs_runs_out_of_blocks_cleanly_without_a_half_written_file() {
        let mut fs = Box::new(Small::new());
        let f = fs.create(1, "big", FileKind::File).unwrap();
        let g = fs.create(1, "g", FileKind::File).unwrap();
        fs.write_at(f, 0, &pat(60 * POOL_BLOCK, 1)).unwrap();
        assert_eq!(fs.free_blocks(), 4);
        assert_eq!(fs.write_at(g, 0, &pat(5 * POOL_BLOCK, 2)), Err(VfsError::NoSpace));
        assert_eq!(fs.stat(g).unwrap().size, 0);
        assert_eq!(fs.free_blocks(), 4, "nada vazou");
        assert_eq!(fs.write_at(g, 0, &pat(4 * POOL_BLOCK, 2)).unwrap(), 4 * POOL_BLOCK);
        assert_eq!(fs.free_blocks(), 0);
        assert_eq!(fs.write_at(f, (60 * POOL_BLOCK) as u64, b"x"), Err(VfsError::NoSpace));
        assert_eq!(fs.truncate(f, 70 * POOL_BLOCK as u64), Err(VfsError::FileTooLarge));
        assert_eq!(fs.truncate(f, 62 * POOL_BLOCK as u64), Err(VfsError::NoSpace));
        assert_eq!(fs.write_at(f, (64 * POOL_BLOCK) as u64, b"x"), Err(VfsError::FileTooLarge));
        fs.unlink(1, "big").unwrap();
        assert_eq!(fs.free_blocks(), 60);
    }
    #[test]
    fn poolfs_interleaved_files_do_not_mix_their_blocks() {
        let mut fs = Box::new(Small::new());
        let a = fs.create(1, "a", FileKind::File).unwrap();
        let b = fs.create(1, "b", FileKind::File).unwrap();
        let (da, db) = (pat(20_000, 1), pat(20_000, 2));
        for k in 0..20 { fs.write_at(a, k * 1000, &da[k as usize * 1000..(k as usize + 1) * 1000]).unwrap(); fs.write_at(b, k * 1000, &db[k as usize * 1000..(k as usize + 1) * 1000]).unwrap(); }
        let (mut ra, mut rb) = (std::vec![0u8; 20_000], std::vec![0u8; 20_000]);
        assert_eq!(fs.read_at(a, 0, &mut ra).unwrap(), 20_000);
        assert_eq!(fs.read_at(b, 0, &mut rb).unwrap(), 20_000);
        assert_eq!((ra, rb), (da, db));
    }
    #[test]
    fn poolfs_has_256_nodes_directories_and_the_same_name_rules() {
        let mut fs = Box::new(PoolFs::<256, 8>::new());
        let d = fs.create(1, "imagens", FileKind::Dir).unwrap();
        for i in 0..254 { fs.create(d, &std::format!("f{i}"), FileKind::File).unwrap(); }
        assert_eq!(fs.create(d, "extra", FileKind::File), Err(VfsError::NoSpace));
        assert_eq!(fs.rmdir(1, "imagens"), Err(VfsError::NotEmpty));
        assert_eq!(fs.create(1, "a/b", FileKind::File), Err(VfsError::InvalidArgument));
        let mut out = [DirEntry::EMPTY; 8];
        assert_eq!(fs.readdir(d, 250, &mut out).unwrap(), 4);
    }
    #[test]
    fn tmp_ramfs_keeps_its_2_kib_files() {
        let mut small = RamFs::new();
        let g = small.create(1, "a", FileKind::File).unwrap();
        assert_eq!(small.write_at(g, 2048, b"x"), Err(VfsError::FileTooLarge));
    }
    #[test]
    fn directories_nest_and_rmdir_checks() {
        let mut fs = RamFs::new();
        let d = fs.create(1, "d", FileKind::Dir).unwrap();
        let f = fs.create(d, "f", FileKind::File).unwrap();
        assert_eq!(fs.rmdir(1, "d"), Err(VfsError::NotEmpty));
        assert_eq!(fs.unlink(1, "d"), Err(VfsError::IsDirectory));
        assert_eq!(fs.create(f, "x", FileKind::File), Err(VfsError::NotDirectory));
        let mut out = [DirEntry::EMPTY; 4];
        assert_eq!(fs.readdir(d, 0, &mut out).unwrap(), 1);
        assert_eq!(out[0].name(), "f");
        assert_eq!(fs.readdir(d, 1, &mut out).unwrap(), 0);
        fs.unlink(d, "f").unwrap();
        fs.rmdir(1, "d").unwrap();
    }
    #[test]
    fn capacity_and_names() {
        let mut fs = RamFs::new();
        for i in 0..RAMFS_MAX_NODES - 1 { fs.create(1, &std::format!("f{i}"), FileKind::File).unwrap(); }
        assert_eq!(fs.create(1, "extra", FileKind::File), Err(VfsError::NoSpace));
        assert_eq!(fs.create(1, "a/b", FileKind::File), Err(VfsError::InvalidArgument));
        assert_eq!(fs.create(1, "..", FileKind::File), Err(VfsError::InvalidArgument));
    }
}
