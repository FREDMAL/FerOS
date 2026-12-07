#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
bootmap = (root / "kernel/src/boot/bootmap.rs").read_text()
syscall = (root / "kernel/src/syscall/mod.rs").read_text()
abi = (root / "system/runtime/fer-rt/src/abi.rs").read_text()
wrapper = (root / "system/runtime/fer-rt/src/sys.rs").read_text()
monitor = (root / "apps/shell/src/main.rs").read_text()
doc = (root / "docs/legacy/md/ETAPA-C3.76-MONITOR-MMAP-C375.md").read_text()
checks = {
    "snapshot preserva auditoria C3.75": "pub fn audit() -> Audit" in bootmap and "mmap_audit(info)" in bootmap,
    "syscall 46 protegida por CAP_BOOTMAP": "SYS_BOOT_MMAP_AUDIT" in syscall and "c.caps & CAP_BOOTMAP == 0" in syscall,
    "ABI Ring 3 declara syscall 46": "SYS_BOOT_MMAP_AUDIT: u64 = 46" in abi and "pub fn boot_mmap_audit" in wrapper,
    "Monitor grava metadados C3.75": "MMAP-C375:" in monitor and "boot_mmap_audit" in monitor,
    "sem acesso físico ou ativação DMA": "não concede acesso a endereços físicos" in doc and "DMA" in doc,
}
for name, ok in checks.items(): print(("OK" if ok else "FALHA") + " - " + name)
raise SystemExit(0 if all(checks.values()) else 1)
