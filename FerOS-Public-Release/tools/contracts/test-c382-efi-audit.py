from pathlib import Path
r=Path(__file__).resolve().parents[2]
mb=(r/'kernel/src/boot/mbinfo.rs').read_text()
main=(r/'kernel/src/init/mod.rs').read_text()
gui=(r/'apps/shell/src/main.rs').read_text()
checks={
 'EFI tag 17 and boot-services tag 18': 'const TAG_EFI_MMAP: u32 = 17;' in mb and 'const TAG_EFI_BS: u32 = 18;' in mb,
 'bounded EFI descriptor stride': 'stride < 40 || stride > 4096' in mb,
 'checked physical arithmetic': 'pages.checked_mul(4096).and_then(|bytes| start.checked_add(bytes))' in mb,
 'target overlap logic': 'start < te && target_start < end' in mb,
 'kernel serial reporting': '[EFI-C384]' in main,
 'unknown area remains blocked': 'manter faixa 0x8bcde000..0x8bede000 BLOQUEADA' in main,
 'single unknown entry report loop': gui.count('let mut unknown_ordinal = 0u32;') == 1,
}
for k,v in checks.items(): print(('OK' if v else 'FAIL'),k)
assert all(checks.values())
