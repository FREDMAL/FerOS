//! Contêineres de firmware do ath10k (somente leitura; nada é enviado ao chip).
use alloc::{format, string::{String, ToString}, vec::Vec};
use crate::sha256_hex;

pub static FIRMWARE: &[u8] = include_bytes!("../firmware/firmware-6.bin");
pub static BOARD: &[u8] = include_bytes!("../firmware/board-2.bin");
/// Dados de calibracao genericos (reserva; 8124 bytes, o mesmo tamanho de uma placa do board-2.bin).
pub static BOARD_GENERIC: &[u8] = include_bytes!("../firmware/board.bin");
pub const BOARD_GENERIC_SHA256: &str = "1a8d225818b46986fc4f615594fbe448fa820618590d6902c8f844bb37cda667";
pub const FIRMWARE_SHA256: &str = "04d3bad5efa3f9fbe3ba53fd3e25fa9b0585ed227eea8111303b4e08861f979d";
pub const BOARD_SHA256: &str = "66e83dde1c9af535df1fcd17c72971a96a263357300e921b358d35a353227d60";
const FW_MAGIC: &[u8] = b"QCA-ATH10K";
const BOARD_MAGIC: &[u8] = b"QCA-ATH10K-BOARD";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwError { BadMagic, Truncated }

fn align4(n: usize) -> usize { (n + 3) & !3 }
fn u32_at(d: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) }

/// Lista as entradas `(id, dados)` depois da magia.
pub fn entries<'a>(data: &'a [u8], magic: &[u8]) -> Result<Vec<(u32, &'a [u8])>, FwError> {
    if !data.starts_with(magic) || data.get(magic.len()) != Some(&0) { return Err(FwError::BadMagic); }
    let mut off = align4(magic.len() + 1);
    let mut out = Vec::new();
    while off < data.len() {
        let (Some(id), Some(len)) = (u32_at(data, off), u32_at(data, off + 4)) else { return Err(FwError::Truncated) };
        let body = data.get(off + 8..off + 8 + len as usize).ok_or(FwError::Truncated)?;
        out.push((id, body));
        off += 8 + align4(len as usize);
    }
    Ok(out)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct FwInfo { pub version: String, pub timestamp: u32, pub features: Vec<u8>, pub image_len: usize, pub otp_len: usize, pub wmi_op: u32, pub htt_op: u32 }

pub fn fw_info(data: &[u8]) -> Result<FwInfo, FwError> {
    let mut i = FwInfo::default();
    for (id, b) in entries(data, FW_MAGIC)? {
        match id {
            0 => i.version = String::from_utf8_lossy(b).trim_end_matches('\0').to_string(),
            1 => i.timestamp = u32_at(b, 0).unwrap_or(0),
            2 => i.features = b.to_vec(),
            3 => i.image_len = b.len(),
            4 => i.otp_len = b.len(),
            5 => i.wmi_op = u32_at(b, 0).unwrap_or(0),
            6 => i.htt_op = u32_at(b, 0).unwrap_or(0),
            _ => {}
        }
    }
    Ok(i)
}

/// `ATH10K_FW_FEATURE_IGNORE_OTP_RESULT` (core.h).
pub const FW_FEATURE_IGNORE_OTP_RESULT: u32 = 7;
/// `ATH10K_FW_FEATURE_MFP_SUPPORT`.
pub const FW_FEATURE_MFP_SUPPORT: u32 = 12;

/// Um bit do mapa de recursos (entrada 2 do `firmware-N.bin`).
pub fn fw_feature(features: &[u8], bit: u32) -> bool { features.get((bit / 8) as usize).is_some_and(|b| b & (1 << (bit % 8)) != 0) }

/// `(imagem, OTP, recursos)` do `firmware-N.bin` (entradas 3, 4 e 2).
pub fn fw_parts(data: &[u8]) -> Result<(&[u8], &[u8], &[u8]), FwError> {
    let (mut image, mut otp, mut features): (&[u8], &[u8], &[u8]) = (&[], &[], &[]);
    for (id, b) in entries(data, FW_MAGIC)? {
        match id { 2 => features = b, 3 => image = b, 4 => otp = b, _ => {} }
    }
    if image.is_empty() { return Err(FwError::Truncated); }
    Ok((image, otp, features))
}

/// Dados de calibracao da placa chamada `name` no `board-2.bin` (sub-entrada 1 do pacote cujo nome bate).
pub fn board_data<'a>(data: &'a [u8], name: &str) -> Result<Option<&'a [u8]>, FwError> {
    for (id, pack) in entries_raw(data)? {
        if id != 0 { continue; }
        let (mut found, mut body, mut o) = (false, None, 0);
        while o + 8 <= pack.len() {
            let (sid, sl) = (u32_at(pack, o).unwrap(), u32_at(pack, o + 4).unwrap() as usize);
            let sd = pack.get(o + 8..o + 8 + sl).ok_or(FwError::Truncated)?;
            if sid == 0 && sd == name.as_bytes() { found = true; } else if sid == 1 { body = Some(sd); }
            o += 8 + align4(sl);
        }
        if found { return Ok(body); }
    }
    Ok(None)
}

