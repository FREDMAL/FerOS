from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
kernel = (ROOT / 'kernel/src/runtime/mod.rs').read_text()
syscall = (ROOT / 'kernel/src/syscall/mod.rs').read_text()
abi = (ROOT / 'system/runtime/fer-rt/src/abi.rs').read_text()
wrapper = (ROOT / 'system/runtime/fer-rt/src/sys.rs').read_text()
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
start = ath.index('pub fn qca6174_dmar_unit_register_audit_c393')
fn = ath[start:ath.index('/// C3.92', start)]
checks = {
    'new syscall is separately numbered and dispatched': 'SYS_VTD_UNIT_READ: u64 = 50' in syscall and 'SYS_VTD_UNIT_READ => sys_pci' in syscall,
    'unit index and register selector are bounded': 'a[0] > 15 || a[1] > 7' in syscall,
    'kernel validates one DMAR table and checksum': 'dmar.is_some()' in kernel and 'wrapping_add(*b)' in kernel,
    'kernel selects a specific segment-0 DRHD by ACPI order': 'seen == unit_index' in kernel and 'segment == 0' in kernel,
    'kernel restricts reads to the eight fixed register selectors': 'selector { 0 => (0x000u64' in kernel and '_ => return None' in kernel,
    'kernel maps the selected register window read-only': 'map_kernel_ro_2m(map_base)' in kernel and 'read_volatile' in kernel,
    'no writes to VT-d registers are introduced': 'write_volatile' not in kernel[kernel.index('fn vtd_unit_register_read'):kernel.index('fn wall_time', kernel.index('fn vtd_unit_register_read'))],
    'user wrapper uses the new syscall and three arguments': 'SYS_VTD_UNIT_READ' in wrapper and '[unit, selector, &mut value' in wrapper,
    'report reads each DRHD separately': 'for unit in 0..16u64' in fn and 'vtd_unit_register_read(unit, selector)' in fn,
    'report compares TE/TES/RTADDR without changing them': 'GCMD_TE' in fn and 'GSTS_TES' in fn and 'translation_confirmed' in fn,
    'report preserves blocked gate and no firmware/DMA': 'GATE: BLOQUEADO' in fn and 'não enviar firmware' in fn,
    'C3.93 snapshot reader remains in source and C3.94 decode is wired in UI': 'pub fn qca6174_dmar_unit_register_audit_c393' in ath and 'decodificar capacidades VT-d (C3.94)' in settings and 'qca6174_dmar_capability_decode_c394' in main,
}
for label, ok in checks.items(): print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
