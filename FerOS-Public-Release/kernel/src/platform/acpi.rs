//! ACPI SO LEITURA: acha as tabelas (RSDT/XSDT, FADT, DSDT, SSDT...) para que o Ring 3 (com `CAP_PCI`) possa le-las e decodificar,
//! por exemplo, quais pinos de GPIO ligam os botoes de energia/volume. O kernel NAO interpreta AML nem escreve em nada da ACPI.
//!
//! Seguranca: o kernel so le enderecos que estao DENTRO das regioes de memoria ACPI (tipos 3/4 do mapa do bootloader) que ele
//! conseguiu mapear; um ponteiro de tabela fora delas (firmware ruim) e ignorado em vez de causar falta de pagina.
use crate::boot::mbinfo::Rsdp;

pub const MAX_TABLES: usize = 64;
const MAX_TABLE_LEN: u32 = 8 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table { pub sig: [u8; 4], pub addr: u64, pub len: u32 }
impl Table { pub const EMPTY: Table = Table { sig: [0; 4], addr: 0, len: 0 }; }

/// Leitura de memoria fisica. So e chamado com faixas aprovadas por `inside`.
pub trait PhysRead { fn read(&self, addr: u64, out: &mut [u8]); }

/// A faixa `[addr, addr+len)` cabe inteira numa regiao ACPI mapeada?
pub fn inside(regions: &[(u64, u64)], addr: u64, len: u64) -> bool {
    let Some(end) = addr.checked_add(len) else { return false };
    regions.iter().any(|&(s, e)| addr >= s && end <= e)
}

fn header<R: PhysRead>(r: &R, regions: &[(u64, u64)], addr: u64) -> Option<Table> {
    if !inside(regions, addr, 36) { return None; }
    let mut h = [0u8; 36];
    r.read(addr, &mut h);
    let len = u32::from_le_bytes(h[4..8].try_into().ok()?);
    if !(36..=MAX_TABLE_LEN).contains(&len) || !inside(regions, addr, len as u64) { return None; }
    let sig: [u8; 4] = h[..4].try_into().ok()?;
    if !sig.iter().all(|&c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') { return None; }
    Some(Table { sig, addr, len })
}

fn push(out: &mut [Table], n: &mut usize, t: Table) {
    if *n < out.len() && !out[..*n].iter().any(|x| x.addr == t.addr) { out[*n] = t; *n += 1; }
}

/// Percorre a RSDT/XSDT, e acrescenta a DSDT apontada pela FADT. Devolve quantas tabelas foram listadas (a raiz e a primeira).
pub fn discover<R: PhysRead>(r: &R, rsdp: Rsdp, regions: &[(u64, u64)], out: &mut [Table]) -> usize {
    let mut n = 0;
    let (root, wide) = if rsdp.xsdt != 0 { (rsdp.xsdt, true) } else { (rsdp.rsdt as u64, false) };
    let Some(rt) = header(r, regions, root) else { return 0 };
    if &rt.sig != if wide { b"XSDT" } else { b"RSDT" } { return 0; }
    push(out, &mut n, rt);
    let esz = if wide { 8 } else { 4 };
    let count = (rt.len as usize - 36) / esz;
    for i in 0..count.min(MAX_TABLES) {
        let mut e = [0u8; 8];
        r.read(rt.addr + 36 + (i * esz) as u64, &mut e[..esz]);
        let ptr = if wide { u64::from_le_bytes(e) } else { u32::from_le_bytes(e[..4].try_into().unwrap()) as u64 };
        let Some(t) = header(r, regions, ptr) else { continue };
        push(out, &mut n, t);
        if &t.sig == b"FACP" && t.len >= 44 {
            let mut f = [0u8; 8];
            let mut dsdt = { r.read(t.addr + 40, &mut f[..4]); u32::from_le_bytes(f[..4].try_into().unwrap()) as u64 };
            if t.len >= 148 { r.read(t.addr + 140, &mut f); let x = u64::from_le_bytes(f); if x != 0 { dsdt = x; } }
            if let Some(d) = header(r, regions, dsdt) { push(out, &mut n, d); }
        }
    }
    n
}

/// Copia `out.len()` bytes (no maximo ate o fim) da tabela a partir de `off`. Devolve quantos.
pub fn read_table<R: PhysRead>(r: &R, t: &Table, off: u32, out: &mut [u8]) -> usize {
    if off >= t.len { return 0; }
    let n = out.len().min((t.len - off) as usize);
    r.read(t.addr + off as u64, &mut out[..n]);
    n
}


/// Campos da FADT que decidem quais portas de E/S o motor ACPI do Ring 3 pode tocar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fixed { pub smi_cmd: u32, pub acpi_en: u8, pub acpi_dis: u8, pub pm1_cnt: u32, pub pm1a: u32, pub pm1b: u32, pub pm1_len: u8, pub gpe0: u32, pub gpe0_len: u8, pub gpe1: u32, pub gpe1_len: u8 }

/// Extrai os blocos de eventos da FADT (offsets fixos da especificacao ACPI). `None` se a tabela for curta demais.
pub fn parse_fadt(f: &[u8]) -> Option<Fixed> {
    if f.len() < 94 || &f[..4] != b"FACP" { return None; }
    let d = |o: usize| u32::from_le_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]);
    Some(Fixed { smi_cmd: d(48), acpi_en: f[52], acpi_dis: f[53], pm1_cnt: d(64), pm1a: d(56), pm1b: d(60), pm1_len: f[88], gpe0: d(80), gpe0_len: f[92], gpe1: d(84), gpe1_len: f[93] })
}

