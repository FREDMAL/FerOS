//! Carga do firmware pelo BMI: traducao de `ath10k/core.c` do Linux 6.12 (`ath10k_core_probe_fw` + a parte BMI de
//! `ath10k_core_start`: `ath10k_init_configure_target`, `ath10k_download_cal_data` -> `ath10k_download_and_run_otp` ->
//! `ath10k_download_board_data`, `ath10k_download_fw`, `ath10k_init_uart`).
//!
//! Escolhas em relacao ao Linux (todas mais simples, nenhuma muda o protocolo):
//!  * a imagem vai pelo fluxo LZ do BMI (`ath10k_bmi_fast_download`), que e o caminho de reserva do Linux; o caminho rapido pela
//!    janela de diagnostico (`fw_diag_ce_download`) e o PLL de download (`enable_pll_clk`) sao so otimizacao de tempo;
//!  * sem "code swap" (este firmware-6.bin nao tem a entrada 7) e sem dados de calibracao em arquivo/DT.
use crate::bmi;
use crate::fw::{self, FwError};
use crate::hw::*;
use crate::pipe::{Ce, CeError};
use alloc::{format, string::String};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Bmi(CeError),
    File(FwError),
    /// A ROM respondeu uma versao de alvo que este driver nao conhece.
    UnknownTarget(u32),
    /// O OTP devolveu erro e o firmware nao manda ignora-lo.
    Otp(u32),
}
impl From<CeError> for LoadError { fn from(e: CeError) -> Self { LoadError::Bmi(e) } }
impl From<FwError> for LoadError { fn from(e: FwError) -> Self { LoadError::File(e) } }

/// Identificacao PCI do cartao (para achar a placa no `board-2.bin`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardIds { pub sub_vendor: u16, pub sub_device: u16 }

pub const QCA6174_HW_3_0_VERSION: u32 = 0x0502_0000;
/// `ATH10K_BMI_BOARD_ID_FROM_OTP` / `_CHIP_ID_FROM_OTP` / `_BOARD_ID_STATUS_MASK`.
fn otp_board_id(result: u32) -> Option<(u32, u32)> {
    let (board, chip) = ((result & 0x7c00) >> 10, (result & 0x18000) >> 15);
    (result & 0xff == 0 && board != 0).then_some((board, chip))
}

/// Escolhe os dados de placa como o Linux: ID do OTP (se houver) -> subsistema PCI -> `board.bin` generico.
pub fn pick_board(ids: CardIds, otp: Option<(u32, u32)>) -> Result<(&'static [u8], String), FwError> {
    if let Some((board, chip)) = otp {
        let name = format!("bus=pci,bmi-chip-id={},bmi-board-id={}", chip, board);
        if let Some(d) = fw::board_data(fw::BOARD, &name)? { return Ok((d, name)); }
    }
    let name = fw::board_name(ids.sub_vendor, ids.sub_device);
    if let Some(d) = fw::board_data(fw::BOARD, &name)? { return Ok((d, name)); }
    Ok((fw::BOARD_GENERIC, "board.bin (generico)".into()))
}

/// `ath10k_init_configure_target`.
fn configure_target<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce) -> Result<(), CeError> {
    bmi::write32(h, ce, hi(HI_APP_HOST_INTEREST), HTC_PROTOCOL_VERSION)?;
    let mut opt = bmi::read32(h, ce, hi(HI_OPTION_FLAG))?;
    opt |= 1 << HI_OPTION_NUM_DEV_SHIFT;
    opt |= HI_OPTION_FW_MODE_AP << HI_OPTION_FW_MODE_SHIFT; // "FIXME: Why FW_MODE_AP ??" (e o que o Linux manda)
    opt |= 1 << HI_OPTION_MAC_ADDR_METHOD_SHIFT;
    bmi::write32(h, ce, hi(HI_OPTION_FLAG), opt)?;
    bmi::write32(h, ce, hi(HI_BE), 0)?;
    bmi::write32(h, ce, hi(HI_FW_SWAP), 0)?;
    // "Some devices have a special sanity check that verifies the PCI Device ID is written to this host interest var."
    bmi::write32(h, ce, hi(HI_HCI_UART_PWR_MGMT_PARAMS_EXT), PCI_DEVICE_ID)
}

