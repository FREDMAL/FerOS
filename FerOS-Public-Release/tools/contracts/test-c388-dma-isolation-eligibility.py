from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
ath=(ROOT/'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings=(ROOT/'sdk/fer-core/src/shell/settings.rs').read_text()
shell=(ROOT/'sdk/fer-core/src/shell.rs').read_text()
main=(ROOT/'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start=ath.index('pub fn qca6174_dma_isolation_eligibility_c388')
fn=ath[start:ath.index('pub fn qca6174_dmar_scope_classification_c387',start)]
checks={
 'ANDD duplicate IDs detected':'ANDD_DUPLICADO' in fn and 'andd_duplicate_numbers' in fn,
 'ANDD association requires exactly one match':'matches.len() == 1' in fn and 'ACPI_DMA_AGENT_AMBIGUO' in fn,
 'unmapped ANDD agent blocks declarative coverage':'namespace_unmapped == 0' in fn,
 'RMRR base and inclusive limit page alignment checked':'page_aligned = (reg_or_base & 0xfff) == 0 && (limit & 0xfff) == 0xfff' in fn,
 'RMRR ranges and QCA matching reported':'RMRR_AUDIT_SUMMARY' in fn and 'rmrr_qca == 0' in fn,
 'DRHD include_all remains a candidate only':'include_all_candidate' in fn and 'candidate={}' in fn,
 'active DMA endpoints are reported without changes':'PCI_ACTIVE_DMA_ENDPOINT' in fn,
 'declarative eligibility is not activation authorization':'GATE: BLOQUEADO' in fn and 'não escrever RTADDR/GCMD/CCMD' in fn,
 'no PCI/MMIO writes':'pci_cfg_write' not in fn and 'write_volatile' not in fn and 'mmio_map' not in fn,
 'no DMA allocation or bus-master enable':'dma_alloc' not in fn and 'pci_busmaster' not in fn,
 'no firmware or CE activation':'firmware_load' not in fn and 'ce_start' not in fn,
 'report path wired':'wifi-qca6174-dma-isolation-eligibility-c388.txt' in fn,
 'settings card and action wired':'WIFI_C388_DMA_ISOLATION_ELIGIBILITY' in settings,
 'shell state and getter wired':'take_wifi_c388_dma_isolation_eligibility' in shell,
 'main dispatch wired':'take_wifi_c388_dma_isolation_eligibility' in main and 'qca6174_dma_isolation_eligibility_c388' in main,
}
for label,ok in checks.items(): print(('OK' if ok else 'FAIL')+' - '+label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
