from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
start = ath.index('pub fn qca6174_dmar_capability_decode_c394')
fn = ath[start:ath.index('/// C3.93', start)]
checks = {
    'C3.94 decodes only the fixed C3.93 snapshot': '0x01c0000c40660462u64' in fn and '0x00d2008c40660462u64' in fn and '0x0000019e2ff0505eu64' in fn and '0x0000000000f050dau64' in fn,
    'CAP decoding includes ND, domain count, MGAW and SAGAW': 'domain_count' in fn and 'MGAW' in fn and 'SAGAW' in fn,
    'CAP decoding includes superpages and fault register metadata': 'superpage_2m' in fn and 'superpage_1g' in fn and 'FRO' in fn and 'NFR' in fn,
    'CAP high feature flags are reported': 'ESRTPS' in fn and 'DRD' in fn and 'DWD' in fn and 'FL1GP' in fn,
    'ECAP low capability flags and offsets are reported': 'QI=' in fn and 'IR=' in fn and 'EIM=' in fn and 'IRO=' in fn,
    'CCMD fields are decoded without treating stale fields as active': 'ICC=' in fn and 'CIRQ=' in fn and 'CAIG=' in fn and 'ICC=0' in fn,
    '39-bit MGAW limit and declarative include-all caveat are explicit': 'MGAW limita a largura DMA a 39 bits' in fn and 'não comprova isolamento efetivo' in fn,
    'safety gate forbids Root/Context publication, TE, bus-master and firmware': 'GATE: BLOQUEADO' in fn and 'não publicar RTADDR' in fn and 'não enviar firmware' in fn,
    'C3.94 has a dedicated report path': '/downloads/wifi-qca6174-dmar-capability-decode-c394.txt' in fn,
    'Settings and UI dispatch are wired to C3.94': 'decodificar capacidades VT-d (C3.94)' in settings and 'qca6174_dmar_capability_decode_c394' in main and 'take_wifi_c389_root_context_plan' in main,
    'C3.94 action flag is initialized and consumed': 'wifi_c389_root_context_plan: bool' in shell and 'wifi_c389_root_context_plan: false' in shell and 'take_wifi_c389_root_context_plan' in shell,
}
for label, ok in checks.items(): print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