/// Do "ROM pronta" ate "imagem carregada" (falta so o `BMI_DONE`, que quem chama manda depois de preparar o HTC).
/// Devolve os recursos do firmware.
pub fn load<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, ids: CardIds) -> Result<&'static [u8], LoadError> {
    let (image, otp, features) = fw::fw_parts(fw::FIRMWARE)?;
    let (version, kind) = bmi::target_info(h, ce)?;
    h.log(&format!("BMI respondeu: versao do alvo {:#010x}, tipo {}", version, kind));
    if version != QCA6174_HW_3_2_VERSION && version != QCA6174_HW_3_0_VERSION { return Err(LoadError::UnknownTarget(version)); }

    // `ath10k_core_get_board_id_from_otp`: roda o OTP so para perguntar o ID da placa.
    let mut otp_ids = None;
    if !otp.is_empty() {
        bmi::fast_download(h, ce, PATCH_LOAD_ADDR, otp)?;
        let r = bmi::run(h, ce, PATCH_LOAD_ADDR, bmi::PARAM_GET_EEPROM_BOARD_ID)?;
        otp_ids = otp_board_id(r);
        h.log(&format!("OTP (consulta do ID da placa): resultado {:#x} -> {:?}", r, otp_ids));
    }
    let (board, board_name) = pick_board(ids, otp_ids)?;
    h.log(&format!("dados de placa: {} ({} bytes)", board_name, board.len()));

    configure_target(h, ce)?;

    // `ath10k_download_board_data`
    let ext = bmi::read32(h, ce, hi(HI_BOARD_EXT_DATA))?;
    if ext != 0 { h.log(&format!("aviso: o alvo pede dados de placa estendidos em {:#x}; este board nao os tem (ignorado)", ext)); }
    let board_addr = bmi::read32(h, ce, hi(HI_BOARD_DATA))?;
    bmi::write_mem(h, ce, board_addr, &board[..board.len().min(BOARD_DATA_SZ)])?;
    bmi::write32(h, ce, hi(HI_BOARD_DATA_INITIALIZED), 1)?;
    h.log(&format!("dados de placa escritos em {:#x}", board_addr));

    // `ath10k_download_and_run_otp`
    if !otp.is_empty() {
        bmi::fast_download(h, ce, PATCH_LOAD_ADDR, otp)?;
        let r = bmi::run(h, ce, PATCH_LOAD_ADDR, 0)?;
        let ignore = fw::fw_feature(features, fw::FW_FEATURE_IGNORE_OTP_RESULT);
        h.log(&format!("OTP executado: resultado {:#x}{}", r, if ignore { " (este firmware manda ignorar)" } else { "" }));
        if r != 0 && !ignore { return Err(LoadError::Otp(r)); }
    }

    // `ath10k_download_fw`
    h.log(&format!("enviando a imagem do firmware ({} bytes) pelo BMI...", image.len()));
    let t0 = h.now_ms();
    bmi::fast_download(h, ce, PATCH_LOAD_ADDR, image)?;
    let dt = h.now_ms().saturating_sub(t0);
    h.log(&format!("imagem enviada em {} ms", dt));

    // `ath10k_init_uart` (sem `uart_print`): so desliga a serial do alvo.
    bmi::write32(h, ce, hi(HI_SERIAL_ENABLE), 0)?;
    Ok(features)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn otp_result_decoding_matches_bmi_h() {
        assert_eq!(otp_board_id(0), None, "sem ID no OTP");
        assert_eq!(otp_board_id(0x0400), Some((1, 0)));
        assert_eq!(otp_board_id(0x8000 | 0x0800), Some((2, 1)));
        assert_eq!(otp_board_id(0x0401), None, "status de erro nos 8 bits baixos");
    }
    #[test]
    fn board_choice_follows_linux_order() {
        let sg = CardIds { sub_vendor: 0x168c, sub_device: 0x3370 };
        let (d, n) = pick_board(sg, None).unwrap();
        assert_eq!(d.len(), 8124);
        assert!(n.contains("subsystem-device=3370"));
        let (_, n) = pick_board(sg, Some((1, 0))).unwrap();
        assert_eq!(n, "bus=pci,bmi-chip-id=0,bmi-board-id=1");
        let (_, n) = pick_board(sg, Some((31, 3))).unwrap();
        assert!(n.contains("subsystem-device=3370"), "ID do OTP sem entrada cai no subsistema PCI");
        let (d, n) = pick_board(CardIds { sub_vendor: 0xdead, sub_device: 0xbeef }, None).unwrap();
        assert!(n.contains("generico") && d.len() == 8124);
    }
}
