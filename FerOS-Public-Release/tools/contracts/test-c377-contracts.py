#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
mb = (R / "kernel/src/boot/mbinfo.rs").read_text()
bm = (R / "kernel/src/boot/bootmap.rs").read_text()
sc = (R / "kernel/src/syscall/mod.rs").read_text()
abi = (R / "system/runtime/fer-rt/src/abi.rs").read_text()
sys = (R / "system/runtime/fer-rt/src/sys.rs").read_text()
gui = (R / "apps/shell/src/main.rs").read_text()
checks = {
    "parser preserva index/base/len/type/reserved/entry_size": "mmap_unknown_entries" in mb and "reserved" in mb and "entry_size" in mb,
    "snapshot limita entradas desconhecidas": "MAX_UNKNOWN: usize = 8" in bm,
    "syscall 47 protegida por CAP_BOOTMAP": "SYS_BOOT_MMAP_UNKNOWN =>" in sc and "c.caps & CAP_BOOTMAP" in sc,
    "ABI Ring 3 declara syscall 47": "SYS_BOOT_MMAP_UNKNOWN: u64 = 47" in abi and "boot_mmap_unknown" in sys,
    "Monitor exibe registro C3.77": "MMAP-C377-UNKNOWN" in gui,
    "política continua sem mapear/alocar": "manter_NAO_MAPEAR_NEM_ALOCAR" in gui,
}
for name, ok in checks.items(): print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()): raise SystemExit(1)
