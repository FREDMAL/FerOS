//! ETAPA 2 — acordar o SoC do QCA6174 e ler o ID do chip. É a PRIMEIRA ESCRITA no chip (um único registrador: o de "acordar").
//!
//! Sequência = `ath10k_pci_force_wake`/`ath10k_pci_wake_wait` do Linux. Endereços conferidos no código-fonte do ath10k
//! (`hw.h`/`hw.c`, tabelas `qca6174_regs`/`qca6174_values`), todos relativos à BAR0:
//!   PCIE_LOCAL_BASE_ADDRESS 0x80000 · RTC_STATE_ADDRESS +0x0 (máscara 0x7, "ligado" = 3 no QCA6174) · PCIE_SOC_WAKE_ADDRESS +0x4
//!   (1 = acordar, 0 = deixar dormir) · tempo máximo de espera 30 ms (PCIE_WAKE_TIMEOUT) ·
//!   ID do chip = RTC_SOC_BASE_ADDRESS 0x800 + SOC_CHIP_ID_ADDRESS 0xF0 (revisão = bits 11:8) ·
//!   indicador do firmware = FW_INDICATOR_ADDRESS 0x3A028 (só leitura aqui).
//! Nada de DMA, nada de firmware, nenhum outro registrador é escrito.
use alloc::{format, string::String, vec::Vec};

pub const PCIE_LOCAL_BASE: usize = 0x80000;
pub const RTC_STATE: usize = PCIE_LOCAL_BASE; // +0x0
pub const SOC_WAKE: usize = PCIE_LOCAL_BASE + 0x4;
pub const RTC_STATE_MASK: u32 = 0x7;
pub const RTC_STATE_ON: u32 = 3;
pub const WAKE_TIMEOUT_MS: u32 = 30;
pub const SOC_CHIP_ID: usize = 0x800 + 0xF0;
pub const FW_INDICATOR: usize = 0x3A028;

pub trait Regs {
    fn rd(&mut self, off: usize) -> u32;
    fn wr(&mut self, off: usize, v: u32);
    /// Espera ~1 ms.
    fn wait_1ms(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Todas as leituras deram 0xFFFFFFFF: o chip não responde. NADA foi escrito.
    NoResponse,
    /// Acordou e o ID foi lido.
    Ok,
    /// Escrevi "acordar", mas o estado não chegou a "ligado" em 30 ms (e voltei a deixar dormir).
    WakeTimeout,
}

#[derive(Debug)]
pub struct Report { pub outcome: Outcome, pub chip_id: Option<u32>, pub log: Vec<String> }

/// Revisão do SoC (bits 11:8 do ID).
pub fn chip_rev(id: u32) -> u32 { (id & 0xF00) >> 8 }

pub fn run<R: Regs>(r: &mut R) -> Report {
    let mut log = Vec::new();
    let state0 = r.rd(RTC_STATE);
    log.push(format!("RTC_STATE antes: {:#010x} (estado {})", state0, state0 & RTC_STATE_MASK));
    if state0 == 0xFFFF_FFFF {
        log.push("o chip devolve 0xFFFFFFFF: não responde; NADA foi escrito".into());
        return Report { outcome: Outcome::NoResponse, chip_id: None, log };
    }
    log.push("escrevendo PCIE_SOC_WAKE = 1 (primeira escrita no chip)".into());
    r.wr(SOC_WAKE, 1);
    let mut ok = false;
    let mut waited = 0;
    while waited <= WAKE_TIMEOUT_MS {
        let s = r.rd(RTC_STATE);
        if s != 0xFFFF_FFFF && s & RTC_STATE_MASK == RTC_STATE_ON { ok = true; break; }
        r.wait_1ms();
        waited += 1;
    }
    if !ok {
        log.push(format!("o SoC não ficou 'ligado' em {} ms (último estado {:#010x})", WAKE_TIMEOUT_MS, r.rd(RTC_STATE)));
        r.wr(SOC_WAKE, 0);
        log.push("PCIE_SOC_WAKE = 0 (deixei dormir de novo)".into());
        return Report { outcome: Outcome::WakeTimeout, chip_id: None, log };
    }
    log.push(format!("SoC acordou depois de ~{} ms", waited));
    let id = r.rd(SOC_CHIP_ID);
    log.push(format!("ID do chip ({:#x}): {:#010x} | revisão do SoC (bits 11:8) {}", SOC_CHIP_ID, id, chip_rev(id)));
    let fwi = r.rd(FW_INDICATOR);
    log.push(format!("indicador do firmware ({:#x}): {:#010x} (só leitura)", FW_INDICATOR, fwi));
    log.extend(crate::ce::dump(r));
    r.wr(SOC_WAKE, 0);
    log.push("PCIE_SOC_WAKE = 0 (deixei dormir de novo)".into());
    Report { outcome: Outcome::Ok, chip_id: Some(id), log }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    struct Fake { awake_after: Option<u32>, reads: u32, woke: bool, dead: bool, writes: Vec<(usize, u32)>, id: u32 }
    impl Regs for Fake {
        fn rd(&mut self, off: usize) -> u32 {
            if self.dead { return 0xFFFF_FFFF; }
            match off {
                RTC_STATE => { if self.woke { self.reads += 1; if self.awake_after.is_some_and(|n| self.reads > n) { 3 } else { 5 } } else { 1 } }
                SOC_CHIP_ID => self.id,
                FW_INDICATOR => 0,
                o if (0x34400..0x34400 + 8 * 0x400).contains(&o) => 0,
                _ => panic!("leitura inesperada {off:#x}"),
            }
        }
        fn wr(&mut self, off: usize, v: u32) { self.writes.push((off, v)); if off == SOC_WAKE { self.woke = v == 1; } }
        fn wait_1ms(&mut self) {}
    }
    fn fake() -> Fake { Fake { awake_after: Some(2), reads: 0, woke: false, dead: false, writes: vec![], id: 0x0504_0320 } }
    #[test]
    fn constants_match_ath10k() {
        assert_eq!(RTC_STATE, 0x80000);
        assert_eq!(SOC_WAKE, 0x80004);
        assert_eq!(SOC_CHIP_ID, 0x8F0);
        assert_eq!(FW_INDICATOR, 0x3A028);
    }
    #[test]
    fn wakes_reads_id_and_puts_the_soc_back_to_sleep() {
        let mut f = fake();
        let r = run(&mut f);
        assert_eq!(r.outcome, Outcome::Ok);
        assert_eq!(r.chip_id, Some(0x0504_0320));
        assert_eq!(chip_rev(0x0504_0320), 3);
        assert_eq!(f.writes, [(SOC_WAKE, 1), (SOC_WAKE, 0)], "so o registrador de acordar, e termina dormindo");
    }
    #[test]
    fn dead_chip_gets_no_writes() {
        let mut f = fake();
        f.dead = true;
        let r = run(&mut f);
        assert_eq!(r.outcome, Outcome::NoResponse);
        assert!(f.writes.is_empty());
    }
    #[test]
    fn wake_timeout_gives_up_and_goes_back_to_sleep() {
        let mut f = fake();
        f.awake_after = None;
        let r = run(&mut f);
        assert_eq!(r.outcome, Outcome::WakeTimeout);
        assert!(r.chip_id.is_none());
        assert_eq!(f.writes, [(SOC_WAKE, 1), (SOC_WAKE, 0)]);
    }
}
