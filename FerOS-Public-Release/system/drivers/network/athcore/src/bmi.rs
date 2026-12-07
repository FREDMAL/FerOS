//! Bootloader Messaging Interface (BMI) do QCA6174: codificacao dos pacotes (`ath10k/bmi.h`) e, abaixo, o transporte
//! pelos copy engines CE0 (host->alvo) e CE1 (alvo->host), traducao de `ath10k/bmi.c` e `ath10k_pci_hif_exchange_bmi_msg`.
//! O BMI so funciona depois que a ROM do alvo sinalizou `FW_IND_INITIALIZED` e os aneis foram programados (`boot::power_up`).
use alloc::vec::Vec;
use crate::hw::Hw;
use crate::pipe::{Ce, CeError};

pub const MAX_DATA: usize = 256;
pub const MAX_LARGE_DATA: usize = 2048;
pub const CMD_DONE: u32 = 1;
pub const CMD_READ_MEMORY: u32 = 2;
pub const CMD_WRITE_MEMORY: u32 = 3;
pub const CMD_EXECUTE: u32 = 4;
pub const CMD_SET_APP_START: u32 = 5;
pub const CMD_READ_SOC_REGISTER: u32 = 6;
pub const CMD_WRITE_SOC_REGISTER: u32 = 7;
pub const CMD_GET_TARGET_INFO: u32 = 8;
pub const CMD_LZ_STREAM_START: u32 = 13;
pub const CMD_LZ_DATA: u32 = 14;
/// `BMI_PARAM_GET_EEPROM_BOARD_ID`: o OTP so devolve o ID da placa.
pub const PARAM_GET_EEPROM_BOARD_ID: u32 = 0x10;
/// `BMI_COMMUNICATION_TIMEOUT_HZ` (3 s).
pub const TIMEOUT_MS: u64 = 3000;
/// `BMI_CE_NUM_TO_TARG` / `BMI_CE_NUM_TO_HOST`.
pub const CE_TO_TARGET: usize = 0;
pub const CE_TO_HOST: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BmiError { TooLarge, Empty, Truncated }

fn put32(out: &mut Vec<u8>, v: u32) { out.extend_from_slice(&v.to_le_bytes()); }

/// BMI_GET_TARGET_INFO: apenas o ID da operacao; resposta esperada = len, version, type.
pub fn get_target_info() -> [u8; 4] { CMD_GET_TARGET_INFO.to_le_bytes() }

/// BMI_READ_MEMORY: command, target address, byte count.
pub fn read_memory(addr: u32, len: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&CMD_READ_MEMORY.to_le_bytes());
    out[4..8].copy_from_slice(&addr.to_le_bytes());
    out[8..12].copy_from_slice(&len.to_le_bytes());
    out
}

/// BMI_WRITE_MEMORY: command, target address, byte count, payload (ate 256 bytes por comando).
pub fn write_memory(addr: u32, data: &[u8]) -> Result<Vec<u8>, BmiError> {
    if data.is_empty() { return Err(BmiError::Empty); }
    if data.len() > MAX_DATA { return Err(BmiError::TooLarge); }
    let mut out = Vec::with_capacity(12 + data.len());
    put32(&mut out, CMD_WRITE_MEMORY);
    put32(&mut out, addr);
    put32(&mut out, data.len() as u32);
    out.extend_from_slice(data);
    Ok(out)
}

/// BMI_EXECUTE: command, target address, parameter; resposta = result u32.
pub fn execute(addr: u32, param: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&CMD_EXECUTE.to_le_bytes());
    out[4..8].copy_from_slice(&addr.to_le_bytes());
    out[8..12].copy_from_slice(&param.to_le_bytes());
    out
}

/// BMI_READ_SOC_REGISTER: command, address; resposta = value u32.
pub fn read_soc_register(addr: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&CMD_READ_SOC_REGISTER.to_le_bytes());
    out[4..8].copy_from_slice(&addr.to_le_bytes());
    out
}

/// BMI_WRITE_SOC_REGISTER: command, address, value.
pub fn write_soc_register(addr: u32, value: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&CMD_WRITE_SOC_REGISTER.to_le_bytes());
    out[4..8].copy_from_slice(&addr.to_le_bytes());
    out[8..12].copy_from_slice(&value.to_le_bytes());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetInfo { pub byte_count: u32, pub version: u32, pub target_type: u32 }

