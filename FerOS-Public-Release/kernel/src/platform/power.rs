//! **Desligar e reiniciar pela ACPI** (C3.125). Parte pura (testada no host); quem escreve nas portas é `arch`.
//!
//! Antes, "desligar" só escrevia nas portas de EMULADORES (QEMU/Bochs/VirtualBox) e, no Surface Go, apenas parava a CPU com
//! a tela acesa; "reiniciar" dependia do pulso do 8042 (que o Surface Go não tem de verdade) e de um triple fault.
//!
//! Agora:
//! - **Reiniciar**: `RESET_REG` da FADT (o jeito que o firmware declara), depois o registrador 0xCF9 do PCH Intel
//!   (reset forte), depois o 8042 e, por último, o triple fault.
//! - **Desligar**: estado S5 da ACPI. O tipo de sono (`SLP_TYPa/b`) vem do `\_S5_` (avaliado pelo motor AML da GUI, que
//!   também roda o `\_PTS(5)`; ou achado pelo kernel na DSDT). Escreve `SLP_TYP | SLP_EN` em `PM1a/b_CNT` ou, em
//!   plataformas "hardware-reduced", no `SLEEP_CONTROL_REG`. Liga o modo ACPI (`SCI_EN`) antes, se preciso.
use core::sync::atomic::{AtomicU16, Ordering};

/// Generic Address Structure (ACPI): onde fica um registrador.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gas { pub space: u8, pub bit_width: u8, pub bit_offset: u8, pub access: u8, pub addr: u64 }
pub const SPACE_MEM: u8 = 0;
pub const SPACE_IO: u8 = 1;
pub const SPACE_PCI: u8 = 2;

/// Registradores de energia da FADT.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerRegs {
    pub revision: u8,
    pub flags: u32,
    pub smi_cmd: u32,
    pub acpi_en: u8,
    pub pm1a_cnt: u32,
    pub pm1b_cnt: u32,
    /// `RESET_REG` + `RESET_VALUE`, se a FADT diz que existe (`RESET_REG_SUP`).
    pub reset: Option<(Gas, u8)>,
    /// `SLEEP_CONTROL_REG` (ACPI 5+, plataformas hardware-reduced).
    pub sleep_ctrl: Option<Gas>,
}

pub const FLAG_RESET_REG_SUP: u32 = 1 << 10;
pub const FLAG_HW_REDUCED: u32 = 1 << 20;

impl PowerRegs {
    pub fn hw_reduced(&self) -> bool { self.flags & FLAG_HW_REDUCED != 0 }
}

fn gas_at(f: &[u8], o: usize) -> Option<Gas> {
    let b = f.get(o..o + 12)?;
    let g = Gas { space: b[0], bit_width: b[1], bit_offset: b[2], access: b[3], addr: u64::from_le_bytes([b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11]]) };
    (g.addr != 0).then_some(g)
}

/// Lê os campos de energia da FADT (offsets da especificação ACPI). `None` se não for uma FADT.
pub fn parse_fadt_power(f: &[u8]) -> Option<PowerRegs> {
    if f.len() < 116 || &f[..4] != b"FACP" { return None; }
    let len = (u32::from_le_bytes([f[4], f[5], f[6], f[7]]) as usize).min(f.len());
    let f = &f[..len];
    let d = |o: usize| f.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let flags = d(112);
    let reset = if flags & FLAG_RESET_REG_SUP != 0 && len > 128 { gas_at(f, 116).map(|g| (g, f[128])) } else { None };
    let sleep_ctrl = if len >= 256 { gas_at(f, 244) } else { None };
    Some(PowerRegs { revision: f[8], flags, smi_cmd: d(48), acpi_en: f[52], pm1a_cnt: d(64), pm1b_cnt: d(68), reset, sleep_ctrl })
}

/// C27.4: o timer de energia do ACPI (3,579545 MHz) pela FADT: `(porta, máscara do contador)`. É um relógio de referência
/// que não depende de interrupção nenhuma. `None` numa plataforma "hardware-reduced" ou sem ele.
pub fn parse_pm_timer(f: &[u8]) -> Option<(u16, u32)> {
    if f.len() < 116 || &f[..4] != b"FACP" { return None; }
    let d = |o: usize| f.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let flags = d(112);
    if flags & (1 << 20) != 0 || f[91] != 4 { return None; }
    let mask = if flags & (1 << 8) != 0 { u32::MAX } else { 0x00FF_FFFF };
    let mut port = d(76);
    if port == 0 && f.len() >= 220 && f[208] == 1 { port = d(212); } // X_PM_TMR_BLK no espaço de E/S
    (port != 0 && port <= 0xFFFC).then_some((port as u16, mask))
}

/// Lê um inteiro de dado AML pequeno (o que aparece nos pacotes `\_S5_`): ZeroOp, OneOp, BytePrefix, WordPrefix.
fn aml_small_int(b: &[u8]) -> Option<(u8, usize)> {
    match *b.first()? {
        0x00 => Some((0, 1)),
        0x01 => Some((1, 1)),
        0x0A => Some((*b.get(1)?, 2)),
        0x0B => Some((*b.get(1)?, 3)),
        _ => None,
    }
}

