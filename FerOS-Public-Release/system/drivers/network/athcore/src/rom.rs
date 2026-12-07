//! QCA6174 ROM bring-up preflight (C3.39).
//!
//! This module deliberately performs READS ONLY. It captures the state needed
//! before attempting the ath10k cold+warm reset and CE bootstrap sequence.
//! A FW_INDICATOR timeout alone is not proof of a dead ROM: BMI is transported
//! over CE rings, which are not initialized in this stage.
use crate::step2::Regs;
use alloc::{format, string::String, vec::Vec};

pub const RTC_SOC_BASE: usize = 0x0800;
pub const SOC_RESET_CONTROL: usize = RTC_SOC_BASE;
pub const SOC_LF_TIMER_CONTROL0: usize = RTC_SOC_BASE + 0x50;
pub const SOC_CHIP_ID: usize = RTC_SOC_BASE + 0xF0;
pub const SOC_CORE_BASE: usize = 0x3A000;
pub const CORE_CTRL: usize = SOC_CORE_BASE;
pub const PCIE_INTR_ENABLE: usize = SOC_CORE_BASE + 0x08;
pub const FW_INDICATOR: usize = SOC_CORE_BASE + 0x28;
pub const PCIE_LOCAL_BASE: usize = 0x80000;
pub const RTC_STATE: usize = PCIE_LOCAL_BASE;
pub const SOC_WAKE: usize = PCIE_LOCAL_BASE + 0x04;
pub const SOC_GLOBAL_RESET: usize = PCIE_LOCAL_BASE + 0x08;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomState { Unavailable, Awake, FirmwareInitialized, FirmwareEventPending, FirmwareNotInitialized }

pub fn classify(fw: u32) -> RomState {
    if fw == u32::MAX { RomState::Unavailable }
    else if fw & 1 != 0 { RomState::FirmwareEventPending }
    else if fw & 2 != 0 { RomState::FirmwareInitialized }
    else { RomState::FirmwareNotInitialized }
}

/// Snapshot bounded to known QCA6174 registers. No writes are performed.
pub fn snapshot<R: Regs>(r: &mut R) -> Vec<String> {
    let mut out = Vec::new();
    let chip = r.rd(SOC_CHIP_ID);
    let rtc = r.rd(RTC_STATE);
    let reset = r.rd(SOC_RESET_CONTROL);
    let lf = r.rd(SOC_LF_TIMER_CONTROL0);
    let core = r.rd(CORE_CTRL);
    let intr = r.rd(PCIE_INTR_ENABLE);
    let fw = r.rd(FW_INDICATOR);
    let global = r.rd(SOC_GLOBAL_RESET);
    out.push(format!("ROM preflight: chip_id={:#010x} RTC_STATE={:#010x}", chip, rtc));
    out.push(format!("SOC_RESET_CONTROL={:#010x} SOC_LF_TIMER_CONTROL0={:#010x}", reset, lf));
    out.push(format!("CORE_CTRL={:#010x} PCIE_INTR_ENABLE={:#010x}", core, intr));
    out.push(format!("SOC_GLOBAL_RESET={:#010x} FW_INDICATOR={:#010x} estado={:?}", global, fw, classify(fw)));
    out.push("preflight somente leitura: sem reset, sem DMA, sem firmware e sem alterar interrupcoes".into());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    struct Fake { writes: Vec<(usize,u32)> }
    impl Regs for Fake {
        fn rd(&mut self, o: usize) -> u32 { match o { SOC_CHIP_ID=>0x00340aff, RTC_STATE=>0x73, SOC_RESET_CONTROL=>0x33000800, SOC_LF_TIMER_CONTROL0=>4, CORE_CTRL=>0, PCIE_INTR_ENABLE=>0, FW_INDICATOR=>0, SOC_GLOBAL_RESET=>0, _=>panic!("offset {o:#x}") } }
        fn wr(&mut self,o:usize,v:u32){self.writes.push((o,v));}
        fn wait_1ms(&mut self){}
    }
    #[test] fn fw_indicator_states_are_distinguished(){
        assert_eq!(classify(u32::MAX),RomState::Unavailable);
        assert_eq!(classify(0),RomState::FirmwareNotInitialized);
        assert_eq!(classify(1),RomState::FirmwareEventPending);
        assert_eq!(classify(2),RomState::FirmwareInitialized);
    }
    #[test] fn snapshot_reads_only_and_reports_all_gate_registers(){
        let mut f=Fake{writes:vec![]}; let s=snapshot(&mut f);
        assert_eq!(s.len(),5); assert!(f.writes.is_empty());
        assert!(s.iter().any(|x|x.contains("FW_INDICATOR=0x00000000")));
        assert!(s.iter().any(|x|x.contains("SOC_LF_TIMER_CONTROL0=0x00000004")));
    }
}