/// Portas que o motor ACPI pode usar: EC (0x62/0x66, byte, leitura e escrita); blocos PM1 e GPE da FADT com LEITURA em qualquer
/// largura e ESCRITA so na metade de STATUS (primeira metade do bloco; escrever 1 limpa o evento). Nunca escreve nos registradores de
/// ENABLE/controle (nada de SLP_EN/desligar por aqui) nem em outras portas.
pub fn port_allowed(fx: &Fixed, port: u16, width: u8, write: bool, value: u32) -> bool {
    if !matches!(width, 1 | 2 | 4) { return false; }
    // SMI_CMD (FADT): escrever SO o valor ACPI_ENABLE/ACPI_DISABLE da FADT, em 1 byte (handoff do modo ACPI, como todo SO faz)
    if port as u32 == fx.smi_cmd && fx.smi_cmd != 0 && fx.smi_cmd < 0x1_0000 {
        return width == 1 && (!write || (fx.acpi_en != 0 && value as u8 == fx.acpi_en && value < 256) || (fx.acpi_dis != 0 && value as u8 == fx.acpi_dis && value < 256)) && write;
    }
    if (port == 0x62 || port == 0x66) && width == 1 { return true; }
    let p = port as u32;
    // PM1a_CNT (so LEITURA, 2 bytes): mostra se o modo ACPI (SCI_EN) esta ligado; nunca escrever (SLP_EN desliga a maquina)
    if !write && fx.pm1_cnt != 0 && fx.pm1_cnt < 0x1_0000 && p >= fx.pm1_cnt && p + width as u32 <= fx.pm1_cnt + 2 { return true; }
    let blocks = [(fx.pm1a, fx.pm1_len), (fx.pm1b, fx.pm1_len), (fx.gpe0, fx.gpe0_len), (fx.gpe1, fx.gpe1_len)];
    blocks.iter().any(|&(b, len)| {
        if b == 0 || b >= 0x1_0000 || len == 0 { return false; }
        let end = p + width as u32;
        if p < b || end > b + len as u32 { return false; }
        !write || end <= b + (len as u32) / 2
    })
}

