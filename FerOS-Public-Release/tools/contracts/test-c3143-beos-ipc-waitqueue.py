#!/usr/bin/env python3
"""Contratos estáticos C3.143; não substitui cargo test/make iso."""
from pathlib import Path
import sys
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT=Path(__file__).resolve().parents[2]
SCHED=(ROOT/'kernel/src/sched/engine.rs').read_text()
KERNEL=(ROOT/'kernel/src/runtime/mod.rs').read_text()
checks={
 'endpoint IPC exposto pelo scheduler':'pub fn ipc_endpoint' in SCHED,
 'wake por evento de mensagem':'fn wake_ready_ipc_waiters' in SCHED and 'pending(self.ipc_id[i]) > 0' in SCHED,
 'fila IPC volta para Ready':'self.state[i] = TaskState::Ready' in SCHED and 'self.wait_queue_id[i] = 0' in SCHED,
 # C27: a espera registra a fila do endpoint com o prazo de `SYS_RODOVIA_RECEBER` (0 = sem prazo, como antes)
 'recv bloqueante registra fila do endpoint':'g.sched.block_on_wait_queue_until(i, endpoint, dl)' in KERNEL,
 'teste de acordar por mensagem':'c3143_ipc_wait_queue_wakes_when_endpoint_receives_message' in SCHED,
 'teste de fila externa':'c3143_non_ipc_wait_queue_requires_explicit_wake' in SCHED,
 'limites documentados':(ROOT/'docs/legacy/md/CHANGELOG-C3.143-BeOS-IPC-WaitQueue-Integration.md').exists(),
}
failed=[k for k,v in checks.items() if not v]
for k,v in checks.items(): print(f"[{'OK' if v else 'FAIL'}] {k}")
print(f"C3.143: {len(checks)-len(failed)}/{len(checks)} contratos")
sys.exit(1 if failed else 0)
