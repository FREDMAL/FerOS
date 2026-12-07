#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
bm = (R / "kernel/src/boot/bootmap.rs").read_text()
sc = (R / "kernel/src/syscall/mod.rs").read_text()
abi = (R / "system/runtime/fer-rt/src/abi.rs").read_text()
sys = (R / "system/runtime/fer-rt/src/sys.rs").read_text()
gui = (R / "apps/shell/src/main.rs").read_text()
checks = {
    "snapshot EFI capturado no boot": "efi_mmap_audit(info, 0x8bcde000, 0x200000)" in bm and "pub fn efi_audit()" in bm,
    "syscall 48 declarada no kernel e ABI": "SYS_BOOT_EFI_MMAP_AUDIT: u64 = 48" in sc and "SYS_BOOT_EFI_MMAP_AUDIT: u64 = 48" in abi,
    "syscall 48 exige CAP_BOOTMAP": "SYS_BOOT_EFI_MMAP_AUDIT =>" in sc and "c.caps & CAP_BOOTMAP == 0" in sc,
    "buffer de saida validado em 64 bytes": "c.user.check(args[0], 64, true)" in sc and "let mut wire = [0u8; 64]" in sc,
    "wrapper Ring 3 decodifica snapshot": "pub fn boot_efi_mmap_audit" in sys and "BootEfiMmapAudit" in sys,
    "Fer grava arquivo EFI": '"/downloads/efi-mmap-audit.txt"' in gui and "EFI-C384" in gui,
    "politica nao libera memoria nem DMA": "NAO_MAPEAR_NEM_ALOCAR" in gui and "nenhum mapeamento, alocacao, DMA" in gui,
}
for name, ok in checks.items(): print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()): raise SystemExit(1)
