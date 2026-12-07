//! C3.52 — preflight da primeira transacao BMI do QCA6174.
//!
//! Este modulo codifica e valida a transacao e suas condicoes de seguranca.
//! NAO publica descritores, NAO toca MMIO/PCI e NAO inicia DMA.
use crate::bmi;

pub const DEFAULT_TIMEOUT_MS: u32 = 250;
pub const MAX_POLLS: u32 = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preconditions {
    pub target_rom_ready: bool,
    pub ce0_tx_configured: bool,
    pub ce1_rx_configured: bool,
    pub dma_address_isolated: bool,
    pub dma_sync_proven: bool,
    pub bus_master_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    TargetRomNotReady,
    Ce0NotConfigured,
    Ce1NotConfigured,
    DmaAddressSpaceNotIsolated,
    DmaCoherencyNotProven,
    BusMasterNotEnabled,
}

/// Ordem deliberada: exige isolamento e coerencia antes de considerar bus-master.
pub fn blockers(p: Preconditions) -> [Option<Blocker>; 6] {
    [
        if p.target_rom_ready { None } else { Some(Blocker::TargetRomNotReady) },
        if p.ce0_tx_configured { None } else { Some(Blocker::Ce0NotConfigured) },
        if p.ce1_rx_configured { None } else { Some(Blocker::Ce1NotConfigured) },
        if p.dma_address_isolated { None } else { Some(Blocker::DmaAddressSpaceNotIsolated) },
        if p.dma_sync_proven { None } else { Some(Blocker::DmaCoherencyNotProven) },
        if p.bus_master_enabled { None } else { Some(Blocker::BusMasterNotEnabled) },
    ]
}

pub fn ready(p: Preconditions) -> bool { blockers(p).iter().all(Option::is_none) }

/// Primeiro comando BMI, GET_TARGET_INFO (opcode 8), exatamente 4 bytes LE.
pub fn first_request() -> [u8; 4] { bmi::get_target_info() }

/// Janela de polling limitada; nunca representa uma espera ativa executada neste preflight.
pub fn polling_budget(timeout_ms: u32) -> Result<u32, &'static str> {
    if timeout_ms == 0 || timeout_ms > DEFAULT_TIMEOUT_MS { return Err("timeout fora do limite C3.52"); }
    Ok(timeout_ms.min(MAX_POLLS))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn unsafe_state() -> Preconditions { Preconditions { target_rom_ready:false, ce0_tx_configured:false, ce1_rx_configured:false, dma_address_isolated:false, dma_sync_proven:false, bus_master_enabled:false } }
    #[test] fn first_request_is_get_target_info() { assert_eq!(first_request(), [8,0,0,0]); }
    #[test] fn current_hardware_state_is_blocked() { let p=unsafe_state(); assert!(!ready(p)); assert_eq!(blockers(p)[0],Some(Blocker::TargetRomNotReady)); }
    #[test] fn all_prerequisites_are_required() { let p=Preconditions{target_rom_ready:true,ce0_tx_configured:true,ce1_rx_configured:true,dma_address_isolated:true,dma_sync_proven:true,bus_master_enabled:true}; assert!(ready(p)); }
    #[test] fn timeout_is_bounded() { assert_eq!(polling_budget(250),Ok(250)); assert!(polling_budget(251).is_err()); assert!(polling_budget(0).is_err()); }
}
