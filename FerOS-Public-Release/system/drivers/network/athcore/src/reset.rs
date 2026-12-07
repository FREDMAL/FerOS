//! ETAPA 3b-1 — reset a frio do QCA6174 e espera a ROM do chip subir ("target initialised"). SEM DMA, SEM firmware.
//! É o que o Linux faz em TODO probe deste chip (`ath10k_pci_qca6174_chip_reset` = cold reset + espera + warm reset); o log de
//! boot de um QCA6174 mostra "boot cold reset … boot target initialised". Aqui só faço a parte do reset a frio e a espera.
//!
//! Sequência (`ath10k_pci_cold_reset`, endereços conferidos em hw.h/hw.c/pci.h do ath10k, relativos à BAR0):
//!   SOC_GLOBAL_RESET = PCIE_LOCAL_BASE 0x80000 + 0x0008; bit 0 = reset do alvo (inclui o PCIe).
//!   1) acordar o SoC (PCIE_SOC_WAKE=1) · 2) SOC_GLOBAL_RESET |= 1 · 3) esperar RTC_STATE & 0x2000 (cold_reset_mask do QCA6174), até 10 ms
//!   4) SOC_GLOBAL_RESET &= ~1 · 5) esperar RTC_STATE & 0x2000 limpar, até 10 ms · 6) PCIE_SOC_WAKE=0
//!   depois, `ath10k_pci_wait_for_target_init`: FW_INDICATOR (0x3A028) & FW_IND_INITIALIZED (2), até 3000 ms.
//! Quem chama grava o log ANTES de cada passo perigoso (callback `save`), para o arquivo mostrar até onde chegou se travar.
use crate::step2::{Regs, FW_INDICATOR, PCIE_LOCAL_BASE, RTC_STATE, RTC_STATE_MASK, RTC_STATE_ON, SOC_WAKE, WAKE_TIMEOUT_MS};
use alloc::{format, string::String, vec::Vec};

pub const SOC_GLOBAL_RESET: usize = PCIE_LOCAL_BASE + 0x8;
pub const RTC_STATE_COLD_RESET_MASK: u32 = 0x2000;
pub const RESET_WAIT_MS: u32 = 10;
pub const RESET_HOLD_MS: u32 = 20;
pub const FW_IND_INITIALIZED: u32 = 2;
pub const TARGET_WAIT_MS: u32 = 3000;
/// SOC_RESET_CONTROL = RTC_SOC_BASE 0x800 + 0x0 (ath10k `SOC_RESET_CONTROL_OFFSET` 0); bit 6 = CPU warm reset (`SOC_RESET_CONTROL_CPU_WARM_RST_MASK`).
pub const SOC_RESET_CONTROL: usize = 0x800;
pub const CPU_WARM_RST_MASK: u32 = 0x40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// O chip não respondeu (0xFFFFFFFF) antes de qualquer escrita.
    NoResponse,
    /// Não acordou antes do reset; nada de reset foi feito.
    WakeTimeout,
    /// Reset feito e a ROM sinalizou "inicializado".
    Ok,
    /// Reset feito, mas a ROM não sinalizou "inicializado" em 3 s (o chip continua em reset limpo; nada mais foi escrito).
    TargetTimeout,
    /// Depois do reset o chip parou de responder (leituras 0xFFFFFFFF).
    LostAfterReset,
}

fn alive(v: u32) -> bool { v != 0xFFFF_FFFF }

fn wake<R: Regs>(r: &mut R) -> bool {
    r.wr(SOC_WAKE, 1);
    for _ in 0..=WAKE_TIMEOUT_MS {
        let s = r.rd(RTC_STATE);
        if alive(s) && s & RTC_STATE_MASK == RTC_STATE_ON { return true; }
        r.wait_1ms();
    }
    false
}

