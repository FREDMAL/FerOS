//! Audio Intel HD Audio (HDA) — **estágio 1: somente leitura**.
//!
//! Lê os registradores globais do controlador (GCAP, versão, GCTL, STATESTS) e diz quantos fluxos ele tem e quais codecs
//! responderam no link. **Não** reseta o controlador, não liga fluxos, não usa DMA e **não toca som**.
//!
//! Limites honestos: (1) no Surface Go 1 o áudio pode vir por um DSP "Smart Sound Technology" (classe PCI 0x0401), não por um
//! HDA puro — o diagnóstico mostra a classe; (2) tocar som exige DMA (hoje `dma:false` para esses dispositivos), as listas
//! de descritores (CORB/RIRB e BDL), programar o codec e, no Surface, provavelmente firmware do DSP. O decodificador é testado
//! com um arquivo de registradores simulado; a validação real é no QEMU (`-device intel-hda`) e no aparelho.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::{format, string::String, vec::Vec};

pub mod codec;
pub mod ctrl;
pub mod driver;
pub mod hw;
pub mod mix;
pub mod player;
pub mod realce;
pub mod wav;
#[cfg(test)]
mod sim;

pub const BAR0_LEN: usize = 16 * 1024;
/// Dispositivos que o diagnóstico procura, na ordem: Surface Go (Sunrise Point-LP) e os do QEMU.
pub const IDS: [(u16, u16, &str); 4] = [(0x8086, 0x9D71, "Intel Sunrise Point-LP HD Audio (Surface Go)"), (0x8086, 0x9D70, "Intel Sunrise Point-LP HD Audio"), (0x8086, 0x2668, "Intel ICH6 HD Audio (QEMU intel-hda)"), (0x8086, 0x293E, "Intel ICH9 HD Audio (QEMU ich9-intel-hda)")];

pub trait Mmio {
    fn rd(&mut self, off: usize) -> u32;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub gcap: u16,
    pub version: (u8, u8),
    pub gctl: u32,
    pub statests: u16,
    pub wakeen: u16,
    pub intctl: u32,
    pub out_streams: u8,
    pub in_streams: u8,
    pub bidir_streams: u8,
    pub ok64: bool,
    pub in_reset: bool,
    /// Índices (0..14) dos codecs que sinalizaram presença.
    pub codecs: Vec<u8>,
    /// Todas as leituras deram 0xFFFFFFFF.
    pub dead: bool,
}

pub fn probe(m: &mut dyn Mmio) -> Report {
    let (r0, r4, r8, rc, r20) = (m.rd(0x00), m.rd(0x04), m.rd(0x08), m.rd(0x0C), m.rd(0x20));
    let dead = [r0, r4, r8, rc, r20].iter().all(|&v| v == 0xFFFF_FFFF);
    let gcap = r0 as u16;
    let statests = (rc >> 16) as u16;
    Report {
        gcap,
        version: ((r0 >> 24) as u8, (r0 >> 16) as u8),
        gctl: r8,
        statests,
        wakeen: rc as u16,
        intctl: r20,
        out_streams: ((gcap >> 12) & 0xF) as u8,
        in_streams: ((gcap >> 8) & 0xF) as u8,
        bidir_streams: ((gcap >> 3) & 0x1F) as u8,
        ok64: gcap & 1 != 0,
        in_reset: r8 & 1 == 0,
        codecs: (0..15u8).filter(|i| statests & (1 << i) != 0).collect(),
        dead,
    }
}

impl Report {
    pub fn summary(&self) -> String {
        if self.dead { return "controlador não responde na BAR0 (0xFFFFFFFF): em repouso/desligado — sem driver ainda".into(); }
        let codecs = if self.codecs.is_empty() {
            if self.in_reset { "nenhum codec visível (controlador em reset: o link ainda não foi iniciado)".into() } else { "nenhum codec respondeu no link".into() }
        } else { format!("codec(s) no link: {:?}", self.codecs) };
        format!("HDA v{}.{}: {} saídas, {} entradas, {} bidirecionais; {}; sem driver de áudio ainda", self.version.0, self.version.1, self.out_streams, self.in_streams, self.bidir_streams, codecs)
    }
    pub fn lines(&self) -> Vec<String> {
        alloc::vec![
            format!("GCAP {:04x}  versão {}.{}  64 bits {}  fluxos: {} saída / {} entrada / {} bidirecional", self.gcap, self.version.0, self.version.1, if self.ok64 { "sim" } else { "não" }, self.out_streams, self.in_streams, self.bidir_streams),
            format!("GCTL {:08x} ({})  INTCTL {:08x}  WAKEEN {:04x}  STATESTS {:04x}", self.gctl, if self.in_reset { "em reset" } else { "fora de reset" }, self.intctl, self.wakeen, self.statests),
            format!("estado: {}", self.summary()),
        ]
    }
}

/// O que falta para sair som de verdade.
pub fn roadmap() -> Vec<String> {
    alloc::vec![
        "[1] ler o controlador (somente leitura) — FEITO".into(),
        "[2] liberar DMA/bus-master para o controlador no kernel — FEITO (9D71/QEMU)".into(),
        "[3] resetar o controlador, iniciar o link e enumerar o codec (CORB/RIRB) — FEITO (nao testado no aparelho)".into(),
        "[4] caminho de saida do codec e fluxo com BDL, audio cíclico por DMA — FEITO (nao testado no aparelho)".into(),
        "[5] no Surface Go 1: confirmar se o audio e HDA puro ou DSP SST — o diagnostico /downloads/som.txt mostra".into(),
        "[6] mixer/volume do sistema ligado ao app Musica — FEITO (volume por software)".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    struct Fake(BTreeMap<usize, u32>, u32);
    impl Mmio for Fake { fn rd(&mut self, o: usize) -> u32 { *self.0.get(&o).unwrap_or(&self.1) } }
    #[test]
    fn dead_controller() {
        let r = probe(&mut Fake(BTreeMap::new(), 0xFFFF_FFFF));
        assert!(r.dead && r.summary().contains("não responde"));
    }
    #[test]
    fn qemu_like_controller_with_one_codec() {
        let mut m = BTreeMap::new();
        m.insert(0x00, 0x0001_4401); // VMAJ 0, VMIN 1, GCAP: 4 saidas, 4 entradas, 64 bits
        m.insert(0x08, 0x0000_0001);
        m.insert(0x0C, 0x0001_0000); // STATESTS bit 0
        let r = probe(&mut Fake(m, 0));
        assert_eq!((r.out_streams, r.in_streams, r.bidir_streams), (4, 4, 0));
        assert_eq!(r.version, (0, 1));
        assert!(r.ok64 && !r.in_reset && r.codecs == [0] && !r.dead);
        assert!(r.summary().contains("codec(s) no link"));
    }
    #[test]
    fn reset_controller_has_no_visible_codec_and_says_why() {
        let r = probe(&mut Fake(BTreeMap::new(), 0));
        assert!(r.in_reset && r.codecs.is_empty() && r.summary().contains("reset"));
        assert_eq!(r.lines().len(), 3);
        assert!(roadmap().len() == 6);
    }
}

#[cfg(test)]
mod driver_tests;
