//! Perfil de transporte PCIe/Copy Engine do QCA6174 baseado no ath10k/pci.c.
//! Dados de planejamento somente: esta tabela NÃO programa hardware nem habilita DMA.
use alloc::{format, string::String, vec::Vec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostCe {
    pub id: u8,
    pub role: &'static str,
    pub src_entries: u16,
    pub src_max: u16,
    pub dst_entries: u16,
    pub flags: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetCe {
    pub id: u8,
    pub direction: &'static str,
    pub entries: u16,
    pub max_bytes: u16,
}

// flags: bit 3 = DIS_INTR; bit 4 = POLL. Os tamanhos seguem pci_host_ce_config_wlan.
pub const HOST: [HostCe; 8] = [
    HostCe { id: 0, role: "HTC host->target", src_entries: 16, src_max: 256, dst_entries: 0, flags: 0 },
    HostCe { id: 1, role: "HTC/HTT target->host", src_entries: 0, src_max: 2048, dst_entries: 512, flags: 0 },
    HostCe { id: 2, role: "WMI target->host", src_entries: 0, src_max: 2048, dst_entries: 128, flags: 0 },
    HostCe { id: 3, role: "WMI host->target", src_entries: 32, src_max: 2048, dst_entries: 0, flags: 0 },
    HostCe { id: 4, role: "HTT host->target", src_entries: 8192, src_max: 256, dst_entries: 0, flags: 8 },
    // QCA6174 override: host-side CE5 RX is disabled; target-side CE5 is OUT, 32 x 2048.
    HostCe { id: 5, role: "QCA6174 override (host RX desativado)", src_entries: 0, src_max: 0, dst_entries: 0, flags: 0 },
    HostCe { id: 6, role: "target autonomous HIF memcpy", src_entries: 0, src_max: 0, dst_entries: 0, flags: 0 },
    HostCe { id: 7, role: "diagnostic window BMI (polling)", src_entries: 2, src_max: 2048, dst_entries: 2, flags: 16 },
];

pub const TARGET: [TargetCe; 8] = [
    TargetCe { id: 0, direction: "OUT", entries: 32, max_bytes: 256 },
    TargetCe { id: 1, direction: "IN", entries: 32, max_bytes: 2048 },
    TargetCe { id: 2, direction: "IN", entries: 64, max_bytes: 2048 },
    TargetCe { id: 3, direction: "OUT", entries: 32, max_bytes: 2048 },
    TargetCe { id: 4, direction: "OUT", entries: 256, max_bytes: 256 },
    TargetCe { id: 5, direction: "OUT", entries: 32, max_bytes: 2048 },
    TargetCe { id: 6, direction: "INOUT", entries: 32, max_bytes: 4096 },
    TargetCe { id: 7, direction: "HOST_ONLY", entries: 0, max_bytes: 0 },
];

pub const SERVICE_MAP: [(&'static str, &'static str, u8); 6] = [
    ("WMI data/control", "OUT", 3), ("WMI data/control", "IN", 2),
    ("reserved control", "OUT", 0), ("reserved control", "IN", 1),
    ("HTT data", "OUT", 4), ("HTT data", "IN", 5),
];

/// Piso parcial C3.46: descritores conservadores + buffers RX + buffers de diagnóstico.
/// Não representa o tamanho completo da arena porque não inclui buffers TX.
pub fn host_memory_floor() -> usize {
    let desc = HOST.iter().map(|c| (c.src_entries as usize + c.dst_entries as usize) * 16).sum::<usize>();
    let rx = HOST.iter().map(|c| c.dst_entries as usize * c.src_max as usize).sum::<usize>();
    let diag = 2usize * 2048;
    desc + rx + diag
}

/// C3.47 — layout CPU-only da arena DMA. Cada regiao comeca em pagina de 4 KiB.
/// Este plano nao aloca memoria fisica, nao cria mapeamentos e nao publica filas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region { pub ce: u8, pub kind: &'static str, pub offset: usize, pub bytes: usize }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmaPlan { pub regions: Vec<Region>, pub used_bytes: usize, pub recommended_bytes: usize, pub host_floor_bytes: usize }
const DMA_ALIGN: usize = 4096;
const DESC_BYTES: usize = 8;
fn align_up(v: usize, a: usize) -> Option<usize> { v.checked_add(a - 1).map(|x| x & !(a - 1)) }

pub fn dma_plan() -> Result<DmaPlan, &'static str> {
    let mut regions = Vec::new();
    let mut cursor = 0usize;
    for c in HOST {
        for (kind, count, elem) in [
            ("src_desc", c.src_entries as usize, DESC_BYTES),
            ("dst_desc", c.dst_entries as usize, DESC_BYTES),
            ("tx_buffers", c.src_entries as usize, c.src_max as usize),
            ("rx_buffers", c.dst_entries as usize, c.src_max as usize),
        ] {
            if count == 0 || elem == 0 { continue; }
            cursor = align_up(cursor, DMA_ALIGN).ok_or("overflow no alinhamento DMA")?;
            let bytes = count.checked_mul(elem).ok_or("overflow no tamanho da regiao DMA")?;
            regions.push(Region { ce: c.id, kind, offset: cursor, bytes });
            cursor = cursor.checked_add(bytes).ok_or("overflow no fim da regiao DMA")?;
        }
    }
    let used_bytes = align_up(cursor, DMA_ALIGN).ok_or("overflow no tamanho final DMA")?;
    let recommended_bytes = align_up(used_bytes.checked_mul(5).ok_or("overflow na margem")? / 4, DMA_ALIGN)
        .ok_or("overflow na recomendacao DMA")?;
    Ok(DmaPlan { regions, used_bytes, recommended_bytes, host_floor_bytes: host_memory_floor() })
}

pub fn dma_plan_report() -> Vec<String> {
    let mut out = Vec::new();
    out.push("C3.47 layout DMA QCA6174 — SOMENTE PLANEJAMENTO EM RAM; sem alocacao fisica, PCI, MMIO, reset, bus-master ou DMA".into());
    match dma_plan() {
        Ok(plan) => {
            for r in &plan.regions { out.push(format!("CE{} {} offset={:#x} bytes={} end={:#x}", r.ce, r.kind, r.offset, r.bytes, r.offset + r.bytes)); }
            out.push(format!("piso_parcial_c346={} bytes (descritores conservadores + RX + diagnostico; sem TX)", plan.host_floor_bytes));
            out.push(format!("arena_layout_usada={} bytes ({} centesimos de MiB)", plan.used_bytes, plan.used_bytes * 100 / 1048576));
            out.push(format!("arena_recomendada_com_25pct={} bytes ({} centesimos de MiB)", plan.recommended_bytes, plan.recommended_bytes * 100 / 1048576));
            out.push("validacao: regioes alinhadas em 4 KiB, sem sobreposicao e dentro do tamanho calculado".into());
        }
        Err(e) => out.push(format!("ERRO no plano DMA: {}", e)),
    }
    out.push("C3.47 concluida: planejamento CPU-only; nenhum endereco fisico foi escolhido e nenhuma fila foi publicada".into());
    out
}

pub fn report(previous_arena_bytes: usize) -> Vec<String> {
    let mut out = Vec::new();
    out.push("C3.46 perfil de transporte QCA6174 derivado do ath10k/pci.c; SOMENTE PLANEJAMENTO, nenhuma escrita PCI/MMIO/DMA".into());
    out.push("Host CE: src_entries/src_max/dst_entries; flags bit3=DIS_INTR bit4=POLL".into());
    for c in HOST {
        out.push(format!("CE{} host role={} src={}x{} dst={} flags={:#04x}", c.id, c.role, c.src_entries, c.src_max, c.dst_entries, c.flags));
    }
    out.push("Target CE: direcao/entries/max_bytes (tabela enviada ao firmware pelo driver de referencia)".into());
    for c in TARGET { out.push(format!("CE{} target dir={} entries={} max_bytes={}", c.id, c.direction, c.entries, c.max_bytes)); }
    out.push("QCA6174 override CE5: desabilita RX host-side; target CE5 permanece OUT 32x2048".into());
    for (svc, dir, ce) in SERVICE_MAP { out.push(format!("service={} dir={} -> CE{}", svc, dir, ce)); }
    let need = host_memory_floor();
    out.push(format!("estimativa minima conservadora para descritores+buffers RX+diag: {} bytes", need));
    out.push(format!("arena C3.40 conhecida: {} bytes; suficiente={}", previous_arena_bytes, previous_arena_bytes >= need));
    out.push("C3.41 antiga (CE0=16, CE1=32) nao representa o perfil completo ath10k; nao reutilizar como configuracao final".into());
    out.push("CE7 e janela diagnostica/BMI por polling; nao confundir com CE7 target WLAN, que e HOST_ONLY".into());
    out.push("C3.46 concluida: perfil validado estaticamente; sem reset, sem bus-master, sem CE MMIO, sem publicar filas e sem firmware".into());
    out
}

pub fn validate() -> Result<(), &'static str> {
    if HOST.len() != 8 || TARGET.len() != 8 { return Err("contagem CE invalida"); }
    for i in 0..8 {
        if HOST[i].id as usize != i || TARGET[i].id as usize != i { return Err("IDs CE fora de ordem"); }
        if HOST[i].src_entries != 0 && !HOST[i].src_entries.is_power_of_two() { return Err("anel SRC nao potencia de dois"); }
        if HOST[i].dst_entries != 0 && !HOST[i].dst_entries.is_power_of_two() { return Err("anel DST nao potencia de dois"); }
    }
    if HOST[5].dst_entries != 0 || TARGET[5].direction != "OUT" || TARGET[5].entries != 32 { return Err("override CE5 QCA6174 inconsistente"); }
    if HOST[7].src_entries != 2 || HOST[7].dst_entries != 2 || TARGET[7].direction != "HOST_ONLY" { return Err("CE7 diagnostico inconsistente"); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn qca6174_host_profile_matches_reference() {
        assert_eq!(HOST[0].src_entries, 16);
        assert_eq!(HOST[1].dst_entries, 512);
        assert_eq!(HOST[2].dst_entries, 128);
        assert_eq!(HOST[3].src_entries, 32);
        assert_eq!(HOST[4].src_entries, 8192);
        assert_eq!(HOST[5].dst_entries, 0);
        assert_eq!(HOST[7].src_entries, 2);
    }
    #[test] fn target_and_override_match_reference() {
        assert_eq!(TARGET[1].entries, 32);
        assert_eq!(TARGET[4].entries, 256);
        assert_eq!(TARGET[5].direction, "OUT");
        assert_eq!(TARGET[6].direction, "INOUT");
        assert_eq!(TARGET[7].direction, "HOST_ONLY");
        assert!(validate().is_ok());
    }
    #[test] fn c340_arena_is_not_enough_for_full_profile() {
        assert!(host_memory_floor() > 256 * 1024);
    }
    #[test] fn c347_plan_accounts_for_tx_and_rx_and_aligns_regions() {
        let p = dma_plan().unwrap();
        assert!(p.used_bytes > p.host_floor_bytes);
        assert!(p.recommended_bytes >= p.used_bytes);
        for r in &p.regions { assert_eq!(r.offset % DMA_ALIGN, 0); assert!(r.bytes > 0); }
        for (i, a) in p.regions.iter().enumerate() {
            for b in p.regions.iter().skip(i + 1) {
                assert!(a.offset + a.bytes <= b.offset || b.offset + b.bytes <= a.offset);
            }
        }
    }
    #[test] fn c347_plan_includes_qca6174_full_size_ce4_and_ce1_rx() {
        let p = dma_plan().unwrap();
        assert!(p.regions.iter().any(|r| r.ce == 4 && r.kind == "tx_buffers" && r.bytes == 8192 * 256));
        assert!(p.regions.iter().any(|r| r.ce == 1 && r.kind == "rx_buffers" && r.bytes == 512 * 2048));
    }
}