/// Janela MMIO dos controladores GPIO do Sunrise Point-LP (comunidades 0xAC/0xAE/0xAF do P2SB): so acessos de 32 bits alinhados; ESCRITA so
/// nos registradores de interrupcao/GPE (offsets 0x100..0x200 de cada janela de 64 KiB) - nunca na configuracao dos pinos nem nos bits de trava.
pub const MMIO_BASE: u64 = 0xFDAC_0000;
pub const MMIO_END: u64 = 0xFDB0_0000;
pub const MMIO_PAGE: u64 = 0xFDA0_0000;
/// Segunda janela, SO LEITURA: 0xFE700000..0xFE710000 (o AML do Surface Go le 0xFE708300; finalidade ainda desconhecida).
pub const RO_BASE: u64 = 0xFE70_0000;
pub const RO_END: u64 = 0xFE71_0000;
pub const RO_PAGE: u64 = 0xFE60_0000;
/// EMEM: janela de memoria do EC do Surface (`OperationRegion (EMEM, SystemMemory, 0xFE708000, 0x1000)` no DSDT do Surface Go). E por ela que o
/// AML da bateria le presenca (`MBTS`, +0x388), tensao, carga... Linux le essa regiao o tempo todo. SO LEITURA, 1/2/4 bytes alinhados.
pub const EMEM_BASE: u64 = 0xFE70_8000;
pub const EMEM_END: u64 = 0xFE70_9000;
pub fn mmio_allowed(addr: u64, width: u8, write: bool) -> bool {
    if (EMEM_BASE..EMEM_END).contains(&addr) {
        return !write && matches!(width, 1 | 2 | 4) && addr % width as u64 == 0 && addr + width as u64 <= EMEM_END;
    }
    if width != 4 || addr % 4 != 0 { return false; }
    if addr < MMIO_BASE || addr + 4 > MMIO_END { return false; }
    !write || (0x100..0x200).contains(&(addr & 0xFFFF))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}};
    use super::*;
    use std::collections::HashMap;
    use std::vec::Vec;
    struct Mem(HashMap<u64, Vec<u8>>);
    impl PhysRead for Mem {
        fn read(&self, addr: u64, out: &mut [u8]) {
            for (base, data) in &self.0 {
                if addr >= *base && addr + out.len() as u64 <= base + data.len() as u64 {
                    out.copy_from_slice(&data[(addr - base) as usize..][..out.len()]);
                    return;
                }
            }
            panic!("leitura fora das tabelas: {addr:#x}+{}", out.len());
        }
    }
    fn table(sig: &[u8; 4], len: usize) -> Vec<u8> {
        let mut t = vec![0u8; len];
        t[..4].copy_from_slice(sig);
        t[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        t
    }
    fn world(wide: bool) -> (Mem, Rsdp, Vec<(u64, u64)>) {
        let base = 0x7000_0000u64;
        let mut fadt = table(b"FACP", 244);
        fadt[40..44].copy_from_slice(&0x1111u32.to_le_bytes()); // dsdt (32 bits) ignorado quando ha X_DSDT
        fadt[140..148].copy_from_slice(&(base + 0x3000).to_le_bytes());
        let mut root = table(if wide { b"XSDT" } else { b"RSDT" }, 36 + 3 * if wide { 8 } else { 4 });
        for (i, a) in [base + 0x1000, base + 0x2000, base + 0x9_0000].iter().enumerate() {
            if wide { root[36 + i * 8..][..8].copy_from_slice(&a.to_le_bytes()); } else { root[36 + i * 4..][..4].copy_from_slice(&(*a as u32).to_le_bytes()); }
        }
        let mut m = HashMap::new();
        m.insert(base, root);
        m.insert(base + 0x1000, fadt);
        m.insert(base + 0x2000, table(b"SSDT", 100));
        m.insert(base + 0x3000, table(b"DSDT", 400));
        let rsdp = if wide { Rsdp { revision: 2, rsdt: 0, xsdt: base } } else { Rsdp { revision: 0, rsdt: base as u32, xsdt: 0 } };
        (Mem(m), rsdp, vec![(base, base + 0x4000)])
    }
    #[test]
    fn discovers_root_tables_and_the_dsdt_for_both_root_kinds() {
        for wide in [true, false] {
            let (mem, rsdp, regions) = world(wide);
            let mut out = [Table::EMPTY; 16];
            let n = discover(&mem, rsdp, &regions, &mut out);
            let sigs: Vec<&[u8]> = out[..n].iter().map(|t| &t.sig[..]).collect();
            assert_eq!(sigs, [if wide { &b"XSDT"[..] } else { &b"RSDT"[..] }, b"FACP", b"DSDT", b"SSDT"], "a DSDT vem logo apos a FADT; o ponteiro fora da regiao (0x90000) e ignorado");
        }
    }
    #[test]
    fn nothing_outside_the_acpi_regions_is_ever_read() {
        let (mem, rsdp, _) = world(true);
        let mut out = [Table::EMPTY; 16];
        assert_eq!(discover(&mem, rsdp, &[], &mut out), 0);
        assert_eq!(discover(&mem, rsdp, &[(0x7000_0000, 0x7000_0010)], &mut out), 0, "regiao menor que a tabela");
        assert!(!inside(&[(0, 10)], u64::MAX - 1, 8));
    }
    #[test]
    fn read_table_is_clamped_to_the_table() {
        let (mem, rsdp, regions) = world(true);
        let mut out = [Table::EMPTY; 16];
        let n = discover(&mem, rsdp, &regions, &mut out);
        let d = out[..n].iter().find(|t| &t.sig == b"DSDT").unwrap();
        let mut b = [0u8; 64];
        assert_eq!(read_table(&mem, d, 0, &mut b), 64);
        assert_eq!(&b[..4], b"DSDT");
        assert_eq!(read_table(&mem, d, 380, &mut b), 20);
        assert_eq!(read_table(&mem, d, 400, &mut b), 0);
    }

    #[test]
    fn fadt_fields_and_port_rules() {
        let mut f = table(b"FACP", 244);
        f[56..60].copy_from_slice(&0x1800u32.to_le_bytes()); f[80..84].copy_from_slice(&0x1880u32.to_le_bytes());
        f[88] = 4; f[92] = 8;
        let fx = parse_fadt(&f).unwrap();
        assert_eq!((fx.pm1a, fx.pm1_len, fx.gpe0, fx.gpe0_len), (0x1800, 4, 0x1880, 8));
        assert!(parse_fadt(&f[..90]).is_none());
        assert!(port_allowed(&fx, 0x66, 1, true, 0) && port_allowed(&fx, 0x62, 1, false, 0) && !port_allowed(&fx, 0x62, 2, false, 0));
        assert!(port_allowed(&fx, 0x1800, 2, false, 0) && port_allowed(&fx, 0x1800, 2, true, 0), "PM1 STATUS: ler e limpar");
        assert!(port_allowed(&fx, 0x1802, 2, false, 0) && !port_allowed(&fx, 0x1802, 2, true, 0), "PM1 ENABLE: so leitura");
        assert!(!port_allowed(&fx, 0x1804, 1, false, 0), "alem do bloco");
        assert!(port_allowed(&fx, 0x1880, 4, true, 0) && !port_allowed(&fx, 0x1884, 1, true, 0) && port_allowed(&fx, 0x1884, 1, false, 0), "GPE0 STS escreve, EN so le");
        assert!(!port_allowed(&fx, 0x1801, 4, false, 0), "acesso que ultrapassa o bloco");
        for p in [0x64u16, 0xCF8, 0xCFC, 0x1F0, 0x3F6, 0x60, 0xB2, 0x1804] { assert!(!port_allowed(&fx, p, 1, false, 0) && !port_allowed(&fx, p, 1, true, 0), "{p:#x}"); }
        let mut fx2 = fx; fx2.pm1_cnt = 0x1804;
        assert!(port_allowed(&fx2, 0x1804, 2, false, 0) && !port_allowed(&fx2, 0x1804, 2, true, 0), "PM1_CNT: so leitura");
        let mut fx3 = fx; fx3.smi_cmd = 0xB2; fx3.acpi_en = 0xA0; fx3.acpi_dis = 0xA1;
        assert!(port_allowed(&fx3, 0xB2, 1, true, 0xA0) && port_allowed(&fx3, 0xB2, 1, true, 0xA1), "so os valores ACPI_ENABLE/DISABLE");
        assert!(!port_allowed(&fx3, 0xB2, 1, true, 0x00) && !port_allowed(&fx3, 0xB2, 1, true, 0xFF) && !port_allowed(&fx3, 0xB2, 2, true, 0xA0) && !port_allowed(&fx3, 0xB2, 1, false, 0), "SMI qualquer outro: nunca");
        assert!(!port_allowed(&Fixed::default(), 0x1800, 2, false, 0), "sem FADT nao ha bloco");
    }
    #[test]
    fn mmio_window_rules() {
        assert!(mmio_allowed(0xFDAC_0000, 4, false) && mmio_allowed(0xFDAF_FFFC, 4, false));
        assert!(!mmio_allowed(0xFDAB_FFFC, 4, false) && !mmio_allowed(0xFDB0_0000, 4, false) && !mmio_allowed(0xFDAC_0001, 4, false) && !mmio_allowed(0xFDAC_0000, 2, false));
        assert!(mmio_allowed(0xFDAE_0100, 4, true) && mmio_allowed(0xFDAE_01FC, 4, true));
        assert!(!mmio_allowed(0xFDAE_0200, 4, true) && !mmio_allowed(0xFDAE_00FC, 4, true) && !mmio_allowed(0xFDAC_0400, 4, true), "config de pino e travas nunca");
        assert!(mmio_allowed(0xFDAC_0400, 4, false), "ler config de pino pode");
        assert!(!mmio_allowed(u64::MAX - 1, 4, false));
        // EMEM (memoria do EC): so leitura, 1/2/4 bytes alinhados, 4 KiB exatos
        assert!(mmio_allowed(0xFE70_8388, 1, false) && mmio_allowed(0xFE70_8300, 4, false) && mmio_allowed(0xFE70_8002, 2, false) && mmio_allowed(0xFE70_8FFC, 4, false));
        assert!(!mmio_allowed(0xFE70_8388, 1, true) && !mmio_allowed(0xFE70_8300, 4, true), "EMEM nunca escreve");
        assert!(!mmio_allowed(0xFE70_8001, 2, false) && !mmio_allowed(0xFE70_8002, 4, false) && !mmio_allowed(0xFE70_8388, 8, false) && !mmio_allowed(0xFE70_8388, 3, false));
        assert!(!mmio_allowed(0xFE70_7FFF, 1, false) && !mmio_allowed(0xFE70_9000, 1, false) && !mmio_allowed(0xFE70_8FFE, 4, false) && !mmio_allowed(0xFE70_0000, 4, false));
    }
}
