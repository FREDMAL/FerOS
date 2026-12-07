//! Sistemas de arquivos: VFS (tabela de arquivos, caminhos, RamFs, E/S
//! assíncrona) e NextFS v2. (Legado: `Fs/`.)

#[cfg(any(target_os = "none", test))]
pub mod nextfs;
/// C20: NextFS v3 (volume do tamanho do disco, arquivos grandes).
#[cfg(any(target_os = "none", test))]
pub mod nextfs3;
#[cfg(any(target_os = "none", test))]
pub mod vfs;
