//! Driver de vídeo **Intel HD Graphics 615** (Kaby Lake GT2, PCI 8086:591E) do Surface Go.
//!
//! # O que é (e o que NÃO é)
//! * É lógica de registradores **pura**: fala com o hardware por um `Mmio` (leitura/escrita de 32 bits na BAR0).
//!   Os testes usam um modelo falso da GPU. **Nunca rodou na GPU real**: não tenho o aparelho, e o kernel do Fer ainda não
//!   oferece mapeamento de MMIO/PCI ao Ring 3 (só E/S por porta), então este crate ainda não é usado no boot.
//! * Faz **adoção** do modo que o firmware (UEFI/GRUB) já deixou programado no plano 1 do pipe A: lê formato, tamanho,
//!   passo (stride) e endereço da superfície; e sabe **trocar a superfície** (flip) para double buffering.
//! * **Não faz modeset** (PLLs, DDI, sequência de energia do painel eDP): trocar de resolução/ligar monitor externo/brilho
//!   do painel exigem isso e ficam para depois. Plano com tiling (X/Y) também não é suportado (só linear).
//!
//! Offsets de registradores da geração 9 (Skylake/Kaby Lake), conforme a documentação pública da Intel (PRM vol. 2c) —
//! **não conferidos em hardware**.
#![no_std]
#[cfg(test)]
extern crate std;

pub const INTEL_VENDOR: u16 = 0x8086;
/// HD Graphics 615 (Kaby Lake GT2, versão Y/Amber Lake do Pentium Gold 4415Y).
pub const HD615_DEVICE: u16 = 0x591E;

/// Registradores (deslocamento a partir de GTTMMADR = BAR0).
pub mod reg {
    pub const PIPESRC_A: u32 = 0x6001C;
    pub const PLANE_CTL_1_A: u32 = 0x70180;
    pub const PLANE_STRIDE_1_A: u32 = 0x70188;
    pub const PLANE_SURF_1_A: u32 = 0x7019C;
}
const PLANE_ENABLE: u32 = 1 << 31;
const PLANE_FORMAT_SHIFT: u32 = 24;
const PLANE_FORMAT_MASK: u32 = 0xF << PLANE_FORMAT_SHIFT;
const FORMAT_XRGB8888: u32 = 0x4;
const PLANE_TILING_MASK: u32 = 0x7 << 10;
const STRIDE_UNIT: u32 = 64; // plano linear: o stride é gravado em unidades de 64 bytes
const SURF_ADDR_MASK: u32 = 0xFFFF_F000;

