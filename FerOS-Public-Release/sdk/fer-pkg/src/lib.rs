#![no_std]
//! Constantes do formato de pacote Fer. Parser/assinatura serão implementados
//! em etapa própria; não há ainda formato de arquivo congelado.

pub const FER_PACKAGE_FORMAT_VERSION: u16 = 1;
pub const FER_PACKAGE_MAGIC: [u8; 4] = *b"FERP";

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackageArchitecture {
    Any = 0,
    X86_64 = 1,
    Aarch64 = 2,
    Armv7 = 3,
}