/// Valida a resposta BMI_GET_TARGET_INFO (12 bytes little-endian).
pub fn parse_target_info(data: &[u8]) -> Result<TargetInfo, BmiError> {
    if data.len() < 12 { return Err(BmiError::Truncated); }
    let word = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    Ok(TargetInfo { byte_count: word(0), version: word(4), target_type: word(8) })
}

// ───────────── transporte (CE0/CE1) ─────────────

/// Uma troca BMI (`ath10k_pci_hif_exchange_bmi_msg`): se ha resposta, poe UM buffer de recepcao no CE1 antes de enviar; envia o
/// pedido pelo CE0 com transfer_id -1 e espera o envio (e a resposta) por ate 3 s. Devolve os bytes da resposta.
pub fn exchange<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, req: &[u8], resp_len: usize) -> Result<Vec<u8>, CeError> {
    if resp_len > 0 { ce.post_rx(h, CE_TO_HOST)?; }
    ce.send(h, CE_TO_TARGET, req, 0xFFFF_FFFF)?;
    let t0 = h.now_ms();
    let (mut sent, mut resp) = (false, if resp_len == 0 { Some(Vec::new()) } else { None });
    loop {
        if !sent { sent = ce.completed_send(h, CE_TO_TARGET)?; }
        if resp.is_none() {
            if let Some((n, addr)) = ce.completed_recv(h, CE_TO_HOST)? {
                let off = ce.arena_off(h.dma_phys(), addr).ok_or(CeError::Mismatch)?;
                let mut v = alloc::vec![0u8; (n as usize).min(resp_len)];
                h.dma_read(off, &mut v);
                resp = Some(v);
            }
        }
        if sent { if let Some(r) = resp.take() { return Ok(r); } }
        if h.now_ms().saturating_sub(t0) > TIMEOUT_MS { return Err(CeError::Timeout); }
        h.sleep_ms(0);
    }
}

/// `ath10k_bmi_get_target_info` (PCI): resposta `{byte_count, version, type}`. Devolve `(version, type)`.
pub fn target_info<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce) -> Result<(u32, u32), CeError> {
    let r = exchange(h, ce, &get_target_info(), 12)?;
    let t = parse_target_info(&r).map_err(|_| CeError::Mismatch)?;
    Ok((t.version, t.target_type))
}

/// `ath10k_bmi_read_memory`: blocos de ate 256 bytes.
pub fn read_mem<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, mut addr: u32, out: &mut [u8]) -> Result<(), CeError> {
    let mut done = 0;
    while done < out.len() {
        let n = (out.len() - done).min(MAX_DATA);
        let r = exchange(h, ce, &read_memory(addr, n as u32), n)?;
        if r.len() != n { return Err(CeError::Mismatch); }
        out[done..done + n].copy_from_slice(&r);
        done += n;
        addr = addr.wrapping_add(n as u32);
    }
    Ok(())
}

/// `ath10k_bmi_write_memory`: blocos de ate 256-12 bytes, cada um completado com zeros ate multiplo de 4.
pub fn write_mem<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, mut addr: u32, data: &[u8]) -> Result<(), CeError> {
    let mut done = 0;
    while done < data.len() {
        let n = (data.len() - done).min(MAX_DATA - 12);
        let mut chunk = data[done..done + n].to_vec();
        while chunk.len() % 4 != 0 { chunk.push(0); }
        exchange(h, ce, &write_memory(addr, &chunk).map_err(|_| CeError::TooBig)?, 0)?;
        done += n;
        addr = addr.wrapping_add(n as u32);
    }
    Ok(())
}

pub fn read32<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, addr: u32) -> Result<u32, CeError> {
    let mut b = [0u8; 4];
    read_mem(h, ce, addr, &mut b)?;
    Ok(u32::from_le_bytes(b))
}
pub fn write32<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, addr: u32, v: u32) -> Result<(), CeError> { write_mem(h, ce, addr, &v.to_le_bytes()) }

/// `ath10k_bmi_execute`: roda o codigo em `addr` com `param` e devolve o resultado.
pub fn run<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, addr: u32, param: u32) -> Result<u32, CeError> {
    let r = exchange(h, ce, &execute(addr, param), 4)?;
    if r.len() < 4 { return Err(CeError::Mismatch); }
    Ok(u32::from_le_bytes([r[0], r[1], r[2], r[3]]))
}

