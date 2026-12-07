//! C3.130: interrupção por mensagem (MSI) de um dispositivo PCI, para um processo DORMIR esperando o dispositivo em vez de
//! perguntar sem parar. Primeiro uso: a GPU (o VDBox avisa "quadro decodificado" com `MI_USER_INTERRUPT`), para o
//! media-svc parar de girar `sleep_ms(0)` enquanto espera a cerca.
//!
//! MSI não precisa de IO-APIC: o dispositivo escreve direto na APIC local (endereço 0xFEE0_0000 | id << 12), que a C3.129
//! já liga. Regras puras aqui (achar a capability, montar endereço e dado, ligar e desligar); testadas com um PCI falso.
use crate::platform::pci::PciCfg;

/// Vetor das interrupções de dispositivo (abaixo dos da APIC: timer 0xF0, acorde 0xF1, pare 0xF2, espúria 0xFF).
pub const VEC_DEVICE: u8 = 0xE0;
const CAP_MSI: u8 = 0x05;
const STATUS_CAP_LIST: u32 = 1 << 20; // bit 4 do registrador de status (dword 0x04, metade alta)

/// Acha a capability `id` na lista do dispositivo. Teto de 48 passos (lista circular em hardware quebrado).
pub fn find_cap(pci: &mut impl PciCfg, bdf: u16, id: u8) -> Option<u16> {
    if pci.cfg_read(bdf, 0x04) & STATUS_CAP_LIST == 0 { return None; }
    let mut p = (pci.cfg_read(bdf, 0x34) & 0xFC) as u16;
    for _ in 0..48 {
        if p < 0x40 { return None; }
        let d = pci.cfg_read(bdf, p);
        if d as u8 == id { return Some(p); }
        p = ((d >> 8) & 0xFC) as u16;
    }
    None
}

/// Endereço e dado da mensagem: entrega fixa, por borda, para a APIC `apic_id` (modo físico, até 255).
pub fn message(apic_id: u32, vector: u8) -> Option<(u32, u16)> {
    if apic_id > 0xFF || vector < 0x20 { return None; }
    Some((0xFEE0_0000 | (apic_id << 12), vector as u16))
}

/// Liga a MSI do dispositivo (uma mensagem só, sem máscara por vetor) e desliga o INTx. Devolve o deslocamento da
/// capability. `None` se o dispositivo não tem MSI. A mensagem é uma escrita do dispositivo na memória: sem bus-master
/// (bit 2 do comando) ela não sai; este módulo não liga o bus-master (quem dirige o dispositivo decide).
pub fn enable(pci: &mut impl PciCfg, bdf: u16, apic_id: u32, vector: u8) -> Option<u16> {
    let cap = find_cap(pci, bdf, CAP_MSI)?;
    let (addr, data) = message(apic_id, vector)?;
    let head = pci.cfg_read(bdf, cap);
    let ctl = (head >> 16) as u16;
    let wide = ctl & (1 << 7) != 0;
    // desliga antes de mexer, uma mensagem (MME = 0)
    pci.cfg_write(bdf, cap, head & !(((1u32 << 0) | (7 << 4)) << 16));
    pci.cfg_write(bdf, cap + 4, addr);
    let data_off = if wide { pci.cfg_write(bdf, cap + 8, 0); cap + 12 } else { cap + 8 };
    let old = pci.cfg_read(bdf, data_off);
    pci.cfg_write(bdf, data_off, (old & 0xFFFF_0000) | data as u32);
    // INTx desligado (bit 10 do comando) e MSI ligado
    let cmd = pci.cfg_read(bdf, 0x04);
    pci.cfg_write(bdf, 0x04, (cmd & 0xFFFF) | (1 << 10));
    let head = pci.cfg_read(bdf, cap);
    pci.cfg_write(bdf, cap, (head & !((7u32 << 4) << 16)) | (1 << 16));
    Some(cap)
}

