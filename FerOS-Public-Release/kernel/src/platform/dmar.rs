//! C22: **mapa do IOMMU (Intel VT-d)** lido da tabela ACPI DMAR. Primeiro passo da etapa 6 (`docs/ISOLAMENTO.md`).
//!
//! Hoje um driver com DMA (USB, som, disco NVMe, Wi-Fi) programa endereços físicos no dispositivo: um defeito nele pode
//! mandar o dispositivo escrever em QUALQUER lugar da RAM, inclusive no kernel. O IOMMU fecha isso: cada dispositivo só
//! enxerga as páginas que o kernel liberou para ele. Para ligar a tradução é preciso saber, da DMAR:
//! - as unidades de remapeamento (DRHD) e quais dispositivos cada uma cobre (ou se cobre "todos os outros");
//! - as regiões que o firmware usa por baixo (RMRR: USB legado, gráfico) e que precisam continuar mapeadas 1:1, senão
//!   a tela ou o teclado param.
//!
//! Este módulo só LÊ e entende a tabela (testado no host). Ligar a tradução (escrever nos registradores) é a etapa
//! seguinte, e vai entrar desligada por padrão (`fer.iommu=1`), porque só pode ser validada no aparelho de verdade.

/// Uma unidade de remapeamento (DRHD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit { pub base: u64, pub segment: u16, pub include_all: bool, pub scopes: u8 }
/// Um dispositivo citado num escopo: `(barramento inicial, dispositivo, função)` do primeiro passo do caminho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope { pub unit: u8, pub kind: u8, pub bus: u8, pub dev: u8, pub func: u8 }
/// Região de memória reservada pelo firmware para DMA de um dispositivo (RMRR).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rmrr { pub base: u64, pub limit: u64, pub bus: u8, pub dev: u8, pub func: u8 }

pub const MAX_UNITS: usize = 8;
pub const MAX_SCOPES: usize = 32;
pub const MAX_RMRR: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Map {
    /// largura de endereço do host (bits) que a DMAR declara
    pub haw: u8,
    /// bit 0 da DMAR: o firmware pede remapeamento de interrupções
    pub intr_remap: bool,
    pub units: [Unit; MAX_UNITS],
    pub n_units: usize,
    pub scopes: [Scope; MAX_SCOPES],
    pub n_scopes: usize,
    pub rmrr: [Rmrr; MAX_RMRR],
    pub n_rmrr: usize,
    /// algo não coube nos limites acima (o mapa está incompleto: não ligar a tradução com ele)
    pub truncated: bool,
}

impl Map {
    pub const EMPTY: Map = Map {
        haw: 0, intr_remap: false,
        units: [Unit { base: 0, segment: 0, include_all: false, scopes: 0 }; MAX_UNITS], n_units: 0,
        scopes: [Scope { unit: 0, kind: 0, bus: 0, dev: 0, func: 0 }; MAX_SCOPES], n_scopes: 0,
        rmrr: [Rmrr { base: 0, limit: 0, bus: 0, dev: 0, func: 0 }; MAX_RMRR], n_rmrr: 0,
        truncated: false,
    };
    /// A unidade que cobre o dispositivo `(bus, dev, func)` do segmento 0: a que o cita, senão a "include all".
    pub fn unit_for(&self, bus: u8, dev: u8, func: u8) -> Option<usize> {
        // só escopos de dispositivo/ponte PCI (tipos 1 e 2): IOAPIC e HPET usam o mesmo formato com outro significado
        self.scopes[..self.n_scopes].iter().find(|s| matches!(s.kind, 1 | 2) && s.bus == bus && s.dev == dev && s.func == func).map(|s| s.unit as usize)
            .or_else(|| self.units[..self.n_units].iter().position(|u| u.include_all && u.segment == 0))
    }
}

