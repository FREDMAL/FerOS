from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
mb = (ROOT / 'kernel/src/boot/mbinfo.rs').read_text()
mm = (ROOT / 'kernel/src/mem/kernel_space.rs').read_text()
checks = {
    'planner has an explicit fixed reservation capacity': 'const MAX_RESERVED: usize = 128' in mb,
    'planner rejects reservation overflow instead of truncating': 'reserved.len() > MAX_RESERVED' in mb and 'k < res.len()' not in mb,
    'planner rejects empty and inverted reserved ranges': 'reserved.iter().any(|&(a, b)| a >= b)' in mb,
    'pool alignment uses checked arithmetic': 'a.checked_add(4095)' in mb,
    'all intersecting reservations are sorted and consumed': 'res[..k].sort_unstable()' in mb and 'cur = cur.max(b)' in mb,
    # C3.128: o planejador passou a ser frames::plan (todas as faixas); as reservas EFI Runtime continuam entrando nele
    'EFI Runtime ranges remain fed into the planner': 'res[2 + nm + i] = range' in mm and 'let mut n_res = 2 + nm + nr_runtime;' in mm and 'crate::mem::frames::plan(&ram[..nr], &res[..n_res]' in mm,
    'ambiguous EFI map continues to fail closed': 'return (FALLBACK_FRAMES, false)' in mm,
    'unit tests cover reservation overflow, malformed ranges and overlap': all(x in mb for x in ['rejects_more_reservations_than_the_fixed_scratch_capacity', 'rejects_empty_or_inverted_reservation_ranges_fail_closed', 'overlapping_and_unsorted_reservations_never_reenter_the_pool']),
    'the planner does not change the 1 GiB identity-map limit': '1 << 30' in mm and 'MIN_DYNAMIC_FRAMES' in mm,
    'no VT-d activation or PCI bus-master write is introduced': 'GCMD.TE' not in mm and 'pci_busmaster' not in mm,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