/// Acha `Name(_S5_, Package(){ a, b, ... })` nos bytes de uma DSDT/SSDT e devolve (`SLP_TYPa`, `SLP_TYPb`).
/// Busca simples por padrão (o kernel não interpreta AML): serve ao caso comum; o motor AML da GUI avalia de verdade.
pub fn find_s5(aml: &[u8]) -> Option<(u8, u8)> {
    let mut i = 0;
    while i + 4 <= aml.len() {
        if &aml[i..i + 4] == b"_S5_" {
            // precisa vir depois de NameOp (0x08), direto ou com '\' antes do nome
            let named = (i >= 1 && aml[i - 1] == 0x08) || (i >= 2 && aml[i - 1] == b'\\' && aml[i - 2] == 0x08);
            let mut p = i + 4;
            if named && aml.get(p) == Some(&0x12) {
                p += 1;
                // PkgLength: os 2 bits altos do 1o byte dizem quantos bytes seguem
                let lead = *aml.get(p)?;
                p += 1 + (lead >> 6) as usize;
                p += 1; // NumElements
                let (a, n) = aml_small_int(aml.get(p..)?)?;
                p += n;
                let b = aml_small_int(aml.get(p..)?).map_or(0, |x| x.0);
                return Some((a & 7, b & 7));
            }
        }
        i += 1;
    }
    None
}

/// `PM1x_CNT` com o pedido de sono: troca `SLP_TYP` (bits 12:10) e liga `SLP_EN` (bit 13), preservando o resto (SCI_EN etc.).
pub const fn pm1_sleep_value(cur: u16, typ: u8) -> u16 { (cur & !(0x7 << 10)) | (((typ & 7) as u16) << 10) | (1 << 13) }
/// `SLEEP_CONTROL_REG` (hardware-reduced): `SLP_TYP` nos bits 4:2 e `SLP_EN` no bit 5.
pub const fn sleep_ctrl_value(typ: u8) -> u8 { ((typ & 7) << 2) | (1 << 5) }
/// Endereço CF8 de um GAS no espaço de configuração PCI (barramento 0): dispositivo 47:32, função 31:16, offset 15:0.
pub const fn pci_cf8(addr: u64) -> u32 {
    let (dev, func, off) = (((addr >> 32) & 0x1F) as u32, ((addr >> 16) & 0x7) as u32, (addr & 0xFC) as u32);
    0x8000_0000 | (dev << 11) | (func << 8) | off
}