pub fn run<R: Regs>(r: &mut R, log: &mut Vec<String>, save: &mut dyn FnMut(&[String])) -> Outcome {
    log.push("etapa 3b-1 — reset a frio + esperar a ROM (sem DMA, sem firmware)".into());
    let s0 = r.rd(RTC_STATE);
    if !alive(s0) { log.push("o chip não responde: não fiz nada".into()); save(log); return Outcome::NoResponse; }
    log.push(format!("fw_indicator antes: {:#010x}", r.rd(FW_INDICATOR)));
    if !wake(r) {
        r.wr(SOC_WAKE, 0);
        log.push("o SoC não acordou em 30 ms: não fiz o reset".into());
        save(log);
        return Outcome::WakeTimeout;
    }
    log.push("SoC acordado. Vou escrever SOC_GLOBAL_RESET bit 0 = 1 (reset do alvo, inclui o PCIe)".into());
    save(log); // se o aparelho travar aqui, a última linha do arquivo é esta
    let val = r.rd(SOC_GLOBAL_RESET);
    r.wr(SOC_GLOBAL_RESET, val | 1);
    // O Linux atual segura o reset por 20 ms e espera mais 20 ms depois de soltar ("pcie may not be stable"); a minha 1ª versão soltava em ~1 ms.
    for _ in 0..RESET_HOLD_MS { r.wait_1ms(); }
    let s = r.rd(RTC_STATE);
    let asserted = alive(s) && s & RTC_STATE_COLD_RESET_MASK != 0;
    log.push(format!("reset segurado {} ms; RTC_STATE {:#x} ({})", RESET_HOLD_MS, s, if asserted { "reset confirmado" } else { "reset NÃO confirmado" }));
    r.wr(SOC_GLOBAL_RESET, val & !1);
    for _ in 0..RESET_HOLD_MS { r.wait_1ms(); }
    let s = r.rd(RTC_STATE);
    let released = alive(s) && s & RTC_STATE_COLD_RESET_MASK == 0;
    log.push(format!("reset solto, esperei {} ms; RTC_STATE {:#x} ({})", RESET_HOLD_MS, s, if released { "saiu do reset" } else { "NÃO saiu do reset" }));
    save(log);
    // espera a ROM: precisa do SoC acordado para ler o FW_INDICATOR
    let awake = wake(r);
    if !awake { log.push("depois do reset o SoC não acordou em 30 ms (vou ler assim mesmo)".into()); }
    let mut waited = 0u32;
    let mut init = false;
    let mut dead_reads = 0u32;
    while waited <= TARGET_WAIT_MS {
        let v = r.rd(FW_INDICATOR);
        if !alive(v) { dead_reads += 1; } else { dead_reads = 0; if v & FW_IND_INITIALIZED != 0 { init = true; break; } }
        if dead_reads > 200 { break; }
        r.wait_1ms();
        waited += 1;
    }
    let fwi = r.rd(FW_INDICATOR);
    let st = r.rd(RTC_STATE);
    log.push(format!("fw_indicator depois: {:#010x} · RTC_STATE {:#010x} · esperei ~{} ms", fwi, st, waited));
    r.wr(SOC_WAKE, 0);
    log.push("PCIE_SOC_WAKE = 0 (deixei dormir de novo)".into());
    let out = if init { Outcome::Ok } else if dead_reads > 200 { Outcome::LostAfterReset } else { Outcome::TargetTimeout };
    log.push(format!("resultado do reset: {:?}", out));
    save(log);
    out
}

/// Espera a ROM sinalizar "inicializado" (SoC precisa estar acordado). Devolve (inicializou, ms esperados, perdeu o chip).
fn wait_target<R: Regs>(r: &mut R) -> (bool, u32, bool) {
    let (mut waited, mut dead) = (0u32, 0u32);
    while waited <= TARGET_WAIT_MS {
        let v = r.rd(FW_INDICATOR);
        if !alive(v) { dead += 1; } else { dead = 0; if v & FW_IND_INITIALIZED != 0 { return (true, waited, false); } }
        if dead > 200 { return (false, waited, true); }
        r.wait_1ms();
        waited += 1;
    }
    (false, waited, false)
}

