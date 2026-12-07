//! VFS central do Fer: tipos comuns, erros (errno) e o trait `FileSystem`.
//!
//! O VFS e `no_std` e sem alocacao: todas as tabelas sao de tamanho fixo.
//! Concorrencia: o kernel e single-core com interrupcoes mascaradas; um `Vfs`
//! nunca e acessado de forma reentrante. Quando houver scheduler preemptivo,
//! o `Vfs` inteiro deve ficar atras de um lock.
pub mod async_io;
pub mod fdtable;
pub mod path;
pub mod ramfs;
pub mod table;

#[allow(unused_imports)]
pub use fdtable::{FdTable, OpenFile, FIRST_USER_FD, MAX_OPEN_FILES};
#[allow(unused_imports)]
pub use table::{VNode, Vfs, MAX_MOUNTS};

pub type Ino = u32;
/// Tamanho maximo de um componente de caminho (bytes).
pub const NAME_MAX: usize = 55;
/// Tamanho maximo de um caminho absoluto normalizado (bytes).
pub const PATH_MAX: usize = 255;

/// Erros do VFS. O valor numerico e o `errno` (estilo POSIX) devolvido,
/// negativado, pelas syscalls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum VfsError {
    NotFound = 2,
    Io = 5,
    BadFd = 9,
    NoMemory = 12,
    AccessDenied = 13,
    Fault = 14,
    Busy = 16,
    Exists = 17,
    CrossDevice = 18,
    NotDirectory = 20,
    IsDirectory = 21,
    InvalidArgument = 22,
    TooManyOpenFiles = 24,
    FileTooLarge = 27,
    NoSpace = 28,
    IllegalSeek = 29,
    ReadOnlyFs = 30,
    NameTooLong = 36,
    NotImplemented = 38,
    NotEmpty = 39,
}

impl VfsError {
    pub const fn errno(self) -> i32 { self as i32 }
    /// Valor de retorno de syscall (`-errno`).
    pub const fn to_ret(self) -> i64 { -(self as i32 as i64) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FileKind { File = 1, Dir = 2 }

/// Resultado de `stat`/`fstat`. Layout ABI (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Stat {
    pub ino: u32,
    pub kind: u32,
    pub size: u64,
}

impl Stat {
    pub const SIZE: usize = 16;
    pub fn file_kind(&self) -> FileKind { if self.kind == 2 { FileKind::Dir } else { FileKind::File } }
    pub fn to_bytes(&self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&self.ino.to_le_bytes());
        b[4..8].copy_from_slice(&self.kind.to_le_bytes());
        b[8..16].copy_from_slice(&self.size.to_le_bytes());
        b
    }
}

/// Entrada de diretorio devolvida por `readdir`. Layout ABI (64 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct DirEntry {
    pub ino: u32,
    pub kind: u8,
    pub name_len: u8,
    pub _pad: u16,
    pub name: [u8; 56],
}

impl DirEntry {
    pub const SIZE: usize = 64;
    pub const EMPTY: DirEntry = DirEntry { ino: 0, kind: 0, name_len: 0, _pad: 0, name: [0; 56] };
    pub fn new(ino: Ino, kind: FileKind, name: &str) -> Self {
        let mut e = Self::EMPTY;
        let n = name.len().min(NAME_MAX);
        e.ino = ino;
        e.kind = kind as u8;
        e.name_len = n as u8;
        e.name[..n].copy_from_slice(&name.as_bytes()[..n]);
        e
    }
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len as usize]).unwrap_or("?")
    }
    pub fn file_kind(&self) -> FileKind { if self.kind == 2 { FileKind::Dir } else { FileKind::File } }
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[0..4].copy_from_slice(&self.ino.to_le_bytes());
        b[4] = self.kind;
        b[5] = self.name_len;
        b[8..64].copy_from_slice(&self.name);
        b
    }
}

pub const O_READ: u32 = 1;
pub const O_WRITE: u32 = 2;
pub const O_CREATE: u32 = 4;
pub const O_TRUNC: u32 = 8;
pub const O_APPEND: u32 = 16;
pub const O_EXCL: u32 = 32;

/// Flags de `open` (ABI: mascara de bits `O_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenFlags(u32);

impl OpenFlags {
    pub const READ_ONLY: Self = Self(O_READ);
    pub const WRITE_ONLY: Self = Self(O_WRITE);
    pub const READ_WRITE: Self = Self(O_READ | O_WRITE);
    pub const CREATE_WRITE: Self = Self(O_WRITE | O_CREATE | O_TRUNC);

    /// Valida combinacoes: precisa de leitura ou escrita; TRUNC/APPEND exigem
    /// escrita; EXCL exige CREATE; bits desconhecidos sao rejeitados.
    pub fn from_bits(bits: u32) -> Result<Self, VfsError> {
        let known = O_READ | O_WRITE | O_CREATE | O_TRUNC | O_APPEND | O_EXCL;
        if bits & !known != 0 { return Err(VfsError::InvalidArgument); }
        if bits & (O_READ | O_WRITE) == 0 { return Err(VfsError::InvalidArgument); }
        if bits & (O_TRUNC | O_APPEND) != 0 && bits & O_WRITE == 0 { return Err(VfsError::InvalidArgument); }
        if bits & O_EXCL != 0 && bits & O_CREATE == 0 { return Err(VfsError::InvalidArgument); }
        Ok(Self(bits))
    }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn read(self) -> bool { self.0 & O_READ != 0 }
    pub const fn write(self) -> bool { self.0 & O_WRITE != 0 }
    pub const fn create(self) -> bool { self.0 & O_CREATE != 0 }
    pub const fn truncate(self) -> bool { self.0 & O_TRUNC != 0 }
    pub const fn append(self) -> bool { self.0 & O_APPEND != 0 }
    pub const fn excl(self) -> bool { self.0 & O_EXCL != 0 }
}

/// Contrato que cada sistema de arquivos implementa para ser montado no VFS.
/// Os numeros de inode sao opacos para o VFS; `root()` devolve o inode raiz.
pub trait FileSystem {
    fn name(&self) -> &'static str;
    fn root(&self) -> Ino;
    fn stat(&mut self, ino: Ino) -> Result<Stat, VfsError>;
    fn lookup(&mut self, dir: Ino, name: &str) -> Result<Ino, VfsError>;
    fn create(&mut self, dir: Ino, name: &str, kind: FileKind) -> Result<Ino, VfsError>;
    /// Le ate `buf.len()` bytes a partir de `offset`; devolve 0 no EOF.
    fn read_at(&mut self, ino: Ino, offset: u64, buf: &mut [u8]) -> Result<usize, VfsError>;
    /// Escreve `data` em `offset`, estendendo o arquivo se necessario.
    fn write_at(&mut self, ino: Ino, offset: u64, data: &[u8]) -> Result<usize, VfsError>;
    fn truncate(&mut self, ino: Ino, size: u64) -> Result<(), VfsError>;
    /// Remove um arquivo regular (diretorios: `IsDirectory`).
    fn unlink(&mut self, dir: Ino, name: &str) -> Result<(), VfsError>;
    /// Remove um diretorio vazio.
    fn rmdir(&mut self, dir: Ino, name: &str) -> Result<(), VfsError>;
    /// Copia entradas vivas a partir da posicao `start`; devolve quantas copiou.
    fn readdir(&mut self, dir: Ino, start: usize, out: &mut [DirEntry]) -> Result<usize, VfsError>;
    fn sync(&mut self) -> Result<(), VfsError> { Ok(()) }
}
