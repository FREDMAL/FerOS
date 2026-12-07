#!/usr/bin/env python3
from pathlib import Path
import re

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
syscall = (root / 'kernel/src/syscall/mod.rs').read_text()
tree = (root / 'kernel/src/proc/tree.rs').read_text()
user = (root / 'kernel/src/syscall/user.S').read_text()
main = (root / 'kernel/src/init/mod.rs').read_text()
checks = []
def check(name, ok):
    checks.append((name, bool(ok)))

check('CAP_APP_SURFACE continua no bit 10', bool(re.search(r'CAP_APP_SURFACE:\s*u32\s*=\s*1\s*<<\s*10', syscall)))
check('CAP_MASK inclui CAP_APP_SURFACE', 'CAP_APP_SURFACE' in tree.split('pub const CAP_MASK:',1)[1].split(';',1)[0])
# C17: a sonda passou a usar o bit 12 (4096): o 11 virou CAP_BLOCK
check('sonda Ring 3 testa um bit reservado (11 ate a C16, 12 desde a C17)', ('mov $2048, %esi' in user and 'bit 11' in user) or ('mov $4096, %esi' in user and 'bit 12' in user))
check('sonda antiga nao testa 1024 como bit desconhecido', 'mov $1024, %esi                 /* bit 10: capability que nao existe' not in user)
# C17: o bit 11 virou CAP_BLOCK (Instalador); o bit reservado do teste passou a ser o 12
check('teste unitario usa bit reservado (11 ate a C16, 12 desde a C17)', 'check_spawn(&p, 1 << 11, 0)' in tree or 'check_spawn(&p, 1 << 12, 0)' in tree)
check('teste unitario nao marca bit 10 como desconhecido', 'check_spawn(&p, 1 << 10, 0)' not in tree)
check('GUI continua protegida por autotestes ou force explicito', 'if ok == total || force_gui' in main)
for name, ok in checks:
    print(f"[{'OK' if ok else 'FALHOU'}] {name}")
print(f"Resultado: {sum(ok for _,ok in checks)}/{len(checks)}")
raise SystemExit(0 if all(ok for _,ok in checks) else 1)
