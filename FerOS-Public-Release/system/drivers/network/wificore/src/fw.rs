//! ETAPA 3 — o firmware embutido e sua verificação. Nada aqui fala com o chip.
use crate::sha256::{hex, sha256};
use alloc::string::String;

/// O arquivo que o usuário forneceu (linux-firmware `mrvl/pcie8897_uapsta.bin`).
pub static FIRMWARE: &[u8] = include_bytes!("../firmware/pcie8897_uapsta.bin");
pub const FIRMWARE_LEN: usize = 723_540;
pub const FIRMWARE_SHA256: &str = "cf4f51f41bd7ef4d7fe65fb76b8a2a0897bc70a0742bc4aea13d93b03fffd03a";
/// O driver do Linux baixa o firmware em blocos deste tamanho máximo (valor de memória; confirmar na etapa 5).
pub const DOWNLOAD_BLOCK: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum FwCheck { Ok, Empty, WrongLen(usize), WrongHash(String) }

/// Confere um firmware (o embutido ou um lido do disco) contra o tamanho e o hash esperados.
pub fn verify(bytes: &[u8]) -> FwCheck {
    if bytes.is_empty() { return FwCheck::Empty; }
    if bytes.len() != FIRMWARE_LEN { return FwCheck::WrongLen(bytes.len()); }
    let h = hex(&sha256(bytes));
    if h == FIRMWARE_SHA256 { FwCheck::Ok } else { FwCheck::WrongHash(h) }
}

/// Divide o firmware nos blocos que serão enviados ao chip (o último pode ser menor).
pub fn blocks(bytes: &[u8]) -> impl Iterator<Item = &[u8]> { bytes.chunks(DOWNLOAD_BLOCK) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_firmware_is_the_expected_one() {
        assert_eq!(FIRMWARE.len(), FIRMWARE_LEN);
        assert_eq!(verify(FIRMWARE), FwCheck::Ok);
    }
    #[test]
    fn corrupted_or_wrong_files_are_rejected() {
        assert_eq!(verify(&[]), FwCheck::Empty);
        assert_eq!(verify(&FIRMWARE[..100]), FwCheck::WrongLen(100));
        let mut b = FIRMWARE.to_vec();
        b[1000] ^= 1;
        assert!(matches!(verify(&b), FwCheck::WrongHash(_)));
    }
    #[test]
    fn blocks_cover_everything_once() {
        let n: usize = blocks(FIRMWARE).map(|b| b.len()).sum();
        assert_eq!(n, FIRMWARE_LEN);
        assert_eq!(blocks(FIRMWARE).count(), FIRMWARE_LEN.div_ceil(DOWNLOAD_BLOCK));
        assert!(blocks(FIRMWARE).all(|b| b.len() <= DOWNLOAD_BLOCK));
    }
}
