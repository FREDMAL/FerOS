from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_global_context_table_plan_c389')
fn = ath[start:ath.index('/// C3.87 — classificação dos scopes ACPI DMAR', start)]
checks = {
    'reads all VT-d registers through read-only syscall': 'sys::vtd_register_read(i as u64)' in fn,
    'requires VT-d translation off and RTADDR zero': 'translation_off' in fn and 'rtaddr_zero' in fn,
    'checks 48-bit adjusted width capability': 'aw48_supported' in fn and '1 << 2' in fn,
    'enumerates PCI functions and records buses': 'sys::pci_enum(i)' in fn and 'buses[bus as usize] = true' in fn,
    'reads COMMAND but does not write PCI config': 'sys::pci_cfg(bdf, 4)' in fn and 'pci_cfg_write' not in fn,
    'counts active/off/unknown bus-master states': 'bm_on' in fn and 'bm_off' in fn and 'bm_unknown' in fn,
    'identifies QCA6174 and requires bus-master off': 'athcore::VENDOR' in fn and 'qca_bus_master == Some(false)' in fn,
    'computes root and context table capacity only': 'root_table_bytes' in fn and 'context_table_bytes' in fn and 'context_pages' in fn,
    'does not allocate or write table entries': 'dma_alloc' not in fn and 'write_volatile' not in fn and 'ptr::write' not in fn,
    'does not publish VT-d or enable DMA': 'RTADDR/GCMD/CCMD' in fn and 'bus-master, CE' in fn,
    'preserves existing active DMA endpoints': 'devem continuar' in fn and 'PRESERVATION' in fn,
    'reports blocked gate and pending global mappings': 'PLAN_GATE:' in fn and 'PENDENCIAS:' in fn,
    'writes expected report path': '/downloads/wifi-qca6174-root-context-plan-c389.txt' in fn,
    'settings card and action wired': 'WIFI_C389_ROOT_CONTEXT_PLAN' in settings,
    'shell state, initialization and getter wired': 'wifi_c389_root_context_plan: bool' in shell and 'take_wifi_c389_root_context_plan' in shell,
    'existing card now dispatches C3.94 capability decoder': 'take_wifi_c389_root_context_plan' in main and 'qca6174_dmar_capability_decode_c394' in main,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
