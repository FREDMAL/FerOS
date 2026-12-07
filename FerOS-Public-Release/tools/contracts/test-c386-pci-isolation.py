from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_pci_isolation_audit_c386')
fn = ath[start:ath.index('/// C3.85 — auditoria integrada', start)]
checks = {
    'PCI inventory uses read-only SYS_PCI_ENUM': 'sys::pci_enum(i)' in fn,
    'COMMAND reads remain whitelist-mediated': 'sys::pci_cfg(bdf, 4)' in fn and 'EACCES_POLICY' in fn,
    'PCI bridges are classified separately': 'class == 0x0604' in fn and 'BRIDGE_FORWARDING_ATIVO' in fn,
    'bridge bus ranges are validated': 'primary == (d.bdf >> 8) as u8' in fn and 'secondary <= subordinate' in fn,
    'QCA upstream bridge candidates are correlated': 'QCA_UPSTREAM_CANDIDATE' in fn,
    'DMAR DRHD and RMRR are parsed': 'is_drhd' in fn and 'is_rmrr' in fn and 'DRHD_SUMMARY' not in fn,
    'DMAR scopes resolve through enumerated PCI identities': 'devices.iter().find(|d| d.bdf == bdf)' in fn,
    'unresolved bridge hops fail closed': 'caminho não presumido' in fn and 'scopes_unresolved' in fn,
    'active endpoints and bridges are separated': 'bm_endpoints' in fn and 'bm_bridges' in fn,
    'unknown command state is not treated as false': 'bus_master=unknown' in fn,
    'report path is present': '/downloads/wifi-qca6174-pci-isolation-c386.txt' in fn,
    'Settings action is wired': 'WIFI_C386_PCI_ISOLATION_AUDIT' in settings,
    'shell state/getter is wired': 'take_wifi_c386_pci_isolation_audit' in shell,
    'main dispatch is wired': 'take_wifi_c386_pci_isolation_audit' in main,
    'no PCI/MMIO writes were added': 'pci_cfg_write' not in fn and 'write_volatile' not in fn and 'mmio_map' not in fn,
    'no DMA allocation or bus-master action was added': 'dma_alloc' not in fn and 'pci_busmaster' not in fn,
    'gate remains closed': 'GATE: BLOQUEADO' in fn and 'não publicar Root/Context' in fn,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
