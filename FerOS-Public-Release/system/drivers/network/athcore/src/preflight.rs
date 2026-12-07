//! C3.40/C3.41 — preflight da arena DMA, layout CE e validacao dos descritores de controle.
//! Esta etapa e deliberadamente NAO DESTRUTIVA: valida limites/enderecos e layout em RAM,
//! sem habilitar bus-master, sem programar registradores CE e sem resetar o dispositivo.
use crate::pipe::{Ce, CeError};

pub const DMA_PAGE_SIZE: usize = 4096;
pub const DMA_PAGES: u32 = 64;
pub const DMA_BYTES: usize = DMA_PAGE_SIZE * DMA_PAGES as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreflightError {
    UnalignedPhysical,
    AddressAbove32Bit,
    TooSmall,
    Layout(CeError),
}

pub fn validate_arena(phys: u64, len: usize) -> Result<Ce, PreflightError> {
    if phys as usize % DMA_PAGE_SIZE != 0 { return Err(PreflightError::UnalignedPhysical); }
    if phys > u32::MAX as u64 || phys.checked_add(len as u64).is_none_or(|end| end > (u32::MAX as u64) + 1) {
        return Err(PreflightError::AddressAbove32Bit);
    }
    if len < DMA_BYTES { return Err(PreflightError::TooSmall); }
    Ce::layout(len).map_err(PreflightError::Layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qca6174_full_host_ce_layout_fits_64_pages() {
        let ce = validate_arena(0x1000_0000, DMA_BYTES).unwrap();
        assert!(ce.used <= DMA_BYTES);
        assert_eq!(ce.pipes.len(), 8);
        assert!(ce.pipes[0].src.is_some());
        assert!(ce.pipes[1].dst.is_some());
    }
    #[test]
    fn rejects_unaligned_and_above_4g_dma() {
        assert!(matches!(validate_arena(0x1000_0001, DMA_BYTES), Err(PreflightError::UnalignedPhysical)));
        assert!(matches!(validate_arena(0x1_0000_0000, DMA_BYTES), Err(PreflightError::AddressAbove32Bit)));
    }
    #[test]
    fn rejects_arena_too_small_for_ring_layout() {
        assert!(matches!(validate_arena(0x1000_0000, 4096), Err(PreflightError::TooSmall)));
    }
}
