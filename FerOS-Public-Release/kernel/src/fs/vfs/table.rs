//! Tabela de montagem, resolucao de caminhos e operacoes de arquivo do VFS.
use super::fdtable::{FdTable, OpenFile};
use super::path::PathBuf;
use super::{DirEntry, FileKind, FileSystem, Ino, OpenFlags, Stat, VfsError, NAME_MAX, PATH_MAX};

pub const MAX_MOUNTS: usize = 4;
/// Inodes distintos abertos ao mesmo tempo no sistema todo (8 processos x 16 descritores + folga para o kernel).
pub const MAX_OPEN_INODES: usize = 160;

/// Handle resolvido para um objeto: qual montagem e qual inode nela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VNode {
    pub mount: u8,
    pub ino: Ino,
    pub kind: FileKind,
}

struct Mount<'a> {
    path: PathBuf,
    fs: &'a mut dyn FileSystem,
    /// Arquivos abertos nesta montagem (impede `umount` enquanto > 0).
    refs: u32,
}

pub struct Vfs<'a> {
    mounts: [Option<Mount<'a>>; MAX_MOUNTS],
    /// Quantos descritores (de qualquer processo) apontam para cada `(montagem, inode)`; contagem 0 = livre.
    /// Sem isto, `unlink`/`rmdir` de algo ABERTO liberava o inode e o descritor antigo passava a ler/escrever
    /// o proximo arquivo criado com o mesmo numero (vazamento e corrupcao de dados entre arquivos/processos).
    open_inodes: [(u8, Ino, u32); MAX_OPEN_INODES],
}

const SEEK_SET: u64 = 0;
const SEEK_CUR: u64 = 1;
const SEEK_END: u64 = 2;

impl<'a> Vfs<'a> {
    pub const fn new() -> Self { Self { mounts: [const { None }; MAX_MOUNTS], open_inodes: [(0, 0, 0); MAX_OPEN_INODES] } }

    // ------------------------------------------------- inodes abertos
    fn open_count(&self, mount: u8, ino: Ino) -> u32 {
        self.open_inodes.iter().find(|e| e.2 > 0 && e.0 == mount && e.1 == ino).map_or(0, |e| e.2)
    }
    fn open_ref(&mut self, mount: u8, ino: Ino) -> Result<(), VfsError> {
        if let Some(e) = self.open_inodes.iter_mut().find(|e| e.2 > 0 && e.0 == mount && e.1 == ino) { e.2 += 1; return Ok(()); }
        let e = self.open_inodes.iter_mut().find(|e| e.2 == 0).ok_or(VfsError::TooManyOpenFiles)?;
        *e = (mount, ino, 1);
        Ok(())
    }
    fn open_unref(&mut self, mount: u8, ino: Ino) {
        if let Some(e) = self.open_inodes.iter_mut().find(|e| e.2 > 0 && e.0 == mount && e.1 == ino) { e.2 -= 1; }
    }
    /// `Busy` se o objeto em `norm` esta aberto por algum descritor.
    fn ensure_closed(&mut self, norm: &PathBuf) -> Result<(), VfsError> {
        let v = self.walk(norm)?;
        if self.open_count(v.mount, v.ino) > 0 { Err(VfsError::Busy) } else { Ok(()) }
    }

    // ---------------------------------------------------------------- mounts
    pub fn mount_count(&self) -> usize { self.mounts.iter().filter(|m| m.is_some()).count() }

