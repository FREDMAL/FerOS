from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_pci_read_coverage_audit_c390')
fn = ath[start:ath.index('/// C3.89 — planejamento seco', start)]
checks = {
    'reads VT-d registers through read-only syscall': 'sys::vtd_register_read(i as u64)' in fn,
    'enumerates PCI identities without widening whitelist': 'sys::pci_enum(i)' in fn and 'sem ampliar whitelist' in fn,
    'reads only COMMAND config field': 'sys::pci_cfg(bdf, 4)' in fn and 'pci_cfg_write' not in fn,
    'separates EACCES from other errors': 'cmd == -13' in fn and 'other_errors' in fn,
    'records every denied BDF': 'denied_list.push' in fn and 'READ_GAP:' in fn,
    'records active DMA devices for preservation': 'active_list.push' in fn and 'PRESERVE_ACTIVE:' in fn,
    'distinguishes bridges from other functions': 'bm_on_bridges' in fn and 'bm_on_endpoints' in fn,
    'checks QCA6174 bus-master remains off': 'athcore::VENDOR' in fn and 'qca_bus_master == Some(false)' in fn,
    'blocks when inventory coverage is incomplete': 'inventory_complete = total > 0 && bm_unknown == 0' in fn,
    'does not allocate, publish, or enable hardware': 'dma_alloc' not in fn and 'write_volatile' not in fn and 'RTADDR/GCMD/CCMD' in fn,
    'preserves active bridges and endpoints': 'PRESERVACAO:' in fn and 'não podem ser desligados' in fn,
    'writes C3.90 report': '/downloads/wifi-qca6174-pci-read-coverage-c390.txt' in fn,
    'settings action retains successor diagnostic card': 'C3.94' in settings and 'WIFI_C389_ROOT_CONTEXT_PLAN' in settings,
    'main dispatches C3.94 decoder while C3.90 function remains available': 'qca6174_dmar_capability_decode_c394' in main and 'qca6174_pci_read_coverage_audit_c390' in ath,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