/// ETAPA 3b-2 — "CPU warm reset" (a parte do `ath10k_pci_warm_reset` que reinicia a CPU do alvo): FW_INDICATOR=0, SOC_RESET_CONTROL |= 0x40,
/// e espera a ROM subir. O Linux sempre faz cold + warm no QCA6174 ("QCA6174 requires cold + warm reset to work"); só o cold não bastou
/// no aparelho (fw_indicator ficou 0 por 3 s). Não faço aqui o resto do warm reset (reset dos CEs com anéis), só o que reinicia a CPU.
pub fn warm_cpu<R: Regs>(r: &mut R, log: &mut Vec<String>, save: &mut dyn FnMut(&[String])) -> Outcome {
    log.push("etapa 3b-2 — CPU warm reset do alvo (sem DMA, sem firmware)".into());
    if !alive(r.rd(RTC_STATE)) { log.push("o chip não responde: não fiz nada".into()); save(log); return Outcome::NoResponse; }
    if !wake(r) { r.wr(SOC_WAKE, 0); log.push("o SoC não acordou em 30 ms: não fiz nada".into()); save(log); return Outcome::WakeTimeout; }
    log.push(format!("SOC_RESET_CONTROL antes: {:#010x}", r.rd(SOC_RESET_CONTROL)));
    log.push("vou escrever FW_INDICATOR = 0 e SOC_RESET_CONTROL |= 0x40 (reiniciar a CPU do alvo)".into());
    save(log);
    r.wr(FW_INDICATOR, 0);
    let val = r.rd(SOC_RESET_CONTROL);
    r.wr(SOC_RESET_CONTROL, val | CPU_WARM_RST_MASK);
    let (init, waited, lost) = wait_target(r);
    let (fwi, st, rc) = (r.rd(FW_INDICATOR), r.rd(RTC_STATE), r.rd(SOC_RESET_CONTROL));
    log.push(format!("fw_indicator: {:#010x} · RTC_STATE {:#010x} · SOC_RESET_CONTROL {:#010x} · esperei ~{} ms", fwi, st, rc, waited));
    r.wr(SOC_WAKE, 0);
    log.push("PCIE_SOC_WAKE = 0 (deixei dormir de novo)".into());
    let out = if init { Outcome::Ok } else if lost { Outcome::LostAfterReset } else { Outcome::TargetTimeout };
    log.push(format!("resultado do CPU warm reset: {:?}", out));
    save(log);
    out
}