/// `BMI_LZ_STREAM_START`.
pub fn lz_stream_start<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, addr: u32) -> Result<(), CeError> {
    let mut c = [0u8; 8];
    c[..4].copy_from_slice(&CMD_LZ_STREAM_START.to_le_bytes());
    c[4..].copy_from_slice(&addr.to_le_bytes());
    exchange(h, ce, &c, 0).map(|_| ())
}

/// Pacote `BMI_LZ_DATA` (id, tamanho, dados).
pub fn lz_data_packet(data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + data.len());
    put32(&mut v, CMD_LZ_DATA);
    put32(&mut v, data.len() as u32);
    v.extend_from_slice(data);
    v
}

/// `ath10k_bmi_lz_data`: blocos de 256-8 bytes (multiplos de 4).
fn lz_data<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, data: &[u8]) -> Result<(), CeError> {
    for chunk in data.chunks(MAX_DATA - 8) { exchange(h, ce, &lz_data_packet(chunk), 0)?; }
    Ok(())
}

/// `ath10k_bmi_fast_download`: abre o fluxo LZ em `addr`, manda os bytes (o ultimo pedaco de 1..3 bytes vai completado com
/// zeros) e abre um fluxo falso em 0 para "esvaziar os caches do alvo".
pub fn fast_download<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, addr: u32, data: &[u8]) -> Result<(), CeError> {
    let head = data.len() & !3;
    lz_stream_start(h, ce, addr)?;
    lz_data(h, ce, &data[..head])?;
    if head < data.len() {
        let mut t = [0u8; 4];
        t[..data.len() - head].copy_from_slice(&data[head..]);
        lz_data(h, ce, &t)?;
    }
    lz_stream_start(h, ce, 0)
}

/// `ath10k_bmi_done`: a ROM sai do modo BMI e salta para o firmware carregado.
pub fn done<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce) -> Result<(), CeError> { exchange(h, ce, &CMD_DONE.to_le_bytes(), 0).map(|_| ()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lz_packets_are_bounded_to_the_ce0_slot() {
        let p = lz_data_packet(&[1, 2, 3, 4]);
        assert_eq!(p, [14, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4]);
        assert_eq!(lz_data_packet(&[0; MAX_DATA - 8]).len(), MAX_DATA, "cabe exatamente na vaga de 256 bytes do CE0");
    }
    #[test]
    fn bmi_command_ids_match_linux_bmi_h() {
        assert_eq!((CMD_DONE, CMD_READ_MEMORY, CMD_WRITE_MEMORY, CMD_EXECUTE, CMD_SET_APP_START,
            CMD_READ_SOC_REGISTER, CMD_WRITE_SOC_REGISTER, CMD_GET_TARGET_INFO), (1,2,3,4,5,6,7,8));
    }
    #[test]
    fn get_target_info_is_exact_little_endian_command() { assert_eq!(get_target_info(), [8,0,0,0]); }
    #[test]
    fn read_memory_encodes_address_and_length() { assert_eq!(read_memory(0x12345678, 0x100), [2,0,0,0,0x78,0x56,0x34,0x12,0,1,0,0]); }
    #[test]
    fn write_memory_is_bounded_and_little_endian() {
        let p = write_memory(0x1234, &[0xaa,0xbb]).unwrap();
        assert_eq!(&p[..12], &[3,0,0,0,0x34,0x12,0,0,2,0,0,0]);
        assert_eq!(&p[12..], &[0xaa,0xbb]);
        assert_eq!(write_memory(0, &[]), Err(BmiError::Empty));
        assert_eq!(write_memory(0, &[0; MAX_DATA + 1]), Err(BmiError::TooLarge));
    }
    #[test]
    fn target_info_parser_checks_length_and_decodes_words() {
        let p = [12,0,0,0,0x00,0x00,0x03,0x05,0x02,0,0,0];
        assert_eq!(parse_target_info(&p), Ok(TargetInfo { byte_count: 12, version: 0x05030000, target_type: 2 }));
        assert_eq!(parse_target_info(&p[..11]), Err(BmiError::Truncated));
    }
}