/// Acesso aos registradores mapeados em memória.
pub trait Mmio {
    fn read32(&self, offset: u32) -> u32;
    fn write32(&mut self, offset: u32, value: u32);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciId { pub vendor: u16, pub device: u16 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotIntel,
    UnsupportedDevice(u16),
    PlaneDisabled,
    UnsupportedFormat(u32),
    Tiled,
    BadBar,
    Misaligned,
    OutOfAperture,
}

/// Confere que o dispositivo PCI é a GPU suportada.
pub fn identify(id: PciId) -> Result<(), Error> {
    if id.vendor != INTEL_VENDOR { return Err(Error::NotIntel); }
    if id.device != HD615_DEVICE { return Err(Error::UnsupportedDevice(id.device)); }
    Ok(())
}

/// Decodifica uma BAR de memória de 64 bits (duas palavras de configuração PCI). Devolve o endereço físico.
pub fn decode_bar64(lo: u32, hi: u32) -> Result<u64, Error> {
    let is_mem = lo & 1 == 0;
    let is_64 = (lo >> 1) & 3 == 2;
    if !is_mem || !is_64 { return Err(Error::BadBar); }
    Ok(((hi as u64) << 32) | (lo & !0xF) as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Bytes por linha.
    pub pitch: u32,
    /// Endereço da superfície no espaço gráfico (GGTT).
    pub surface: u32,
}

/// Lê o modo que o firmware deixou ativo.
pub fn probe<M: Mmio>(m: &M) -> Result<Mode, Error> {
    let ctl = m.read32(reg::PLANE_CTL_1_A);
    if ctl & PLANE_ENABLE == 0 { return Err(Error::PlaneDisabled); }
    if ctl & PLANE_TILING_MASK != 0 { return Err(Error::Tiled); }
    let fmt = (ctl & PLANE_FORMAT_MASK) >> PLANE_FORMAT_SHIFT;
    if fmt != FORMAT_XRGB8888 { return Err(Error::UnsupportedFormat(fmt)); }
    let src = m.read32(reg::PIPESRC_A);
    let (width, height) = ((src >> 16) + 1, (src & 0xFFFF) + 1);
    let pitch = (m.read32(reg::PLANE_STRIDE_1_A) & 0x7FF) * STRIDE_UNIT;
    if pitch < width * 4 { return Err(Error::PlaneDisabled); }
    Ok(Mode { width, height, pitch, surface: m.read32(reg::PLANE_SURF_1_A) & SURF_ADDR_MASK })
}

/// Aponta o plano para outra superfície (flip). `aperture` = tamanho da abertura gráfica visível.
pub fn flip<M: Mmio>(m: &mut M, mode: &Mode, surface: u32, aperture: u32) -> Result<(), Error> {
    if surface & !SURF_ADDR_MASK != 0 { return Err(Error::Misaligned); }
    let size = mode.pitch as u64 * mode.height as u64;
    if surface as u64 + size > aperture as u64 { return Err(Error::OutOfAperture); }
    // escrever PLANE_SURF "arma" a atualização no próximo vblank
    m.write32(reg::PLANE_SURF_1_A, surface);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeGpu { regs: HashMap<u32, u32>, writes: std::vec::Vec<(u32, u32)> }
    impl Mmio for FakeGpu {
        fn read32(&self, o: u32) -> u32 { *self.regs.get(&o).unwrap_or(&0) }
        fn write32(&mut self, o: u32, v: u32) { self.writes.push((o, v)); self.regs.insert(o, v); }
    }
    fn uefi_1920x1080() -> FakeGpu {
        let mut g = FakeGpu::default();
        g.regs.insert(reg::PLANE_CTL_1_A, PLANE_ENABLE | (FORMAT_XRGB8888 << PLANE_FORMAT_SHIFT));
        g.regs.insert(reg::PIPESRC_A, (1919 << 16) | 1079);
        g.regs.insert(reg::PLANE_STRIDE_1_A, 1920 * 4 / 64);
        g.regs.insert(reg::PLANE_SURF_1_A, 0x0010_0000);
        g
    }

    #[test]
    fn only_the_hd615_is_accepted() {
        assert_eq!(identify(PciId { vendor: 0x8086, device: 0x591E }), Ok(()));
        assert_eq!(identify(PciId { vendor: 0x10DE, device: 0x591E }), Err(Error::NotIntel));
        assert_eq!(identify(PciId { vendor: 0x8086, device: 0x5917 }), Err(Error::UnsupportedDevice(0x5917)));
    }

    #[test]
    fn bar0_is_decoded_as_a_64_bit_memory_bar() {
        assert_eq!(decode_bar64(0xDB00_0004, 0x0000_0001), Ok(0x1_DB00_0000));
        assert_eq!(decode_bar64(0xDB00_0000, 0), Err(Error::BadBar), "BAR de 32 bits nao serve");
        assert_eq!(decode_bar64(0x0000_E001, 0), Err(Error::BadBar), "BAR de E/S nao serve");
    }

    #[test]
    fn probe_adopts_the_mode_left_by_the_firmware() {
        let m = probe(&uefi_1920x1080()).unwrap();
        assert_eq!(m, Mode { width: 1920, height: 1080, pitch: 7680, surface: 0x0010_0000 });
    }

    #[test]
    fn probe_refuses_what_it_cannot_drive() {
        let mut g = uefi_1920x1080();
        g.regs.insert(reg::PLANE_CTL_1_A, 0);
        assert_eq!(probe(&g), Err(Error::PlaneDisabled));
        g.regs.insert(reg::PLANE_CTL_1_A, PLANE_ENABLE | (FORMAT_XRGB8888 << PLANE_FORMAT_SHIFT) | (1 << 10));
        assert_eq!(probe(&g), Err(Error::Tiled));
        g.regs.insert(reg::PLANE_CTL_1_A, PLANE_ENABLE | (0xE << PLANE_FORMAT_SHIFT));
        assert_eq!(probe(&g), Err(Error::UnsupportedFormat(0xE)));
    }

    #[test]
    fn probe_rejects_a_stride_smaller_than_one_row() {
        let mut g = uefi_1920x1080();
        g.regs.insert(reg::PLANE_STRIDE_1_A, 10);
        assert_eq!(probe(&g), Err(Error::PlaneDisabled));
    }

    #[test]
    fn flip_writes_only_the_surface_register_and_checks_alignment_and_aperture() {
        let mut g = uefi_1920x1080();
        let mode = probe(&g).unwrap();
        let ap = 256 << 20;
        flip(&mut g, &mode, 0x0080_0000, ap).unwrap();
        assert_eq!(g.writes, std::vec![(reg::PLANE_SURF_1_A, 0x0080_0000)]);
        assert_eq!(flip(&mut g, &mode, 0x0080_0010, ap), Err(Error::Misaligned));
        assert_eq!(flip(&mut g, &mode, ap - 4096, ap), Err(Error::OutOfAperture));
        assert_eq!(g.writes.len(), 1, "um flip recusado nao escreve nada");
        assert_eq!(probe(&g).unwrap().surface, 0x0080_0000);
    }
}