/// Tipo de sono S5 avisado pela GUI (motor AML: `\_S5_` avaliado de verdade, `\_PTS(5)` já chamado).
/// Bit 15 = válido; bits 2:0 = `SLP_TYPa`; bits 6:4 = `SLP_TYPb`.
pub static S5_HINT: AtomicU16 = AtomicU16::new(0);
/// Tipo achado pelo kernel na DSDT no boot (mesmo formato).
pub static S5_DSDT: AtomicU16 = AtomicU16::new(0);
pub const fn encode_s5(a: u8, b: u8) -> u16 { 0x8000 | (a & 7) as u16 | (((b & 7) as u16) << 4) }
pub const fn decode_s5(v: u16) -> Option<(u8, u8)> { if v & 0x8000 != 0 { Some(((v & 7) as u8, ((v >> 4) & 7) as u8)) } else { None } }
/// O que usar para desligar: o aviso da GUI (AML de verdade) e, sem ele, o achado na DSDT.
pub fn s5_choice() -> Option<(u8, u8)> {
    decode_s5(S5_HINT.load(Ordering::Relaxed)).or_else(|| decode_s5(S5_DSDT.load(Ordering::Relaxed)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn c27_4_timer_do_acpi_pela_fadt() {
        let mut f = [0u8; 276];
        f[..4].copy_from_slice(b"FACP");
        f[91] = 4;
        f[76..80].copy_from_slice(&0x1808u32.to_le_bytes());
        assert_eq!(super::parse_pm_timer(&f), Some((0x1808, 0x00FF_FFFF)));
        f[113] = 1; // TMR_VAL_EXT
        assert_eq!(super::parse_pm_timer(&f), Some((0x1808, u32::MAX)));
        f[76..80].fill(0);
        f[208] = 1;
        f[212..216].copy_from_slice(&0x608u32.to_le_bytes());
        assert_eq!(super::parse_pm_timer(&f), Some((0x608, u32::MAX)), "so o bloco estendido");
        f[114] = 1 << 4; // hardware-reduced
        assert_eq!(super::parse_pm_timer(&f), None);
        assert_eq!(super::parse_pm_timer(&f[..50]), None);
    }
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    fn fadt(len: usize, flags: u32) -> std::vec::Vec<u8> {
        let mut f = std::vec![0u8; len];
        f[..4].copy_from_slice(b"FACP");
        f[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        f[8] = 6;
        f[48..52].copy_from_slice(&0xB2u32.to_le_bytes());
        f[52] = 0xA0;
        f[64..68].copy_from_slice(&0x1804u32.to_le_bytes());
        f[112..116].copy_from_slice(&flags.to_le_bytes());
        // RESET_REG: E/S 0xCF9, valor 0x06 (o que os PCs Intel declaram)
        if len > 128 { f[116] = SPACE_IO; f[117] = 8; f[120..128].copy_from_slice(&0xCF9u64.to_le_bytes()); f[128] = 0x06; }
        f
    }

    #[test]
    fn reads_reset_register_pm1_and_hw_reduced_sleep_control() {
        let p = parse_fadt_power(&fadt(276, FLAG_RESET_REG_SUP)).unwrap();
        assert_eq!((p.pm1a_cnt, p.pm1b_cnt, p.smi_cmd, p.acpi_en), (0x1804, 0, 0xB2, 0xA0));
        assert_eq!(p.reset, Some((Gas { space: SPACE_IO, bit_width: 8, bit_offset: 0, access: 0, addr: 0xCF9 }, 0x06)));
        assert!(!p.hw_reduced() && p.sleep_ctrl.is_none());
        // sem RESET_REG_SUP o registrador e ignorado
        assert_eq!(parse_fadt_power(&fadt(276, 0)).unwrap().reset, None);
        // hardware-reduced com SLEEP_CONTROL_REG
        let mut f = fadt(276, FLAG_RESET_REG_SUP | FLAG_HW_REDUCED);
        f[244] = SPACE_IO; f[245] = 8; f[248..256].copy_from_slice(&0x1830u64.to_le_bytes());
        let p = parse_fadt_power(&f).unwrap();
        assert!(p.hw_reduced());
        assert_eq!(p.sleep_ctrl.map(|g| g.addr), Some(0x1830));
        // FADT antiga (rev 1, 116 bytes): sem reset nem sleep_ctrl, mas com PM1
        assert_eq!(parse_fadt_power(&fadt(116, FLAG_RESET_REG_SUP)).unwrap().reset, None);
        assert!(parse_fadt_power(b"DSDTxxxx").is_none());
    }

    #[test]
    fn finds_s5_in_the_usual_aml_encodings() {
        // Name(_S5_, Package(4){0x07, 0x07, 0, 0})  -> 08 5F 53 35 5F 12 0A 04 0A 07 0A 07 00 00
        let a = [0x10, 0x20, 0x08, b'_', b'S', b'5', b'_', 0x12, 0x0A, 0x04, 0x0A, 0x07, 0x0A, 0x07, 0x00, 0x00, 0xFF];
        assert_eq!(find_s5(&a), Some((7, 7)));
        // Name(\_S5_, Package(2){ZeroOp, OneOp})
        let b = [0x08, b'\\', b'_', b'S', b'5', b'_', 0x12, 0x06, 0x02, 0x00, 0x01];
        assert_eq!(find_s5(&b), Some((0, 1)));
        // "_S5_" que nao e um Name (ex.: dentro de um metodo) e ignorado; o verdadeiro vem depois
        let c = [0x70, b'_', b'S', b'5', b'_', 0x00, 0x08, b'_', b'S', b'5', b'_', 0x12, 0x05, 0x02, 0x0A, 0x05, 0x0A, 0x05];
        assert_eq!(find_s5(&c), Some((5, 5)));
        // PkgLength de 2 bytes
        let d = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x40, 0x00, 0x02, 0x0A, 0x07, 0x00];
        assert_eq!(find_s5(&d), Some((7, 0)));
        assert_eq!(find_s5(b"sem nada aqui"), None);
        assert_eq!(find_s5(&[0x08, b'_', b'S', b'5', b'_', 0x12]), None, "cortado no meio: nada");
    }

    #[test]
    fn sleep_values_keep_the_other_bits_and_the_hint_wins_over_the_dsdt() {
        assert_eq!(pm1_sleep_value(0x0001, 7), 0x0001 | (7 << 10) | (1 << 13), "SCI_EN preservado");
        assert_eq!(pm1_sleep_value(0x1C01, 5), 0x0001 | (5 << 10) | (1 << 13), "SLP_TYP antigo trocado");
        assert_eq!(sleep_ctrl_value(5), (5 << 2) | 0x20);
        assert_eq!(pci_cf8((0x1F << 32) | (2 << 16) | 0xAC), 0x8000_0000 | (0x1F << 11) | (2 << 8) | 0xAC);
        assert_eq!(decode_s5(encode_s5(7, 3)), Some((7, 3)));
        assert_eq!(decode_s5(0), None);
        S5_DSDT.store(encode_s5(5, 5), Ordering::Relaxed);
        assert_eq!(s5_choice(), Some((5, 5)));
        S5_HINT.store(encode_s5(7, 7), Ordering::Relaxed);
        assert_eq!(s5_choice(), Some((7, 7)), "o AML avaliado pela GUI vence a busca na DSDT");
        S5_HINT.store(0, Ordering::Relaxed); S5_DSDT.store(0, Ordering::Relaxed);
    }
}