fn le16(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
fn le64(b: &[u8], o: usize) -> u64 { let mut x = [0u8; 8]; x.copy_from_slice(&b[o..o + 8]); u64::from_le_bytes(x) }

/// Lê os escopos de dispositivo de `b[from..to]`; chama `f(tipo, bus, dev, func)` para cada um.
fn scopes(b: &[u8], from: usize, to: usize, mut f: impl FnMut(u8, u8, u8, u8)) -> Option<()> {
    let mut p = from;
    while p < to {
        if p + 6 > to { return None; }
        let (kind, len, bus) = (b[p], b[p + 1] as usize, b[p + 5]);
        if len < 6 || p + len > to { return None; }
        // o caminho tem pares (dispositivo, função); o primeiro já identifica o dispositivo no barramento inicial
        if len >= 8 { f(kind, bus, b[p + 6], b[p + 7]); }
        p += len;
    }
    Some(())
}

/// Entende a DMAR inteira (`b` = a tabela, com cabeçalho). `None` = tabela inválida (soma, tamanhos).
pub fn parse(b: &[u8]) -> Option<Map> {
    if b.len() < 48 || &b[0..4] != b"DMAR" { return None; }
    let len = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    if len < 48 || len > b.len() { return None; }
    if b[..len].iter().fold(0u8, |a, x| a.wrapping_add(*x)) != 0 { return None; }
    let mut m = Map::EMPTY;
    m.haw = b[36].saturating_add(1);
    m.intr_remap = b[37] & 1 != 0;
    let mut p = 48;
    while p < len {
        if p + 4 > len { return None; }
        let (typ, size) = (le16(b, p), le16(b, p + 2) as usize);
        if size < 4 || p + size > len { return None; }
        match typ {
            0 if size >= 16 => {
                if m.n_units == MAX_UNITS { m.truncated = true; p += size; continue; }
                let ui = m.n_units as u8;
                let mut count = 0u8;
                let (mut full, mut more) = (false, false);
                scopes(b, p + 16, p + size, |kind, bus, dev, func| {
                    count = count.saturating_add(1);
                    if m.n_scopes < MAX_SCOPES { m.scopes[m.n_scopes] = Scope { unit: ui, kind, bus, dev, func }; m.n_scopes += 1; } else { full = true; }
                    more = true;
                })?;
                let _ = more;
                m.truncated |= full;
                m.units[m.n_units] = Unit { base: le64(b, p + 8), segment: le16(b, p + 6), include_all: b[p + 4] & 1 != 0, scopes: count };
                m.n_units += 1;
            }
            1 if size >= 24 => {
                let (base, limit) = (le64(b, p + 8), le64(b, p + 16));
                let mut full = false;
                scopes(b, p + 24, p + size, |_, bus, dev, func| {
                    if m.n_rmrr < MAX_RMRR { m.rmrr[m.n_rmrr] = Rmrr { base, limit, bus, dev, func }; m.n_rmrr += 1; } else { full = true; }
                })?;
                m.truncated |= full;
            }
            _ => {}
        }
        p += size;
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use std::vec::Vec;

    fn table(body: &[u8], flags: u8) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(b"DMAR");
        t.extend_from_slice(&((48 + body.len()) as u32).to_le_bytes());
        t.extend_from_slice(&[1, 0]); // revisão, soma (abaixo)
        t.extend_from_slice(b"FEROS FERTESTE  ");
        t.resize(36, 0);
        t.push(38); // HAW - 1 = 39 bits
        t.push(flags);
        t.resize(48, 0);
        t.extend_from_slice(body);
        let sum = t.iter().fold(0u8, |a, x| a.wrapping_add(*x));
        t[9] = 0u8.wrapping_sub(sum);
        t
    }
    fn drhd(flags: u8, base: u64, scopes: &[(u8, u8, u8, u8)]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&((16 + scopes.len() * 8) as u16).to_le_bytes());
        d.push(flags); d.push(0); d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&base.to_le_bytes());
        for &(kind, bus, dev, func) in scopes { d.extend_from_slice(&[kind, 8, 0, 0, 0, bus, dev, func]); }
        d
    }

    #[test]
    fn surface_like_dmar_units_scopes_and_rmrr() {
        // como num Kaby Lake: uma unidade só do gráfico (00:02.0) e outra "todos os outros"; RMRR do USB (00:14.0)
        let mut body = drhd(0, 0xFED9_0000, &[(1, 0, 2, 0)]);
        body.extend(drhd(1, 0xFED9_1000, &[(3, 0, 0x1E, 7)]));
        let mut r = Vec::new();
        r.extend_from_slice(&1u16.to_le_bytes());
        r.extend_from_slice(&(24u16 + 8).to_le_bytes());
        r.extend_from_slice(&[0, 0, 0, 0]);
        r.extend_from_slice(&0x7A00_0000u64.to_le_bytes());
        r.extend_from_slice(&0x7A01_FFFFu64.to_le_bytes());
        r.extend_from_slice(&[1, 8, 0, 0, 0, 0, 0x14, 0]);
        body.extend(r);
        let m = parse(&table(&body, 1)).expect("tabela valida");
        assert_eq!((m.haw, m.intr_remap, m.n_units, m.n_scopes, m.n_rmrr, m.truncated), (39, true, 2, 2, 1, false));
        assert_eq!(m.units[0], Unit { base: 0xFED9_0000, segment: 0, include_all: false, scopes: 1 });
        assert!(m.units[1].include_all);
        assert_eq!(m.unit_for(0, 2, 0), Some(0), "o grafico tem unidade propria");
        assert_eq!(m.unit_for(0, 0x14, 0), Some(1), "o USB cai na 'todos os outros'");
        assert_eq!(m.rmrr[0], Rmrr { base: 0x7A00_0000, limit: 0x7A01_FFFF, bus: 0, dev: 0x14, func: 0 });
    }

    #[test]
    fn broken_tables_are_refused() {
        let good = table(&drhd(1, 0xFED9_1000, &[]), 0);
        assert!(parse(&good).is_some());
        let mut bad = good.clone(); bad[60] ^= 1;
        assert!(parse(&bad).is_none(), "soma errada");
        let mut short = table(&drhd(1, 0xFED9_1000, &[]), 0);
        short[50] = 200; short[9] = short[9].wrapping_sub(200 - 16);
        assert!(parse(&short).is_none(), "estrutura maior que a tabela");
        assert!(parse(b"APIC").is_none());
    }
}
