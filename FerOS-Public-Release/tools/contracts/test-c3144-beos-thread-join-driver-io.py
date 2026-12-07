#!/usr/bin/env python3
"""Contratos estaticos C3.144; nao substitui cargo test/make iso."""
from pathlib import Path
import sys
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT=Path(__file__).resolve().parents[2]
SCHED=(ROOT/'kernel/src/sched/engine.rs').read_text()
KERNEL=(ROOT/'kernel/src/runtime/mod.rs').read_text()
PROCESS=(ROOT/'kernel/src/proc/task.rs').read_text()
checks={
 'scheduler acorda todos por identificador de fila':'pub fn wake_queue(&mut self, queue_id: u32) -> usize' in SCHED,
 'teste de multiplos joiners':'c3144_wake_queue_releases_all_joiners_fifo_independent' in SCHED,
 'join bloqueante registra fila por TID':'block_on_wait_queue(slot, qid)' in KERNEL and 'thread_join_queue_id(tid)' in KERNEL,
 'syscall join e reexecutada ao acordar':'UserCtx::retry_syscall(f, arch::syscall_user_rsp())' in KERNEL,
 'saida da thread acorda joiners':'g.sched.wake_queue(thread_join_queue_id(tid))' in KERNEL,
 'RAW_BLOCKED preserva fila especifica':'g.sched.wait_queue_id(i).is_some()' in KERNEL,
 'fila reservada para I/O do driver':'DRIVER_IO_WAIT_QUEUE' in KERNEL,
 'conclusao do driver publica notificacao':'wake_queue(DRIVER_IO_WAIT_QUEUE)' in KERNEL,
 'contrato retry syscall documentado':'pub fn retry_syscall' in PROCESS,
}
failed=[k for k,v in checks.items() if not v]
for k,v in checks.items(): print(f"[{'OK' if v else 'FAIL'}] {k}")
print(f"C3.144: {len(checks)-len(failed)}/{len(checks)} contratos")
sys.exit(1 if failed else 0)