    fn mount_ref(&mut self, idx: u8) -> &mut Mount<'a> {
        self.mounts[idx as usize].as_mut().expect("indice de montagem valido")
    }

    /// Monta `fs` em `path`. A primeira montagem deve ser `/`; as demais exigem
    /// um diretorio existente que ainda nao seja ponto de montagem.
    pub fn mount(&mut self, path: &str, fs: &'a mut dyn FileSystem) -> Result<(), VfsError> {
        let norm = PathBuf::normalize(path)?;
        let slot = self.mounts.iter().position(Option::is_none).ok_or(VfsError::NoSpace)?;
        if self.mount_count() == 0 {
            if !norm.is_root() { return Err(VfsError::InvalidArgument); }
        } else {
            if self.mounts.iter().flatten().any(|m| m.path == norm) { return Err(VfsError::Busy); }
            let target = self.walk(&norm)?;
            if target.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        }
        self.mounts[slot] = Some(Mount { path: norm, fs, refs: 0 });
        Ok(())
    }

    /// Desmonta `path`. Falha com `Busy` se houver arquivos abertos ou montagens aninhadas.
    pub fn umount(&mut self, path: &str) -> Result<(), VfsError> {
        let norm = PathBuf::normalize(path)?;
        if norm.is_root() { return Err(VfsError::Busy); }
        let idx = self.mounts.iter().position(|m| m.as_ref().is_some_and(|m| m.path == norm))
            .ok_or(VfsError::InvalidArgument)?;
        if self.mounts[idx].as_ref().unwrap().refs > 0 { return Err(VfsError::Busy); }
        let nested = self.mounts.iter().flatten().any(|m| m.path != norm && m.path.strip_prefix(&norm).is_some());
        if nested { return Err(VfsError::Busy); }
        if let Some(m) = self.mounts[idx].as_mut() { m.fs.sync()?; }
        self.mounts[idx] = None;
        Ok(())
    }

    /// Montagem com o prefixo mais longo (em fronteira de componente).
    fn find_mount(&self, norm: &PathBuf) -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        for (i, m) in self.mounts.iter().enumerate() {
            if let Some(m) = m {
                if norm.strip_prefix(&m.path).is_some() {
                    let l = m.path.as_str().len();
                    if best.map_or(true, |(_, bl)| l > bl) { best = Some((i, l)); }
                }
            }
        }
        best.map(|(i, _)| i)
    }

    fn is_mountpoint(&self, norm: &PathBuf) -> bool {
        self.mounts.iter().flatten().any(|m| m.path == *norm)
    }

    // ------------------------------------------------------------ resolucao
    fn walk(&mut self, norm: &PathBuf) -> Result<VNode, VfsError> {
        let idx = self.find_mount(norm).ok_or(VfsError::NotFound)?;
        let rest = norm.strip_prefix(&self.mounts[idx].as_ref().unwrap().path).ok_or(VfsError::NotFound)?;
        let fs = &mut *self.mounts[idx].as_mut().unwrap().fs;
        let mut ino = fs.root();
        let mut kind = FileKind::Dir;
        for comp in rest.split('/').filter(|c| !c.is_empty()) {
            if kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
            ino = fs.lookup(ino, comp)?;
            kind = fs.stat(ino)?.file_kind();
        }
        Ok(VNode { mount: idx as u8, ino, kind })
    }

    /// Resolve um caminho absoluto para um `VNode` (cruza pontos de montagem).
    pub fn resolve(&mut self, path: &str) -> Result<VNode, VfsError> {
        let norm = PathBuf::normalize(path)?;
        self.walk(&norm)
    }

    /// Resolve o diretorio pai e devolve `(vnode_pai, nome)`.
    fn resolve_parent<'p>(&mut self, norm: &'p PathBuf) -> Result<(VNode, &'p str), VfsError> {
        let (parent, name) = norm.split_parent()?;
        let pv = self.walk(&parent)?;
        if pv.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        Ok((pv, name))
    }

    // ------------------------------------------------------------- metadados
    pub fn stat(&mut self, path: &str) -> Result<Stat, VfsError> {
        let v = self.resolve(path)?;
        self.mount_ref(v.mount).fs.stat(v.ino)
    }

    pub fn fstat(&mut self, fds: &FdTable, fd: u32) -> Result<Stat, VfsError> {
        let f = fds.get(fd)?;
        self.mount_ref(f.vnode.mount).fs.stat(f.vnode.ino)
    }

    pub fn readdir(&mut self, path: &str, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError> {
        let v = self.resolve(path)?;
        if v.kind != FileKind::Dir { return Err(VfsError::NotDirectory); }
        self.mount_ref(v.mount).fs.readdir(v.ino, start, out)
    }

    // ------------------------------------------------------- criar / remover
    pub fn mkdir(&mut self, path: &str) -> Result<(), VfsError> {
        let norm = PathBuf::normalize(path)?;
        if norm.is_root() || self.is_mountpoint(&norm) { return Err(VfsError::Exists); }
        let (pv, name) = self.resolve_parent(&norm)?;
        self.mount_ref(pv.mount).fs.create(pv.ino, name, FileKind::Dir).map(|_| ())
    }

    pub fn unlink(&mut self, path: &str) -> Result<(), VfsError> {
        let norm = PathBuf::normalize(path)?;
        if norm.is_root() || self.is_mountpoint(&norm) { return Err(VfsError::Busy); }
        self.ensure_closed(&norm)?;
        let (pv, name) = self.resolve_parent(&norm)?;
        self.mount_ref(pv.mount).fs.unlink(pv.ino, name)
    }

    pub fn rmdir(&mut self, path: &str) -> Result<(), VfsError> {
        let norm = PathBuf::normalize(path)?;
        if norm.is_root() || self.is_mountpoint(&norm) { return Err(VfsError::Busy); }
        self.ensure_closed(&norm)?;
        let (pv, name) = self.resolve_parent(&norm)?;
        self.mount_ref(pv.mount).fs.rmdir(pv.ino, name)
    }

    pub fn sync(&mut self) -> Result<(), VfsError> {
        for m in self.mounts.iter_mut().flatten() { m.fs.sync()?; }
        Ok(())
    }

    // --------------------------------------------------- descritores abertos
    /// Abre `path` e devolve um descritor local ao processo dono de `fds`.
    pub fn open(&mut self, fds: &mut FdTable, path: &str, flags: OpenFlags) -> Result<u32, VfsError> {
        // Reserva o descritor antes de qualquer efeito colateral (create/truncate).
        let slot = fds.free_slot()?;
        if !self.open_inodes.iter().any(|e| e.2 == 0) { return Err(VfsError::TooManyOpenFiles); }
        let norm = PathBuf::normalize(path)?;
        let vnode = match self.walk(&norm) {
            Ok(v) => {
                if flags.create() && flags.excl() { return Err(VfsError::Exists); }
                if v.kind == FileKind::Dir && flags.write() { return Err(VfsError::IsDirectory); }
                if v.kind == FileKind::File && flags.truncate() {
                    self.mount_ref(v.mount).fs.truncate(v.ino, 0)?;
                }
                v
            }
            Err(VfsError::NotFound) if flags.create() => {
                let (pv, name) = self.resolve_parent(&norm)?;
                let ino = self.mount_ref(pv.mount).fs.create(pv.ino, name, FileKind::File)?;
                VNode { mount: pv.mount, ino, kind: FileKind::File }
            }
            Err(e) => return Err(e),
        };
        self.open_ref(vnode.mount, vnode.ino)?; // nao falha: ha entrada livre (verificado acima) ou o inode ja tem uma
        self.mount_ref(vnode.mount).refs += 1;
        Ok(fds.install(slot, OpenFile { vnode, offset: 0, flags }))
    }

    pub fn read(&mut self, fds: &mut FdTable, fd: u32, buf: &mut [u8]) -> Result<usize, VfsError> {
        let mut f = fds.get(fd)?;
        if !f.flags.read() { return Err(VfsError::BadFd); }
        if f.vnode.kind == FileKind::Dir { return Err(VfsError::IsDirectory); }
        let n = self.mount_ref(f.vnode.mount).fs.read_at(f.vnode.ino, f.offset, buf)?;
        f.offset += n as u64;
        fds.set(fd, f)?;
        Ok(n)
    }

    pub fn write(&mut self, fds: &mut FdTable, fd: u32, data: &[u8]) -> Result<usize, VfsError> {
        let mut f = fds.get(fd)?;
        if !f.flags.write() { return Err(VfsError::BadFd); }
        if f.vnode.kind == FileKind::Dir { return Err(VfsError::IsDirectory); }
        let fs = &mut *self.mount_ref(f.vnode.mount).fs;
        if f.flags.append() { f.offset = fs.stat(f.vnode.ino)?.size; }
        let n = fs.write_at(f.vnode.ino, f.offset, data)?;
        f.offset += n as u64;
        fds.set(fd, f)?;
        Ok(n)
    }

    pub fn lseek(&mut self, fds: &mut FdTable, fd: u32, offset: i64, whence: u64) -> Result<u64, VfsError> {
        let mut f = fds.get(fd)?;
        if f.vnode.kind == FileKind::Dir { return Err(VfsError::IllegalSeek); }
        let base: i64 = match whence {
            SEEK_SET => 0,
            SEEK_CUR => f.offset as i64,
            SEEK_END => self.mount_ref(f.vnode.mount).fs.stat(f.vnode.ino)?.size as i64,
            _ => return Err(VfsError::InvalidArgument),
        };
        let new = base.checked_add(offset).ok_or(VfsError::InvalidArgument)?;
        if new < 0 { return Err(VfsError::InvalidArgument); }
        f.offset = new as u64;
        fds.set(fd, f)?;
        Ok(f.offset)
    }

    pub fn close(&mut self, fds: &mut FdTable, fd: u32) -> Result<(), VfsError> {
        let f = fds.take(fd)?;
        self.open_unref(f.vnode.mount, f.vnode.ino);
        let m = self.mount_ref(f.vnode.mount);
        m.refs = m.refs.saturating_sub(1);
        Ok(())
    }

    /// Fecha todos os descritores (usado na saida do processo).
    pub fn close_all(&mut self, fds: &mut FdTable) {
        let mut drained = [None; super::MAX_OPEN_FILES];
        for (d, f) in drained.iter_mut().zip(fds.drain()) { *d = Some(f); }
        for f in drained.into_iter().flatten() {
            self.open_unref(f.vnode.mount, f.vnode.ino);
            if let Some(m) = self.mounts[f.vnode.mount as usize].as_mut() { m.refs = m.refs.saturating_sub(1); }
        }
    }

    pub fn mount_refs(&self, path: &str) -> Option<u32> {
        let norm = PathBuf::normalize(path).ok()?;
        self.mounts.iter().flatten().find(|m| m.path == norm).map(|m| m.refs)
    }
}

