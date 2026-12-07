#!/usr/bin/env python3
"""C3.138 -> C14: namespaces arquiteturais do kernel.

A C3.138 criou a fachada `architecture/` (modelo BeOS) sobre os diretorios
NT. Na estrutura propria (C14) cada namespace e um modulo canonico do kernel.
"""
from pathlib import Path
import sys
ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "kernel" / "src"
# namespace C3.138 -> modulo canonico C14
required = {
    "platform": "platform/mod.rs", "scheduler": "sched/mod.rs", "team": "proc/group/mod.rs",
    "ipc": "ipc/mod.rs", "memory": "mem/mod.rs", "io": "io/mod.rs", "filesystem": "fs/mod.rs",
    "drivers": "ring0/drivers/mod.rs", "diagnostics": "diag/mod.rs", "object": "kobj/mod.rs",
}
errors = []
for ns, rel in required.items():
    if not (SRC / rel).is_file(): errors.append(f"faltando namespace {ns}: {rel}")
lib = (SRC / "lib.rs").read_text(); init = (SRC / "init/mod.rs").read_text()
sched = (SRC / "sched/engine.rs").read_text(); process = (SRC / "proc/task.rs").read_text()
ipc = (SRC / "ipc/messages.rs").read_text(); sched_mod = (SRC / "sched/mod.rs").read_text()
ipc_mod = (SRC / "ipc/mod.rs").read_text(); arch_doc = (ROOT / "docs/ARCHITECTURE.md").read_text()
checks = {
 "lib.rs registra a estrutura propria": all(f"pub mod {m};" in lib for m in ("platform", "fs", "io", "kobj", "proc", "sched", "ipc", "syscall")),
 "sequencia de boot no modulo init": "pub fn kernel_main(" in init,
 "scheduler canonico unico": sched_mod.count("pub mod engine;") == 1,
 "processo canonico unico": (SRC / "proc/mod.rs").read_text().count("pub mod task;") == 1,
 "thread model existente": "THREAD_CODES" in process and "threads" in sched,
 "IPC canonico unico": ipc_mod.count("pub mod messages;") == 1,
 "media nao decodifica codecs em Ring 0": "NÃO decodifica codecs em Ring 0" in arch_doc,
 "FerMedia userland preservado": (ROOT / "system/runtime/media/fermedia/Cargo.toml").is_file(),
 "media-svc preservado": (ROOT / "system/services/media-svc/Cargo.toml").is_file(),
 "UserCtx existente preservado": "pub struct UserCtx" in process,
 "layout IPC existente preservado": "WIRE_SIZE" in ipc,
}
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'FAIL'}] {name}")
    if not ok: errors.append(name)
if errors:
    print("\n".join(errors)); print(f"\nC3.138/C14: {len(errors)} falha(s)"); sys.exit(1)
print(f"\nC3.138/C14: {len(required)} namespaces e {len(checks)} contratos verificados.")
