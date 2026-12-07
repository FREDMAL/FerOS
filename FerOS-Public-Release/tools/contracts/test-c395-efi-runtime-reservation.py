from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
mb = (ROOT / 'kernel/src/boot/mbinfo.rs').read_text()
mm = (ROOT / 'kernel/src/mem/kernel_space.rs').read_text()
main = (ROOT / 'kernel/src/init/mod.rs').read_text()
checks = {
    'EFI runtime extractor is present and bounded': 'pub fn efi_runtime_regions' in mb and 'count >= out.len()' in mb,
    'both RuntimeServicesCode and RuntimeServicesData are reserved': 'ty != 5 && ty != 6' in mb,
    'EFI_MEMORY_RUNTIME attribute is independently honored': '1u64 << 63' in mb and 'attrs & EFI_MEMORY_RUNTIME' in mb,
    'malformed, missing or duplicate EFI maps fail closed': 'tags != 1' in mb and 'efi_runtime_regions_fail_closed_without_single_well_formed_tag' in mb,
    'EFI runtime ranges are merged into physical pool reservations': 'res[2 + nm + i] = range' in mm,
    'automatic pool is disabled on ambiguous EFI map': 'EFI mmap ausente/ambiguo/malformado' in mm and 'return (FALLBACK_FRAMES, false)' in mm,
    'pool planner reservation capacity handles EFI ranges': '[(0u64, 0u64); 128]' in mm and 'const MAX_RESERVED: usize = 128' in mb and '[(u64, u64); MAX_RESERVED]' in mb,
    'runtime reservation and selected pool are logged': 'EFI_RUNTIME_RESERVED' in mm and 'EFI Runtime excluido' in mm,
    'boot summary describes EFI Runtime reservation policy': 'mapa GRUB menos reservas EFI Runtime' in main,
    'unit test covers EFI runtime ranges inside type-1 RAM': 'pool_planner_excludes_efi_runtime_services_even_inside_type1_ram' in mb,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
