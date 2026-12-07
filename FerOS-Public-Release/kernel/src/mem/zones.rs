//! Physical memory zone classification for the current x86_64 bootstrap map.
//! Only the first 1 GiB is managed until FerOS installs a wider direct map.

use crate::mem::pmm::PhysRange;
use crate::mem::pmm::PAGE_SIZE;

pub const DMA16_LIMIT: u64 = 16 * 1024 * 1024;
pub const DMA32_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
pub const BOOTSTRAP_PHYS_LIMIT: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryZoneKind {
    Dma16,
    Dma32,
    /// C16: acima de 4 GiB (o pool real do `mem::frames` gere toda a RAM, não só o 1 GiB do boot).
    Normal,
}

impl MemoryZoneKind {
    /// C16: classificação completa (sem o teto do boot) usada pelo pool real.
    pub const fn of(address: u64) -> Self {
        if address < DMA16_LIMIT { Self::Dma16 } else if address < DMA32_LIMIT { Self::Dma32 } else { Self::Normal }
    }

    pub const fn name(self) -> &'static str {
        match self { Self::Dma16 => "DMA16", Self::Dma32 => "DMA32", Self::Normal => "normal" }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ZoneSummary {
    pub dma16_bytes: u64,
    pub dma32_bytes: u64,
    pub ignored_above_bootstrap_bytes: u64,
    /// C16: bytes acima de 4 GiB (só `from_ranges_up_to` com teto acima de 4 GiB preenche).
    pub normal_bytes: u64,
}

impl ZoneSummary {
    /// C16: resumo por zona até `limit` (exclusivo). `u64::MAX` = sem teto (o pool real do `mem::frames`); o resto
    /// acima do teto vai para `ignored_above_bootstrap_bytes`.
    pub fn from_ranges_up_to(ranges: &[PhysRange], limit: u64) -> Self {
        let mut out = Self::default();
        for range in ranges {
            if !range.is_valid() { continue; }
            let start = range.start.div_ceil(PAGE_SIZE) * PAGE_SIZE;
            let end = range.end / PAGE_SIZE * PAGE_SIZE;
            if start >= end { continue; }
            let tracked_end = end.min(limit);
            let add = |lo: u64, hi: u64, slot: &mut u64| {
                let (a, b) = (start.max(lo), tracked_end.min(hi));
                if a < b { *slot = slot.saturating_add(b - a); }
            };
            add(0, DMA16_LIMIT, &mut out.dma16_bytes);
            add(DMA16_LIMIT, DMA32_LIMIT, &mut out.dma32_bytes);
            add(DMA32_LIMIT, u64::MAX, &mut out.normal_bytes);
            if end > limit {
                out.ignored_above_bootstrap_bytes = out.ignored_above_bootstrap_bytes.saturating_add(end - limit.max(start));
            }
        }
        out
    }

    pub const fn total_bytes(&self) -> u64 {
        self.dma16_bytes + self.dma32_bytes + self.normal_bytes
    }

    pub fn from_usable_ranges(ranges: &[PhysRange]) -> Self {
        let mut out = Self::default();
        for range in ranges {
            if !range.is_valid() { continue; }
            let start = (range.start + PAGE_SIZE - 1) / PAGE_SIZE * PAGE_SIZE;
            let end = range.end / PAGE_SIZE * PAGE_SIZE;
            if start >= end { continue; }

            let tracked_end = end.min(BOOTSTRAP_PHYS_LIMIT);
            if start < tracked_end {
                let dma16_end = tracked_end.min(DMA16_LIMIT);
                if start < dma16_end {
                    out.dma16_bytes = out.dma16_bytes.saturating_add(dma16_end - start);
                }
                let dma32_start = start.max(DMA16_LIMIT);
                if dma32_start < tracked_end {
                    out.dma32_bytes = out.dma32_bytes.saturating_add(tracked_end - dma32_start);
                }
            }
            if end > BOOTSTRAP_PHYS_LIMIT {
                out.ignored_above_bootstrap_bytes = out.ignored_above_bootstrap_bytes
                    .saturating_add(end - end.min(BOOTSTRAP_PHYS_LIMIT).max(start));
            }
        }
        out
    }

    pub const fn zone_for_address(address: u64) -> Option<MemoryZoneKind> {
        if address < DMA16_LIMIT { Some(MemoryZoneKind::Dma16) }
        else if address < BOOTSTRAP_PHYS_LIMIT { Some(MemoryZoneKind::Dma32) }
        else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_ranges_at_zone_boundaries() {
        let ranges = [PhysRange::new(0x1000, 32 * 1024 * 1024)];
        let summary = ZoneSummary::from_usable_ranges(&ranges);
        assert_eq!(summary.dma16_bytes, 16 * 1024 * 1024 - 0x1000);
        assert_eq!(summary.dma32_bytes, 16 * 1024 * 1024);
    }

    #[test]
    fn ignores_memory_outside_bootstrap_identity_map() {
        let ranges = [PhysRange::new(900 * 1024 * 1024, 1200 * 1024 * 1024)];
        let summary = ZoneSummary::from_usable_ranges(&ranges);
        assert_eq!(summary.dma32_bytes, 124 * 1024 * 1024);
        assert_eq!(summary.ignored_above_bootstrap_bytes, 176 * 1024 * 1024);
    }

    #[test]
    fn c16_full_ranges_split_into_three_zones() {
        let ranges = [PhysRange::new(0x10_0000, 0x8000_0000), PhysRange::new(0x1_0000_0000, 0x1_4000_0000)];
        let z = ZoneSummary::from_ranges_up_to(&ranges, u64::MAX);
        assert_eq!(z.dma16_bytes, DMA16_LIMIT - 0x10_0000);
        assert_eq!(z.dma32_bytes, 0x8000_0000 - DMA16_LIMIT);
        assert_eq!(z.normal_bytes, 0x4000_0000);
        assert_eq!(z.ignored_above_bootstrap_bytes, 0);
        // com o teto do boot, coincide com o resumo antigo
        assert_eq!(ZoneSummary::from_ranges_up_to(&ranges, BOOTSTRAP_PHYS_LIMIT), ZoneSummary::from_usable_ranges(&ranges));
        assert_eq!(MemoryZoneKind::of(0x1_0000_0000), MemoryZoneKind::Normal);
        assert_eq!(MemoryZoneKind::of(0x0100_0000), MemoryZoneKind::Dma32);
    }
}