/// ETAPA 3b-4 — SÓ OBSERVA (nenhum reset, nenhuma escrita além de acordar o SoC): lê FW_INDICATOR e RTC_STATE a cada ~1 ms por `total_ms`
/// e anota cada mudança de valor com o tempo. Existe porque a ROM não sinalizou "inicializado" em 3 s após o cold reset e o indicador
/// já apareceu sozinho como 0xdeadbeef entre duas rodadas.
pub fn watch<R: Regs>(r: &mut R, total_ms: u32, log: &mut Vec<String>, save: &mut dyn FnMut(&[String])) -> Outcome {
    log.push(format!("etapa 3b-4 — observar por {} ms (sem reset; só acordar e ler)", total_ms));
    if !alive(r.rd(RTC_STATE)) { log.push("o chip não responde: não fiz nada".into()); save(log); return Outcome::NoResponse; }
    if !wake(r) { r.wr(SOC_WAKE, 0); log.push("o SoC não acordou em 30 ms: não fiz nada".into()); save(log); return Outcome::WakeTimeout; }
    let (mut last_fw, mut last_st) = (r.rd(FW_INDICATOR), r.rd(RTC_STATE));
    log.push(format!("t=0 ms: fw_indicator {:#x} · RTC_STATE {:#x}", last_fw, last_st));
    save(log);
    let mut changes = 0;
    let mut init = false;
    let mut t = 0;
    while t < total_ms {
        r.wait_1ms();
        t += 1;
        let (fw, st) = (r.rd(FW_INDICATOR), r.rd(RTC_STATE));
        if (fw != last_fw || st != last_st) && changes < 12 {
            log.push(format!("t={} ms: fw_indicator {:#x} · RTC_STATE {:#x}", t, fw, st));
            changes += 1;
        }
        if alive(fw) && fw != last_fw && fw != 0xdead_beef && fw & FW_IND_INITIALIZED != 0 { init = true; }
        last_fw = fw; last_st = st;
        if init { break; }
    }
    log.push(format!("fim aos {} ms: fw_indicator {:#x} · RTC_STATE {:#x} · {} mudança(s) anotada(s)", t, last_fw, last_st, changes));
    r.wr(SOC_WAKE, 0);
    log.push("PCIE_SOC_WAKE = 0 (deixei dormir de novo)".into());
    let out = if init { Outcome::Ok } else { Outcome::TargetTimeout };
    log.push(format!("resultado: {:?}", out));
    save(log);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    struct Fake { reset: bool, booted: bool, writes: Vec<(usize, u32)>, never_boot: bool, dead: bool, global: u32, polls: u32 }
    impl Regs for Fake {
        fn rd(&mut self, off: usize) -> u32 {
            if self.dead { return 0xFFFF_FFFF; }
            match off {
                RTC_STATE => if self.reset { 0x2000 | 3 } else { 3 },
                SOC_GLOBAL_RESET => self.global,
                SOC_RESET_CONTROL => 0,
                FW_INDICATOR => { if self.booted { 2 } else { self.polls += 1; if !self.never_boot && self.polls > 5 { self.booted = true; } 0 } }
                _ => panic!("leitura inesperada {off:#x}"),
            }
        }
        fn wr(&mut self, off: usize, v: u32) {
            self.writes.push((off, v));
            if off == SOC_GLOBAL_RESET { self.reset = v & 1 != 0; self.global = v; }
        }
        fn wait_1ms(&mut self) {}
    }
    fn fake() -> Fake { Fake { reset: false, booted: false, writes: vec![], never_boot: false, dead: false, global: 0, polls: 0 } }
    #[test]
    fn constants_match_ath10k() {
        assert_eq!(SOC_GLOBAL_RESET, 0x80008);
        assert_eq!(RTC_STATE_COLD_RESET_MASK, 0x2000);
        assert_eq!(FW_IND_INITIALIZED, 2);
    }
    #[test]
    fn cold_reset_then_wait_for_rom() {
        let mut f = fake();
        let (mut log, mut saves) = (Vec::new(), 0);
        let o = run(&mut f, &mut log, &mut |_| saves += 1);
        assert_eq!(o, Outcome::Ok);
        assert!(saves >= 3, "salvou antes do reset, depois dele e no fim");
        assert_eq!(f.writes, [(SOC_WAKE, 1), (SOC_GLOBAL_RESET, 1), (SOC_GLOBAL_RESET, 0), (SOC_WAKE, 1), (SOC_WAKE, 0)], "so wake e o bit 0 do reset");
    }
    #[test]
    fn rom_that_never_boots_ends_in_timeout_with_reset_released() {
        let mut f = fake();
        f.never_boot = true;
        let mut log = Vec::new();
        assert_eq!(run(&mut f, &mut log, &mut |_| {}), Outcome::TargetTimeout);
        assert_eq!(f.global & 1, 0, "reset solto");
        assert_eq!(f.writes.last(), Some(&(SOC_WAKE, 0)));
    }
    #[test]
    fn warm_cpu_writes_only_indicator_and_reset_bit_then_waits() {
        let mut f = fake();
        let mut log = Vec::new();
        assert_eq!(warm_cpu(&mut f, &mut log, &mut |_| {}), Outcome::Ok);
        assert_eq!(f.writes, [(SOC_WAKE, 1), (FW_INDICATOR, 0), (SOC_RESET_CONTROL, 0x40), (SOC_WAKE, 0)]);
    }
    #[test]
    fn watch_only_wakes_the_soc_and_notes_changes() {
        let mut f = fake();
        f.never_boot = true;
        let mut log = Vec::new();
        assert_eq!(watch(&mut f, 50, &mut log, &mut |_| {}), Outcome::TargetTimeout);
        assert_eq!(f.writes, [(SOC_WAKE, 1), (SOC_WAKE, 0)], "nenhuma escrita alem de acordar/dormir");
        let mut g = fake();
        let mut log = Vec::new();
        assert_eq!(watch(&mut g, 50, &mut log, &mut |_| {}), Outcome::Ok);
        assert!(log.iter().any(|l| l.contains("t=") && l.contains("0x2")), "anotou a mudanca para 2");
    }
    #[test]
    fn dead_chip_gets_no_writes() {
        let mut f = fake();
        f.dead = true;
        let mut log = Vec::new();
        assert_eq!(run(&mut f, &mut log, &mut |_| {}), Outcome::NoResponse);
        assert!(f.writes.is_empty());
    }
}
