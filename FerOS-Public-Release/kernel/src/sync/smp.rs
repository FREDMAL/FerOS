//! SMP CPU registry foundation.
//!
//! This module tracks logical CPUs and their startup lifecycle. It does not
//! discover hardware, read APIC IDs, send IPIs, or start application processors.

use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

pub const UNKNOWN_APIC_ID: u32 = u32::MAX;
pub const DEFAULT_MAX_CPUS: usize = 64;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuState {
    Offline = 0,
    Claiming = 1,
    Starting = 2,
    Online = 3,
    Failed = 4,
}

impl CpuState {
    fn from_raw(value: u8) -> Self {
        match value {
            1 => Self::Claiming,
            2 => Self::Starting,
            3 => Self::Online,
            4 => Self::Failed,
            _ => Self::Offline,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuRegistryError {
    IndexOutOfRange,
    SlotNotOffline,
    CpuNotStarting,
}

struct CpuSlot {
    state: AtomicU8,
    apic_id: AtomicU32,
}

impl CpuSlot {
    const fn new() -> Self {
        Self {
            state: AtomicU8::new(CpuState::Offline as u8),
            apic_id: AtomicU32::new(UNKNOWN_APIC_ID),
        }
    }
}

/// Fixed-capacity registry. `N` is the maximum number of logical CPUs.
pub struct CpuRegistry<const N: usize> {
    slots: [CpuSlot; N],
}

impl<const N: usize> CpuRegistry<N> {
    pub const fn new() -> Self {
        Self { slots: [const { CpuSlot::new() }; N] }
    }

    /// Registers the bootstrap processor in logical slot 0.
    /// Pass `UNKNOWN_APIC_ID` until the local APIC ID reader exists.
    pub fn register_bsp(&self, apic_id: u32) -> Result<(), CpuRegistryError> {
        self.begin_start(0, apic_id)?;
        self.mark_online(0)
    }

    /// Reserves an offline logical slot for an AP startup sequence.
    pub fn claim_ap(&self, logical_id: usize, apic_id: u32) -> Result<(), CpuRegistryError> {
        self.begin_start(logical_id, apic_id)
    }

    /// Publishes an AP as online after its startup code has completed.
    pub fn mark_online(&self, logical_id: usize) -> Result<(), CpuRegistryError> {
        let slot = self.slots.get(logical_id).ok_or(CpuRegistryError::IndexOutOfRange)?;
        slot.state
            .compare_exchange(
                CpuState::Starting as u8,
                CpuState::Online as u8,
                Ordering::Release,
                Ordering::Acquire,
            )
            .map(|_| ())
            .map_err(|_| CpuRegistryError::CpuNotStarting)
    }

    /// Marks a CPU startup attempt as failed.
    pub fn mark_failed(&self, logical_id: usize) -> Result<(), CpuRegistryError> {
        let slot = self.slots.get(logical_id).ok_or(CpuRegistryError::IndexOutOfRange)?;
        slot.state
            .compare_exchange(
                CpuState::Starting as u8,
                CpuState::Failed as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(|_| ())
            .map_err(|_| CpuRegistryError::CpuNotStarting)
    }

    pub fn state(&self, logical_id: usize) -> Option<CpuState> {
        self.slots.get(logical_id).map(|slot| {
            CpuState::from_raw(slot.state.load(Ordering::Acquire))
        })
    }

    pub fn apic_id(&self, logical_id: usize) -> Option<u32> {
        self.slots.get(logical_id).map(|slot| slot.apic_id.load(Ordering::Acquire))
    }

    pub fn online_count(&self) -> usize {
        self.slots.iter().filter(|slot| {
            slot.state.load(Ordering::Acquire) == CpuState::Online as u8
        }).count()
    }

    pub const fn capacity(&self) -> usize { N }

    fn begin_start(&self, logical_id: usize, apic_id: u32) -> Result<(), CpuRegistryError> {
        let slot = self.slots.get(logical_id).ok_or(CpuRegistryError::IndexOutOfRange)?;
        slot.state
            .compare_exchange(
                CpuState::Offline as u8,
                CpuState::Claiming as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| CpuRegistryError::SlotNotOffline)?;
        slot.apic_id.store(apic_id, Ordering::Release);
        slot.state.store(CpuState::Starting as u8, Ordering::Release);
        Ok(())
    }
}

impl<const N: usize> Default for CpuRegistry<N> {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::{CpuRegistry, CpuRegistryError, CpuState, UNKNOWN_APIC_ID};

    #[test]
    fn bsp_registration_publishes_one_online_cpu() {
        let cpus = CpuRegistry::<4>::new();
        assert_eq!(cpus.register_bsp(UNKNOWN_APIC_ID), Ok(()));
        assert_eq!(cpus.state(0), Some(CpuState::Online));
        assert_eq!(cpus.online_count(), 1);
        assert_eq!(cpus.apic_id(0), Some(UNKNOWN_APIC_ID));
    }

    #[test]
    fn ap_lifecycle_is_explicit_and_single_claim() {
        let cpus = CpuRegistry::<4>::new();
        assert_eq!(cpus.claim_ap(1, 7), Ok(()));
        assert_eq!(cpus.state(1), Some(CpuState::Starting));
        assert_eq!(cpus.claim_ap(1, 7), Err(CpuRegistryError::SlotNotOffline));
        assert_eq!(cpus.mark_online(1), Ok(()));
        assert_eq!(cpus.state(1), Some(CpuState::Online));
        assert_eq!(cpus.online_count(), 1);
    }

    #[test]
    fn failed_start_does_not_count_as_online() {
        let cpus = CpuRegistry::<2>::new();
        assert_eq!(cpus.claim_ap(1, 3), Ok(()));
        assert_eq!(cpus.mark_failed(1), Ok(()));
        assert_eq!(cpus.state(1), Some(CpuState::Failed));
        assert_eq!(cpus.online_count(), 0);
    }
}