/// `(nome, tamanho dos dados)` de cada placa do `board-2.bin`.
pub fn boards(data: &[u8]) -> Result<Vec<(String, usize)>, FwError> {
    let mut out = Vec::new();
    for (id, pack) in entries_raw(data)? {
        if id != 0 { continue; }
        let (mut name, mut len, mut o) = (None, 0, 0);
        while o + 8 <= pack.len() {
            let (sid, sl) = (u32_at(pack, o).unwrap(), u32_at(pack, o + 4).unwrap() as usize);
            let sd = pack.get(o + 8..o + 8 + sl).ok_or(FwError::Truncated)?;
            if sid == 0 { name = Some(String::from_utf8_lossy(sd).to_string()); } else if sid == 1 { len = sl; }
            o += 8 + align4(sl);
        }
        if let Some(n) = name { out.push((n, len)); }
    }
    Ok(out)
}
fn entries_raw(data: &[u8]) -> Result<Vec<(u32, &[u8])>, FwError> { entries(data, BOARD_MAGIC) }

/// Nome que o ath10k procura para este cartão.
pub fn board_name(sub_vendor: u16, sub_device: u16) -> String {
    format!("bus=pci,vendor={:04x},device={:04x},subsystem-vendor={:04x},subsystem-device={:04x}", crate::VENDOR, crate::DEVICE, sub_vendor, sub_device)
}

/// O `board-2.bin` tem uma placa para este subsistema? Devolve o tamanho dos dados da placa.
pub fn find_board(data: &[u8], sub_vendor: u16, sub_device: u16) -> Result<Option<usize>, FwError> {
    let want = board_name(sub_vendor, sub_device);
    Ok(boards(data)?.into_iter().find(|(n, _)| *n == want).map(|(_, l)| l))
}

/// Confere os dois arquivos embutidos (hash) — usado pelo diagnóstico.
pub fn embedded_ok() -> bool { sha256_hex(FIRMWARE) == FIRMWARE_SHA256 && sha256_hex(BOARD) == BOARD_SHA256 && sha256_hex(BOARD_GENERIC) == BOARD_GENERIC_SHA256 }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_firmware_6_container() {
        let i = fw_info(FIRMWARE).unwrap();
        assert!(i.version.starts_with("WLAN.RM.4.4.1-00309"), "{}", i.version);
        assert_eq!(i.image_len, 681_821);
        assert_eq!(i.otp_len, 24_429);
        assert_eq!((i.wmi_op, i.htt_op), (4, 3));
        assert_eq!(i.features, [0xC0, 0x10]);
        assert_ne!(i.timestamp, 0);
    }
    #[test]
    fn real_board_2_container_has_90_boards_including_the_surface_go_card() {
        let b = boards(BOARD).unwrap();
        assert_eq!(b.len(), 90);
        assert!(b.iter().all(|(_, l)| *l == 8124));
        assert_eq!(b.iter().filter(|(n, _)| n.starts_with("bus=pci,vendor=168c,device=003e")).count(), 77);
        assert_eq!(b.iter().filter(|(n, _)| n.starts_with("bus=sdio")).count(), 12);
        assert!(b.iter().any(|(n, _)| n == "bus=pci,bmi-chip-id=0,bmi-board-id=1"), "placa generica por id do BMI");
        // o cartao do Surface Go 1 (subsistema 168c:3370), confirmado no aparelho
        assert_eq!(find_board(BOARD, 0x168c, 0x3370).unwrap(), Some(8124));
        assert_eq!(find_board(BOARD, 0x168c, 0xFFFF).unwrap(), None);
        assert_eq!(BOARD_GENERIC.len(), 8124);
    }
    #[test]
    fn embedded_files_match_their_hashes() { assert!(embedded_ok()); }
    #[test]
    fn rejects_bad_or_cut_files() {
        assert_eq!(fw_info(b"nada").err(), Some(FwError::BadMagic));
        assert_eq!(fw_info(&FIRMWARE[..100]).err(), Some(FwError::Truncated));
        assert_eq!(boards(&FIRMWARE[..64]).err(), Some(FwError::BadMagic));
        assert_eq!(boards(&BOARD[..1000]).err(), Some(FwError::Truncated));
    }
    #[test]
    fn parts_features_and_board_lookup() {
        let (image, otp, feat) = fw_parts(FIRMWARE).unwrap();
        assert_eq!((image.len(), otp.len()), (681_821, 24_429));
        assert!(fw_feature(feat, FW_FEATURE_IGNORE_OTP_RESULT), "0xC0 tem o bit 7");
        assert!(fw_feature(feat, FW_FEATURE_MFP_SUPPORT), "0x10 no 2o byte = bit 12");
        assert!(!fw_feature(feat, 2), "sem HAS_WMI_MGMT_TX: o gerenciamento vai pelo HTT");
        let d = board_data(BOARD, &board_name(0x168c, 0x3370)).unwrap().unwrap();
        assert_eq!(d.len(), 8124);
        assert_eq!(board_data(BOARD, "nao existe").unwrap(), None);
    }
    #[test]
    fn board_name_format() {
        assert_eq!(board_name(0x1414, 0x2), "bus=pci,vendor=168c,device=003e,subsystem-vendor=1414,subsystem-device=0002");
    }
}
