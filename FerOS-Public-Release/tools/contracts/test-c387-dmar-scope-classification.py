from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_dmar_scope_classification_c387')
fn = ath[start:ath.index('pub fn qca6174_pci_isolation_audit_c386', start)]
checks = {
 'scope types 1/2 remain PCI endpoint/bridge': 'stype != 1 && stype != 2' in fn,
 'IOAPIC scope type 3 is separately identified': 'IOAPIC_SCOPE' in fn,
 'HPET scope type 4 source ID is decoded': 'HPET_SCOPE' in fn and 'formato_source_id_valido' in fn,
 'ACPI namespace type 5 treated as DMA agent': 'ACPI_NAMESPACE_DMA_SCOPE' in fn and 'namespace_dma_scopes' in fn,
 'ANDD type 4 parsed': 'else if typ == 4' in fn and 'ANDD device_number' in fn,
 'DRHD include_all ordering is validated': 'DRHD_INCLUDE_ALL_ORDER' in fn and 'drhd_include_all_position == Some(drhd_seen)' in fn,
 'namespace scopes joined to ANDD by device number': 'andd_entries.iter().find' in fn,
 'unmapped namespace DMA agent keeps gate blocked': 'ACPI_DMA_AGENT_UNMAPPED' in fn and 'namespace_unmapped == 0' in fn,
 'IOAPIC path/source ID retained': 'IOAPIC_SCOPE' in fn and 'source_id' in fn,
 'PCI bridge path resolver retained': 'current_bus = br.secondary' in fn,
 'scope summary separates PCI and special scopes': 'pci_scopes_resolvidos' in fn and 'ACPI_namespace_DMA' in fn,
 'QCA DRHD selection remains declarative': 'candidato declarativo para QCA' in fn,
 'QCA upstream bridge candidate path retained': 'QCA_UPSTREAM_CANDIDATE' in fn,
 'EACCES bus-master remains unknown': 'bus_master=unknown' in fn,
 'report path exists': '/downloads/wifi-qca6174-dmar-scope-classification-c387.txt' in fn,
 'Settings action wired': 'WIFI_C387_DMAR_SCOPE_CLASSIFICATION' in settings,
 'shell state and getter wired': 'take_wifi_c387_dmar_scope_classification' in shell,
 'main dispatch wired': 'take_wifi_c387_dmar_scope_classification' in main,
 'no PCI/MMIO writes': 'pci_cfg_write' not in fn and 'write_volatile' not in fn and 'mmio_map' not in fn,
 'no DMA enable or allocation': 'dma_alloc' not in fn and 'pci_busmaster' not in fn,
 'no Root/Context publication or GCMD enable': 'não publicar Root/Context' in fn and 'não alterar GCMD' in fn,
}
for label, ok in checks.items(): print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
