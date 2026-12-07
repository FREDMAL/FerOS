//! ETAPA 3a — SÓ LEITURA dos registradores dos copy engines (CE0..CE7) do QCA6174, feita na mesma janela em que o SoC está acordado
//! (etapa 2). Nenhuma escrita. Serve para ver em que estado o chip está antes de eu mexer em anéis/DMA.
//!
//! Endereços conferidos no ath10k (`hw.c`: `qca6174_regs` e `qcax_ce_regs`), relativos à BAR0:
//!   CE0_BASE 0x34400, cada CE seguinte +0x400 (CE1 0x34800, CE2 0x34c00, ...); ATENÇÃO: 0x57400 é do QCA988x, NÃO deste chip.
//!   Dentro de cada CE: SR_BA 0x00 · SR_SIZE 0x04 · DR_BA 0x08 · DR_SIZE 0x0c · CTRL1 0x10 · HOST_IE 0x2c ·
//!   SR_WR_INDEX 0x3c · DST_WR_INDEX 0x40 · CURRENT_SRRI 0x44 · CURRENT_DRRI 0x48.
//! O BMI do ath10k usa CE0 (envio) e CE1 (recepção) com DMA — por isso a etapa 3b (escrever) só vem depois de ver estes valores.
use crate::step2::Regs;
use alloc::{format, string::String, vec::Vec};

pub const CE0_BASE: usize = 0x34400;
pub const CE_STRIDE: usize = 0x400;
pub const CE_COUNT: usize = 8;
pub const FIELDS: [(&str, usize); 10] = [
    ("SR_BA", 0x00), ("SR_SIZE", 0x04), ("DR_BA", 0x08), ("DR_SIZE", 0x0c), ("CTRL1", 0x10),
    ("HOST_IE", 0x2c), ("SR_WR", 0x3c), ("DST_WR", 0x40), ("SRRI", 0x44), ("DRRI", 0x48),
];

pub fn ce_base(n: usize) -> usize { CE0_BASE + n * CE_STRIDE }

/// Lê (só lê) os registradores de cada CE e devolve linhas de log.
pub fn dump<R: Regs>(r: &mut R) -> Vec<String> {
    let mut log = Vec::new();
    log.push("etapa 3a — copy engines (só leitura):".into());
    for n in 0..CE_COUNT {
        let b = ce_base(n);
        let mut s = format!("CE{} @{:#x}:", n, b);
        for (name, off) in FIELDS {
            let v = r.rd(b + off);
            s.push_str(&format!(" {}={:#x}", name, v));
        }
        log.push(s);
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Ro { reads: Vec<usize> }
    impl Regs for Ro {
        fn rd(&mut self, off: usize) -> u32 { self.reads.push(off); 0 }
        fn wr(&mut self, _: usize, _: u32) { panic!("etapa 3a nao escreve"); }
        fn wait_1ms(&mut self) {}
    }
    #[test]
    fn addresses_match_qca6174_and_nothing_is_written() {
        assert_eq!(ce_base(0), 0x34400);
        assert_eq!(ce_base(1), 0x34800);
        assert_eq!(ce_base(2), 0x34c00);
        let mut r = Ro { reads: Vec::new() };
        let log = dump(&mut r);
        assert_eq!(log.len(), 1 + CE_COUNT);
        assert_eq!(r.reads.len(), CE_COUNT * FIELDS.len());
        assert!(r.reads.iter().all(|&a| a >= 0x34400 && a < 0x34400 + CE_COUNT * 0x400), "todas dentro da janela dos CEs");
    }
}
