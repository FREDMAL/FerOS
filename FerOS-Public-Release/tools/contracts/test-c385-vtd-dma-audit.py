from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_vtd_dma_audit_c385')
fn = ath[start:]
checks = {
    'VT-d register selectors are read-only': 'sys::vtd_register_read(i as u64)' in fn and 'for i in 0..8usize' in fn,
    'CAP/ECAP state is decoded': 'CAP_DECODE' in fn and 'ECAP_FLAGS' in fn,
    'TE/TES consistency is reported': 'GCMD.TE' in fn and 'GSTS.TES' in fn,
    'Root table and invalidation state are reported': 'ROOT_TABLE' in fn and 'INVALIDATION' in fn,
    'fault flags are reported': 'FAULT_STATUS' in fn and 'FSTS' in fn,
    'global PCI inventory is read-only': 'sys::pci_enum(i)' in fn and 'sys::pci_cfg(b,4)' in fn,
    'QCA6174 is identified': 'sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0)' in fn,
    'report is saved in downloads': '/downloads/wifi-qca6174-vtd-dma-audit-c385.txt' in fn,
    'Settings action is present': 'WIFI_C385_VTD_DMA_AUDIT' in settings,
    'shell state and getter are wired': 'take_wifi_c385_vtd_dma_audit' in shell,
    'main loop dispatch is wired': 'take_wifi_c385_vtd_dma_audit' in main,
    'no PCI/MMIO write path was added': 'pci_cfg_write' not in fn and 'write_volatile' not in fn and 'mmio_map' not in fn,
    'no DMA allocation/publication path was added': 'dma_alloc' not in fn and 'pci_busmaster' not in fn,
    'gate remains closed': 'ainda NÃO autoriza DMA' in fn and 'DMA continua bloqueado' in fn,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
