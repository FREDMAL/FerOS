//! Particoes (MBR/GPT) e sistemas de arquivos de pendrive em RAM/USB: **FAT16/FAT32 leitura e escrita (nomes longos VFAT)** e **exFAT, NTFS e ISO9660 so leitura**.
//! Tudo sobre o trait [`Block`] (setores), entao roda igual sobre um pendrive USB e sobre uma imagem na memoria nos testes.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod cache;
pub mod exfat;
pub mod fat;
pub mod iso;
pub mod ntfs;
pub mod mkfs;
pub mod part;
#[cfg(test)]
mod tests;

use alloc::{boxed::Box, string::String, vec::Vec};

/// Dispositivo de blocos (o pendrive inteiro; as particoes sao tratadas por `base` dentro de cada sistema de arquivos).
pub trait Block {
    fn block_size(&self) -> u32;
    fn blocks(&self) -> u64;
    /// Le `count` blocos a partir de `lba` e os ACRESCENTA a `out`.
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String>;
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    NotFound,
    Exists,
    NotDir,
    IsDir,
    NoSpace,
    NotEmpty,
    ReadOnly,
    BadName,
    TooLarge,
    Corrupt(&'static str),
    Io(String),
}
impl FsError {
    /// errno estilo POSIX (o mesmo que o kernel devolve).
    pub fn errno(&self) -> i64 {
        match self {
            FsError::NotFound => 2,
            FsError::Io(_) => 5,
            FsError::Exists => 17,
            FsError::NotDir => 20,
            FsError::IsDir => 21,
            FsError::BadName | FsError::Corrupt(_) => 22,
            FsError::TooLarge => 27,
            FsError::NoSpace => 28,
            FsError::ReadOnly => 30,
            FsError::NotEmpty => 39,
        }
    }
}
impl From<String> for FsError { fn from(s: String) -> Self { FsError::Io(s) } }
pub type Res<T> = Result<T, FsError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

/// Um volume montado. Os caminhos sao relativos a raiz do volume ("/", "/fotos/a.jpg"), separados por '/'.
pub trait Fs {
    fn kind(&self) -> &'static str;
    fn label(&self) -> String;
    fn writable(&self) -> bool;
    /// Aviso curto sobre o volume (vazio se esta tudo normal), por exemplo NTFS marcado como sujo.
    fn note(&self) -> &'static str { "" }
    fn list(&mut self, b: &mut dyn Block, path: &str) -> Res<Vec<Entry>>;
    /// `(e pasta, tamanho)`
    fn stat(&mut self, b: &mut dyn Block, path: &str) -> Res<(bool, u64)>;
    fn read(&mut self, b: &mut dyn Block, path: &str, offset: u64, buf: &mut [u8]) -> Res<usize>;
    /// Cria o arquivo vazio, ou zera o existente.
    fn create(&mut self, b: &mut dyn Block, path: &str) -> Res<()>;
    fn write(&mut self, b: &mut dyn Block, path: &str, offset: u64, data: &[u8]) -> Res<usize>;
    fn mkdir(&mut self, b: &mut dyn Block, path: &str) -> Res<()>;
    fn unlink(&mut self, b: &mut dyn Block, path: &str) -> Res<()>;
    fn rmdir(&mut self, b: &mut dyn Block, path: &str) -> Res<()>;
    /// Grava o que ficou pendente e marca o volume como "limpo" (chamar quando as copias terminam e antes de tirar o pendrive).
    fn sync(&mut self, b: &mut dyn Block) -> Res<()>;
    /// Relogio para os carimbos de data/hora dos arquivos novos (campos de data e hora do DOS).
    fn set_clock(&mut self, _dos_date: u16, _dos_time: u16) {}
}

/// Um volume achado num pendrive: onde comeca, quanto tem e o sistema de arquivos pronto para uso.
pub struct Volume {
    pub start: u64,
    pub len: u64,
    pub fs: Box<dyn Fs>,
}

pub fn split_path(path: &str) -> Vec<&str> { path.split('/').filter(|c| !c.is_empty() && *c != ".").collect() }

pub(crate) fn utf16_units(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
pub(crate) fn from_utf16(u: &[u16]) -> String { char::decode_utf16(u.iter().copied()).map(|r| r.unwrap_or('?')).collect() }
pub(crate) fn fold(s: &str) -> String { s.chars().flat_map(|c| c.to_lowercase()).collect() }
pub(crate) fn le16(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
pub(crate) fn le32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) }
pub(crate) fn le64(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }
