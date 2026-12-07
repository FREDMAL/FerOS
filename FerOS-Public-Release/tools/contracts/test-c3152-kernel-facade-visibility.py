#!/usr/bin/env python3
"""C3.152 -> C14: o kernel nao tem mais fachadas de compatibilidade.

A C3.152 garantia que as fachadas `architecture/` e `subsystems.rs` so
reexportavam com visibilidade de crate. Na estrutura propria (C14) as
fachadas foram removidas: cada subsistema mora num unico modulo canonico.
"""
from pathlib import Path
import re

root = Path(__file__).resolve().parents[2]
src = root / "kernel/src"
checks = {}
checks["sem fachada architecture/"] = not (src / "architecture").exists()
checks["sem fachada subsystems.rs"] = not (src / "subsystems.rs").exists()
checks["sem diretorios NT/BeOS no kernel"] = not any(
    (src / d).exists() for d in ("Ke", "Mm", "Ps", "Ob", "Ex", "HAL", "Io", "Fs", "nt"))
checks["nenhum `#[path]` apontando para a arvore antiga"] = not any(
    re.search(r"#\[path\s*=", p.read_text()) for p in src.rglob("*.rs"))
lib = (src / "lib.rs").read_text()
checks["modulos proprios declarados no lib.rs"] = all(
    re.search(rf"(?m)^pub mod {m};", lib)
    for m in ["arch", "boot", "diag", "fs", "io", "ipc", "irq", "kobj", "mem", "proc", "sched", "sync", "syscall", "platform"])
checks["Object Manager documentado como nao implementado"] = "Object Manager" in (root / "docs/ARCHITECTURE.md").read_text()
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'ERRO'}] {name}")
print(f"Resultado: {sum(checks.values())}/{len(checks)}")
raise SystemExit(0 if all(checks.values()) else 1)
