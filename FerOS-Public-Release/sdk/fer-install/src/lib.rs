//! C17 — instalação e atualização do FerOS.
//!
//! Arquitetura (veja `docs/INSTALADOR.md`):
//! * **Camada 1, núcleo imutável em slots A/B.** Kernel, módulos Ring 3 e carregador ficam na partição EFI (FAT32,
//!   que o GRUB lê): `/feros/A/` e `/feros/B/`. Uma atualização grava o slot que NÃO está em uso, enquanto o sistema
//!   roda; a troca é só um reinício normal.
//! * **Cão de guarda de boot.** O GRUB marca a versão nova como "em teste" (`grubenv`); se o FerOS não confirmar que
//!   subiu (interface no ar), o próximo boot volta sozinho para o slot anterior e põe a versão nova em quarentena.
//! * **Assinatura.** Toda mídia e todo repositório de atualização levam um manifesto assinado (Ed25519) com o SHA-256 de
//!   cada arquivo e de cada bloco de 1 MiB; nada é gravado sem conferir.
//! * **Baixar só o que mudou.** Arquivos com o mesmo SHA-256 do slot em uso são copiados localmente; os outros vêm
//!   pela rede em blocos de 1 MiB (cada um conferido), então uma queda no meio só repete o bloco.
//! * **Dados do usuário** ficam na partição FerOS (NextFS), fora dos slots: atualizar nunca mexe neles.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod crc;
pub mod disks;
pub mod gpt;
pub mod grub;
pub mod install;
pub mod layout;
pub mod manifest;
pub mod nextfs;
pub mod update;
/// Disco esparso na memória: testes e a instalação de teste (disco sem driver).
pub mod testkit;

pub use fatcore::Block;
/// A FAT32/GPT do Fer (o laço principal e os testes usam os mesmos tipos).
pub use fatcore;

/// SHA-256 em hexadecimal minúsculo.
pub fn sha256_hex(data: &[u8]) -> alloc::string::String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(data))
}

pub fn hex(bytes: &[u8]) -> alloc::string::String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = alloc::string::String::with_capacity(bytes.len() * 2);
    for b in bytes { s.push(D[(b >> 4) as usize] as char); s.push(D[(b & 15) as usize] as char); }
    s
}

pub fn unhex(s: &str) -> Option<alloc::vec::Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    let v = |c: u8| match c { b'0'..=b'9' => Some(c - b'0'), b'a'..=b'f' => Some(c - b'a' + 10), b'A'..=b'F' => Some(c - b'A' + 10), _ => None };
    s.as_bytes().chunks(2).map(|p| Some(v(p[0])? << 4 | v(p[1])?)).collect()
}

/// Tamanho para gente, em base 10 e com vírgula ("256 GB", "15,9 GB", "800 MB"), como nos discos à venda.
pub fn human_size(bytes: u64) -> alloc::string::String {
    use alloc::format;
    const G: u64 = 1_000_000_000;
    const M: u64 = 1_000_000;
    if bytes >= 100 * G { format!("{} GB", (bytes + G / 2) / G) }
    else if bytes >= G { let t = (bytes + G / 20) / (G / 10); format!("{},{} GB", t / 10, t % 10) }
    else if bytes >= M { format!("{} MB", (bytes + M / 2) / M) }
    else { format!("{} KB", bytes.div_ceil(1000)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers() {
        assert_eq!(human_size(256_060_514_304), "256 GB");
        assert_eq!(human_size(15_931_539_456), "15,9 GB");
        assert_eq!(human_size(800_000_000), "800 MB");
        assert_eq!(human_size(1_073_741_824), "1,1 GB");
        assert_eq!(unhex(&hex(&[0, 1, 0xab, 0xff])).unwrap(), [0, 1, 0xab, 0xff]);
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
