//! C3.171 — base segura do driver Intel HD Graphics 615 (Gen9.5/Kaby Lake).
//!
//! Esta etapa identifica o dispositivo pelo PCI e valida EDID recebido por etapas futuras.
//! Nao programa DPLL, transcoder, pipe, plane, AUX, GMBUS ou backlight. O framebuffer
//! selecionado pelo firmware permanece sendo a unica saida ativa.
//!
//! C3.173: o kernel tambem valida as BARs (so leitura). O driver de exibicao em si (AUX/eDP, EDID, treinamento do
//! enlace, modeset, sequencia do painel) roda em Ring 3, no `gpucore` usado pela GUI, sobre a BAR0 que o kernel mapeia.

pub const INTEL_VENDOR: u16 = 0x8086;
pub const HD615_DEVICE: u16 = 0x591E;
pub const EDID_BLOCK: usize = 128;

/// Resultado da validacao das BARs da GPU (registradores PCI lidos, nada escrito).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarCheck {
    /// BAR0 (GTTMMADR): registradores + GGTT; memoria, 64 bits, alinhada a 16 MiB.
    pub gttmmadr: Option<u64>,
    /// BAR2 (GMADR): abertura grafica; memoria prefetchable.
    pub gmadr: Option<u64>,
    /// BAR4 (IOBAR).
    pub iobar: Option<u32>,
    pub mem_decode: bool,
    pub ok: bool,
}

fn mem_bar(lo: u32, hi: u32) -> Option<(u64, bool)> {
    if lo == 0xFFFF_FFFF || lo & 1 != 0 { return None; }
    let is64 = match (lo >> 1) & 3 { 0 => false, 2 => true, _ => return None };
    let a = if is64 { (hi as u64) << 32 } else { 0 } | (lo & !0xF) as u64;
    if a == 0 { None } else { Some((a, lo & 8 != 0)) }
}

/// Valida BAR0..BAR5 e o COMMAND da HD 615 (somente leitura; nao mede tamanho, nao liga decodificacao).
pub fn check_bars(bars: [u32; 6], command: u16) -> BarCheck {
    let gtt = mem_bar(bars[0], bars[1]).filter(|(a, _)| a & 0xFF_FFFF == 0).map(|(a, _)| a);
    let gm = mem_bar(bars[2], bars[3]).map(|(a, _)| a);
    let io = if bars[4] != 0xFFFF_FFFF && bars[4] & 1 == 1 { Some(bars[4] & !3) } else { None };
    let mem_decode = command & 2 != 0;
    BarCheck { gttmmadr: gtt, gmadr: gm, iobar: io, mem_decode, ok: gtt.is_some() && mem_decode }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdidMode {
    pub width: u16,
    pub height: u16,
    pub pixel_clock_khz: u32,
    pub refresh_millihz: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdidError { Length, Header, Checksum, NoDetailedTiming, InvalidTiming }

/// Valida o primeiro bloco EDID e extrai o primeiro Detailed Timing Descriptor.
/// Nao presume que a resolucao seja 1800x1200: os bytes lidos precisam vir do painel.
pub fn parse_base_edid(data: &[u8]) -> Result<EdidMode, EdidError> {
    if data.len() < EDID_BLOCK { return Err(EdidError::Length); }
    if data[..8] != [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00] { return Err(EdidError::Header); }
    if data[..EDID_BLOCK].iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 { return Err(EdidError::Checksum); }
    for off in [54usize, 72, 90, 108] {
        let d = &data[off..off + 18];
        let clock = u16::from_le_bytes([d[0], d[1]]) as u32 * 10;
        if clock == 0 { continue; }
        let width = d[2] as u16 | (((d[4] & 0xF0) as u16) << 4);
        let hblank = d[3] as u16 | (((d[4] & 0x0F) as u16) << 8);
        let height = d[5] as u16 | (((d[7] & 0xF0) as u16) << 4);
        let vblank = d[6] as u16 | (((d[7] & 0x0F) as u16) << 8);
        let total = (width as u32 + hblank as u32).saturating_mul(height as u32 + vblank as u32);
        if width == 0 || height == 0 || total == 0 { return Err(EdidError::InvalidTiming); }
        return Ok(EdidMode { width, height, pixel_clock_khz: clock, refresh_millihz: ((clock as u64 * 1_000_000) / total as u64) as u32 });
    }
    Err(EdidError::NoDetailedTiming)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test]
    fn edid_rejeita_tamanho_invalido() { assert_eq!(parse_base_edid(&[0; 127]), Err(EdidError::Length)); }
    #[test]
    fn edid_rejeita_cabecalho_invalido() { let b=[0u8;128]; assert_eq!(parse_base_edid(&b), Err(EdidError::Header)); }
    #[test]
    fn bars_validadas_sem_escrita() {
        let c = check_bars([0xDE00_0004, 0, 0xC000_000C, 0, 0xF001, 0], 7);
        assert_eq!((c.gttmmadr, c.gmadr, c.iobar, c.ok), (Some(0xDE00_0000), Some(0xC000_0000), Some(0xF000), true));
        assert!(!check_bars([0xDE00_0004, 0, 0, 0, 0, 0], 4).ok, "sem decodificacao de memoria");
        assert!(!check_bars([0xDE80_0004, 0, 0, 0, 0, 0], 7).ok, "BAR0 desalinhada");
        assert!(!check_bars([0xE001, 0, 0, 0, 0, 0], 7).ok, "BAR0 de E/S");
        assert_eq!(check_bars([0x1000_0004, 0x1, 0, 0, 0, 0], 7).gttmmadr, Some(0x1_1000_0000), "parte alta de 64 bits");
    }
    #[test]
    fn edid_rejeita_checksum_invalido() { let mut b=[0u8;128]; b[..8].copy_from_slice(&[0,255,255,255,255,255,255,0]); assert_eq!(parse_base_edid(&b), Err(EdidError::Checksum)); }
}
