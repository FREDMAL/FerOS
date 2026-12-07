//! Tabela de descritores por processo. Nao guarda ponteiros emprestados: pode
//! viver dentro da estrutura do processo e sobreviver a trocas de contexto.
use super::{table::VNode, OpenFlags, VfsError};

/// Descritores 0, 1 e 2 sao reservados (stdin/stdout/stderr do console).
pub const FIRST_USER_FD: u32 = 3;
pub const MAX_OPEN_FILES: usize = 16;

/// Descricao de arquivo aberto: vnode + posicao + modo.
#[derive(Clone, Copy, Debug)]
pub struct OpenFile {
    pub vnode: VNode,
    pub offset: u64,
    pub flags: OpenFlags,
}

pub struct FdTable {
    slots: [Option<OpenFile>; MAX_OPEN_FILES],
}

impl FdTable {
    pub const fn new() -> Self { Self { slots: [None; MAX_OPEN_FILES] } }

    pub fn open_count(&self) -> usize { self.slots.iter().filter(|s| s.is_some()).count() }

    pub(crate) fn free_slot(&self) -> Result<usize, VfsError> {
        self.slots.iter().position(Option::is_none).ok_or(VfsError::TooManyOpenFiles)
    }
    pub(crate) fn install(&mut self, slot: usize, file: OpenFile) -> u32 {
        self.slots[slot] = Some(file);
        FIRST_USER_FD + slot as u32
    }
    fn index(fd: u32) -> Result<usize, VfsError> {
        if fd < FIRST_USER_FD { return Err(VfsError::BadFd); }
        let i = (fd - FIRST_USER_FD) as usize;
        if i >= MAX_OPEN_FILES { Err(VfsError::BadFd) } else { Ok(i) }
    }
    pub fn get(&self, fd: u32) -> Result<OpenFile, VfsError> {
        self.slots[Self::index(fd)?].ok_or(VfsError::BadFd)
    }
    pub(crate) fn set(&mut self, fd: u32, file: OpenFile) -> Result<(), VfsError> {
        let i = Self::index(fd)?;
        if self.slots[i].is_none() { return Err(VfsError::BadFd); }
        self.slots[i] = Some(file);
        Ok(())
    }
    pub(crate) fn take(&mut self, fd: u32) -> Result<OpenFile, VfsError> {
        self.slots[Self::index(fd)?].take().ok_or(VfsError::BadFd)
    }
    pub(crate) fn drain(&mut self) -> impl Iterator<Item = OpenFile> + '_ {
        self.slots.iter_mut().filter_map(Option::take)
    }
}

impl Default for FdTable { fn default() -> Self { Self::new() } }