/// Desliga a MSI (processo dono morreu ou desistiu).
pub fn disable(pci: &mut impl PciCfg, bdf: u16) {
    if let Some(cap) = find_cap(pci, bdf, CAP_MSI) {
        let head = pci.cfg_read(bdf, cap);
        pci.cfg_write(bdf, cap, head & !(1 << 16));
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    extern crate std;
    use std::collections::HashMap;

    struct Fake(HashMap<(u16, u16), u32>);
    impl PciCfg for Fake {
        fn cfg_read(&mut self, b: u16, o: u16) -> u32 { *self.0.get(&(b, o)).unwrap_or(&0) }
        fn cfg_write(&mut self, b: u16, o: u16, v: u32) {
            // status (metade alta do dword 0x04) e so leitura/RW1C no hardware: escrever 0 nao muda
            let v = if o == 0x04 { (v & 0xFFFF) | (self.cfg_read(b, o) & 0xFFFF_0000) } else { v };
            self.0.insert((b, o), v);
        }
    }
    /// HD 615 como o Linux mostra: lista 0x40 (vendor) -> 0x70 (PCIe) -> 0xAC (MSI de 32 bits) -> fim.
    fn gpu(wide: bool) -> Fake {
        let mut f = Fake(HashMap::new());
        let b = 0x10;
        f.0.insert((b, 0x04), (1 << 20) | 0x0007);
        f.0.insert((b, 0x34), 0x40);
        f.0.insert((b, 0x40), 0x70 << 8 | 0x09);
        f.0.insert((b, 0x70), 0xAC << 8 | 0x10);
        f.0.insert((b, 0xAC), ((if wide { 1u32 << 7 } else { 0 }) | (2 << 1)) << 16 | 0x00 << 8 | 0x05);
        f
    }

    #[test]
    fn finds_msi_and_programs_address_data_and_enable_bit() {
        let mut f = gpu(false);
        assert_eq!(enable(&mut f, 0x10, 0, VEC_DEVICE), Some(0xAC));
        assert_eq!(f.0[&(0x10, 0xB0)], 0xFEE0_0000, "endereco: APIC 0, modo fisico");
        assert_eq!(f.0[&(0x10, 0xB4)] & 0xFFFF, VEC_DEVICE as u32, "dado = vetor, borda, entrega fixa");
        assert_eq!(f.0[&(0x10, 0xAC)] >> 16 & 1, 1, "MSI ligado");
        assert_eq!(f.0[&(0x10, 0xAC)] >> 20 & 7, 0, "uma mensagem so");
        assert_ne!(f.0[&(0x10, 0x04)] & (1 << 10), 0, "INTx desligado");
        disable(&mut f, 0x10);
        assert_eq!(f.0[&(0x10, 0xAC)] >> 16 & 1, 0);
    }

    #[test]
    fn sixty_four_bit_capability_puts_the_data_after_the_high_address() {
        let mut f = gpu(true);
        enable(&mut f, 0x10, 3, VEC_DEVICE).unwrap();
        assert_eq!(f.0[&(0x10, 0xB0)], 0xFEE0_3000);
        assert_eq!(f.0[&(0x10, 0xB4)], 0, "endereco alto zerado");
        assert_eq!(f.0[&(0x10, 0xB8)] & 0xFFFF, VEC_DEVICE as u32);
    }

    #[test]
    fn no_capability_list_loops_or_bad_targets() {
        let mut f = gpu(false);
        f.0.insert((0x10, 0x04), 0x0007);
        assert_eq!(find_cap(&mut f, 0x10, CAP_MSI), None, "sem lista de capabilities");
        let mut l = gpu(false);
        l.0.insert((0x10, 0x70), 0x40 << 8 | 0x10); // 0x40 -> 0x70 -> 0x40 ...
        assert_eq!(find_cap(&mut l, 0x10, CAP_MSI), None, "lista circular termina");
        assert_eq!(message(256, VEC_DEVICE), None, "id de APIC acima de 255 (precisaria de x2APIC com remapeamento)");
        assert_eq!(message(0, 0x10), None, "vetor de excecao da CPU");
    }
}
