#!/usr/bin/env python3
"""Contratos estáticos C3.142; não substitui cargo test nem validação SMP."""
from pathlib import Path
import sys
ROOT = Path(__file__).resolve().parents[2]
SYNC = (ROOT / "kernel/src/sync/primitives.rs").read_text()
SCHED = (ROOT / "kernel/src/sched/engine.rs").read_text()
FACADE = (ROOT / "docs/legacy/kernel/subsystems.rs.txt").read_text()
checks = {
    "fila FIFO fixa sem heap": "pub struct WaitQueue<const N: usize = 32>" in SYNC and "slots: [Option<usize>; N]" in SYNC,
    "inscricao com limite": "pub fn enqueue(&mut self, slot: usize)" in SYNC and "WaitQueueFull" in SYNC,
    "duplicatas rejeitadas": "WaiterAlreadyQueued" in SYNC,
    "acordar um em FIFO": "pub fn wake_one(&mut self) -> Option<usize>" in SYNC,
    "acordar todos com buffer do chamador": "pub fn wake_all(&mut self, out: &mut [usize]) -> usize" in SYNC,
    "remover thread encerrada": "pub fn remove(&mut self, slot: usize) -> bool" in SYNC,
    "estado WaitQueue no scheduler": "    WaitQueue," in SCHED,
    "bloqueio registra fila": "pub fn block_on_wait_queue" in SCHED and "self.wait_queue_id[i] = queue_id" in SCHED,
    "wake retorna a Ready": "pub fn wake_waiter" in SCHED and "self.state[i] = TaskState::Ready" in SCHED,
    "fila externa não vira deadlock": "external_waiting" in SCHED and "sleeping || remote_ready || external_waiting" in SCHED,
    "afinidade remota mantém espera externa": "self.state[i] == TaskState::WaitQueue" in SCHED and "{ remote_ready = true; }" in SCHED,
    "testes unitários incluídos": "c3142_wait_queue_blocks_until_explicit_wake" in SCHED and "wait_queue_is_fifo" in SYNC,
    "API exportada": "TicketLock, WaitQueue" in FACADE,
    "documentação da etapa": (ROOT / "docs/legacy/md/CHANGELOG-C3.142-BeOS-Wait-Queues-Thread-Blocking.md").exists(),
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items(): print(f"[{'OK' if ok else 'FAIL'}] {name}")
print(f"C3.142: {len(checks)-len(failed)}/{len(checks)} contratos")
sys.exit(1 if failed else 0)