const _: () = assert!(NAME_MAX < PATH_MAX);

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::fs::nextfs::{testdisk::MemDisk, NextFs};
    use crate::fs::vfs::ramfs::RamFs;
    use crate::fs::vfs::{FIRST_USER_FD, MAX_OPEN_FILES, O_APPEND, O_CREATE, O_EXCL, O_READ, O_TRUNC, O_WRITE};

    fn rw_create() -> OpenFlags { OpenFlags::from_bits(O_READ | O_WRITE | O_CREATE).unwrap() }

    #[test]
    fn open_flags_validation() {
        assert!(OpenFlags::from_bits(0).is_err());
        assert!(OpenFlags::from_bits(O_READ | O_TRUNC).is_err());
        assert!(OpenFlags::from_bits(O_READ | O_APPEND).is_err());
        assert!(OpenFlags::from_bits(O_WRITE | O_EXCL).is_err());
        assert!(OpenFlags::from_bits(O_READ | 0x8000).is_err());
        assert!(OpenFlags::from_bits(O_WRITE | O_CREATE | O_EXCL).is_ok());
    }

    #[test]
    fn mount_rules_and_path_resolution_across_mounts() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut tmp = RamFs::new();
        let mut other = RamFs::new();
        let mut other2 = RamFs::new();
        let mut vfs = Vfs::new();
        assert_eq!(vfs.mount("/tmp", &mut other).err(), Some(VfsError::InvalidArgument)); // 1a montagem precisa ser "/"
        vfs.mount("/", &mut root).unwrap();
        assert_eq!(vfs.mount("/tmp", &mut other2).err(), Some(VfsError::NotFound)); // alvo inexistente
        vfs.mkdir("/tmp").unwrap();
        vfs.mount("/tmp", &mut tmp).unwrap();
        assert_eq!(vfs.mount_count(), 2);
        assert_eq!(vfs.mkdir("/tmp"), Err(VfsError::Exists));
        assert_eq!(vfs.unlink("/tmp"), Err(VfsError::Busy));
        assert_eq!(vfs.rmdir("/tmp"), Err(VfsError::Busy));

        let mut fds = FdTable::new();
        let a = vfs.open(&mut fds, "/tmp/x.txt", rw_create()).unwrap();
        vfs.write(&mut fds, a, b"em ram").unwrap();
        // ".." e "." sao resolvidos lexicalmente, incluindo atravessar o ponto de montagem
        assert_eq!(vfs.stat("/tmp/../tmp/./x.txt").unwrap().size, 6);
        assert_eq!(vfs.stat("/tmp/..").unwrap().kind, 2);
        assert_eq!(vfs.resolve("/tmp").unwrap().mount, 1);
        assert_eq!(vfs.resolve("/").unwrap().mount, 0);
        let b = vfs.open(&mut fds, "/disk.txt", rw_create()).unwrap();
        assert_eq!(vfs.resolve("/disk.txt").unwrap().mount, 0);
        vfs.close(&mut fds, a).unwrap();
        vfs.close(&mut fds, b).unwrap();
    }

    #[test]
    fn unlink_of_an_open_file_is_refused_so_the_inode_is_never_reused_under_a_live_fd() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut tmp = RamFs::new();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        vfs.mkdir("/tmp").unwrap();
        vfs.mount("/tmp", &mut tmp).unwrap();
        for base in ["", "/tmp"] {
            let (mut gui, mut other) = (FdTable::new(), FdTable::new());
            let victim = std::format!("{}/segredo.txt", base);
            let fd = vfs.open(&mut gui, &victim, rw_create()).unwrap();
            vfs.write(&mut gui, fd, b"antigo").unwrap();
            // outro processo tenta apagar enquanto o descritor esta vivo: recusado
            assert_eq!(vfs.unlink(&victim), Err(VfsError::Busy), "{base}");
            // um segundo descritor (outro processo) tambem segura o inode
            let fd2 = vfs.open(&mut other, &victim, OpenFlags::READ_ONLY).unwrap();
            vfs.close(&mut gui, fd).unwrap();
            assert_eq!(vfs.unlink(&victim), Err(VfsError::Busy), "ainda aberto por outro processo ({base})");
            vfs.close_all(&mut other);
            let _ = fd2;
            vfs.unlink(&victim).unwrap();
            // diretorio aberto tambem nao pode ser removido
            let dir = std::format!("{}/pasta", base);
            vfs.mkdir(&dir).unwrap();
            let d = vfs.open(&mut gui, &dir, OpenFlags::READ_ONLY).unwrap();
            assert_eq!(vfs.rmdir(&dir), Err(VfsError::Busy));
            vfs.close(&mut gui, d).unwrap();
            vfs.rmdir(&dir).unwrap();
            assert_eq!(gui.open_count() + other.open_count(), 0);
        }
        assert!(vfs.open_inodes.iter().all(|e| e.2 == 0), "nenhuma contagem vazou");
    }

    #[test]
    fn umount_is_busy_with_open_files_or_nested_mounts() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut tmp = RamFs::new();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        vfs.mkdir("/tmp").unwrap();
        vfs.mount("/tmp", &mut tmp).unwrap();
        let mut fds = FdTable::new();
        let fd = vfs.open(&mut fds, "/tmp/f", rw_create()).unwrap();
        assert_eq!(vfs.mount_refs("/tmp"), Some(1));
        assert_eq!(vfs.umount("/tmp"), Err(VfsError::Busy));
        assert_eq!(vfs.umount("/"), Err(VfsError::Busy));
        vfs.close_all(&mut fds);
        assert_eq!(fds.open_count(), 0);
        assert_eq!(vfs.mount_refs("/tmp"), Some(0));
        vfs.umount("/tmp").unwrap();
        assert_eq!(vfs.stat("/tmp/f"), Err(VfsError::NotFound)); // /tmp do NextFS esta vazio de novo
        assert_eq!(vfs.close(&mut fds, fd), Err(VfsError::BadFd));
    }

    #[test]
    fn descriptors_modes_offsets_seek_append_truncate() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        vfs.mkdir("/d").unwrap();
        let mut fds = FdTable::new();
        let w = vfs.open(&mut fds, "/d/f", OpenFlags::CREATE_WRITE).unwrap();
        assert_eq!(w, FIRST_USER_FD);
        assert_eq!(vfs.read(&mut fds, w, &mut [0u8; 1]), Err(VfsError::BadFd)); // sem O_READ
        vfs.write(&mut fds, w, b"0123456789").unwrap();
        vfs.write(&mut fds, w, b"ab").unwrap(); // continua no offset (antes: Unsupported)
        assert_eq!(vfs.lseek(&mut fds, w, 3, 0).unwrap(), 3);
        vfs.write(&mut fds, w, b"XY").unwrap(); // escrita parcial no meio
        vfs.close(&mut fds, w).unwrap();

        let r = vfs.open(&mut fds, "/d/f", OpenFlags::READ_ONLY).unwrap();
        assert_eq!(vfs.write(&mut fds, r, b"x"), Err(VfsError::BadFd));
        let mut buf = [0u8; 32];
        let n = vfs.read(&mut fds, r, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"012XY56789ab");
        assert_eq!(vfs.read(&mut fds, r, &mut buf).unwrap(), 0); // EOF
        assert_eq!(vfs.lseek(&mut fds, r, -2, 2).unwrap(), 10);
        assert_eq!(vfs.read(&mut fds, r, &mut buf).unwrap(), 2);
        assert_eq!(vfs.lseek(&mut fds, r, -100, 1), Err(VfsError::InvalidArgument));
        assert_eq!(vfs.lseek(&mut fds, r, 0, 9), Err(VfsError::InvalidArgument));
        assert_eq!(vfs.fstat(&fds, r).unwrap().size, 12);

        let ap = vfs.open(&mut fds, "/d/f", OpenFlags::from_bits(O_WRITE | O_APPEND).unwrap()).unwrap();
        vfs.write(&mut fds, ap, b"!!").unwrap();
        assert_eq!(vfs.stat("/d/f").unwrap().size, 14);
        let t = vfs.open(&mut fds, "/d/f", OpenFlags::from_bits(O_WRITE | O_TRUNC).unwrap()).unwrap();
        assert_eq!(vfs.stat("/d/f").unwrap().size, 0);
        for fd in [r, ap, t] { vfs.close(&mut fds, fd).unwrap(); }
    }

    #[test]
    fn open_error_cases() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        vfs.mkdir("/d").unwrap();
        let mut fds = FdTable::new();
        assert_eq!(vfs.open(&mut fds, "/nada", OpenFlags::READ_ONLY), Err(VfsError::NotFound));
        assert_eq!(vfs.open(&mut fds, "/semdir/f", rw_create()), Err(VfsError::NotFound));
        assert_eq!(vfs.open(&mut fds, "relativo", OpenFlags::READ_ONLY), Err(VfsError::InvalidArgument));
        assert_eq!(vfs.open(&mut fds, "/d", OpenFlags::READ_WRITE), Err(VfsError::IsDirectory));
        let ex = OpenFlags::from_bits(O_WRITE | O_CREATE | O_EXCL).unwrap();
        let f = vfs.open(&mut fds, "/f", ex).unwrap();
        assert_eq!(vfs.open(&mut fds, "/f", ex), Err(VfsError::Exists));
        vfs.close(&mut fds, f).unwrap();
        // abrir diretorio para leitura e permitido (fstat), mas read falha
        let dfd = vfs.open(&mut fds, "/d", OpenFlags::READ_ONLY).unwrap();
        assert_eq!(vfs.read(&mut fds, dfd, &mut [0u8; 4]), Err(VfsError::IsDirectory));
        assert_eq!(vfs.lseek(&mut fds, dfd, 0, 0), Err(VfsError::IllegalSeek));
        assert_eq!(vfs.fstat(&fds, dfd).unwrap().kind, 2);
        vfs.close(&mut fds, dfd).unwrap();
        // /f e arquivo: usar como diretorio
        assert_eq!(vfs.open(&mut fds, "/f/x", rw_create()), Err(VfsError::NotDirectory));
        assert_eq!(vfs.mkdir("/f/sub"), Err(VfsError::NotDirectory));
        assert_eq!(vfs.mkdir("/"), Err(VfsError::Exists));
        assert_eq!(vfs.unlink("/"), Err(VfsError::Busy));
        assert_eq!(vfs.close(&mut fds, 0), Err(VfsError::BadFd));
        assert_eq!(vfs.close(&mut fds, 99), Err(VfsError::BadFd));
    }

    #[test]
    fn fd_table_limit_and_failed_open_has_no_side_effects() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        let mut fds = FdTable::new();
        for i in 0..MAX_OPEN_FILES {
            let fd = vfs.open(&mut fds, &std::format!("/f{i}"), rw_create()).unwrap();
            assert_eq!(fd, FIRST_USER_FD + i as u32);
        }
        // tabela cheia: nao pode nem criar o arquivo
        assert_eq!(vfs.open(&mut fds, "/extra", rw_create()), Err(VfsError::TooManyOpenFiles));
        assert_eq!(vfs.stat("/extra"), Err(VfsError::NotFound));
        vfs.close(&mut fds, 5).unwrap();
        assert_eq!(vfs.open(&mut fds, "/extra", rw_create()).unwrap(), 5); // slot reaproveitado
    }

    #[test]
    fn process_descriptor_tables_are_independent() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        let mut a = FdTable::new();
        let mut b = FdTable::new();
        let fa = vfs.open(&mut a, "/shared", OpenFlags::CREATE_WRITE).unwrap();
        vfs.write(&mut a, fa, b"separate offsets").unwrap();
        vfs.close(&mut a, fa).unwrap();
        let fa = vfs.open(&mut a, "/shared", OpenFlags::READ_ONLY).unwrap();
        let mut one = [0u8; 1];
        vfs.read(&mut a, fa, &mut one).unwrap();
        let fb = vfs.open(&mut b, "/shared", OpenFlags::READ_ONLY).unwrap();
        assert_eq!((fa, fb), (3, 3)); // mesmo numero de fd, tabelas distintas
        vfs.read(&mut b, fb, &mut one).unwrap();
        assert_eq!(one[0], b's'); // B comeca do offset 0
        assert_eq!(a.get(fa).unwrap().offset, 1);
        assert_eq!(b.get(fb).unwrap().offset, 1);
        vfs.close(&mut b, fb).unwrap();
        assert_eq!(vfs.read(&mut b, fb, &mut one), Err(VfsError::BadFd)); // fechar em B nao afeta A
        assert_eq!(vfs.read(&mut a, fa, &mut one).unwrap(), 1);
    }

    #[test]
    fn readdir_and_rmdir_through_vfs() {
        let mut root = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut root).unwrap();
        vfs.mkdir("/a").unwrap();
        vfs.mkdir("/a/b").unwrap();
        let mut fds = FdTable::new();
        let f = vfs.open(&mut fds, "/a/f", OpenFlags::CREATE_WRITE).unwrap();
        vfs.close(&mut fds, f).unwrap();
        let mut out = [DirEntry::EMPTY; 8];
        assert_eq!(vfs.readdir("/a", 0, &mut out).unwrap(), 2);
        assert_eq!((out[0].name(), out[0].file_kind()), ("b", FileKind::Dir));
        assert_eq!((out[1].name(), out[1].file_kind()), ("f", FileKind::File));
        assert_eq!(vfs.readdir("/a/f", 0, &mut out), Err(VfsError::NotDirectory));
        assert_eq!(vfs.rmdir("/a"), Err(VfsError::NotEmpty));
        vfs.unlink("/a/f").unwrap();
        vfs.rmdir("/a/b").unwrap();
        vfs.rmdir("/a").unwrap();
        assert_eq!(vfs.readdir("/a", 0, &mut out), Err(VfsError::NotFound));
    }
}
