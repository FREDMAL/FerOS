#!/usr/bin/env python3
from pathlib import Path
import sys

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / "kernel/src"
sched = (K / "sched/engine.rs").read_text()
smp = (K / "sched/smp.rs").read_text()
smp_hw = (K / "arch/x86_64/smp_hw.rs").read_text()
sched_mod = (K / "sched/mod.rs").read_text()  # C14: sem fachada architecture/
process = (K / "proc/task.rs").read_text()
kernel = (K / "runtime/mod.rs").read_text()
trap = (K / "arch/x86_64/trap.S").read_text()
mk = (ROOT / "Makefile").read_text()
md = ROOT / "docs/legacy/md"

checks = {
    "prioridade com quatro niveis": all(x in sched for x in ("Idle = 0", "Normal = 1", "High = 2", "Realtime = 3")),
    "prioridade configuravel por thread": "pub fn set_priority" in sched and "pub fn priority" in sched,
    "afinidade configuravel por mascara": "pub fn set_affinity" in sched and "pub fn affinity" in sched,
    "mascara zero recusada": "mask == 0" in sched,
    "afinidade padrao inclui todas as CPUs": "affinity: [ALL_CPUS_MASK; MAX_PROCS]" in sched,
    # C3.174: niveis estritos viraram tempo real estrito (>= 100) + tempo compartilhado proporcional ao peso
    "prioridade mais alta primeiro": "for level in (0..=Priority::Realtime as u8).rev()" in sched
        or ("if p >= B_FIRST_REAL_TIME_PRIORITY { (3, p as i128) }" in sched and "pub const fn weight(p: u8) -> u64" in sched),
    "round robin por nivel preservado": "self.last[cpu]" in sched and "if rotate { self.last[cpu] = i; }" in sched,
    "work stealing respeita afinidade": "if !self.eligible_on(i, cpu)" in sched,
    "boost interativo respeita afinidade": "self.boosted(i)" in sched and "self.eligible_on(i, cpu)" in sched,
    "ready remoto nao vira deadlock": "remote_ready" in sched and "sleeping || remote_ready || external_waiting || self.any_running()" in sched,
    "home antigo invalidado quando necessario": "self.home[i] = NO_HOME" in sched,
    "metricas de despacho por CPU": "pub fn dispatches" in sched and "dispatches[cpu]" in sched,
    "metricas de migracao": "pub fn migrations" in sched and "self.migrations += 1" in sched,
    "cpu mask validada": "pub const fn cpu_mask" in sched and "MAX_CPUS" in sched,
    "scheduler unico continua sendo o engine": sched_mod.count("pub mod engine;") == 1,
    "topologia SMP de 32 CPUs preservada": "pub const MAX_CPUS: usize = 32" in smp,
    "hardware APIC nao foi substituido": "pub unsafe fn start" in smp_hw and "send_ipi" in smp_hw,
    "ABI UserCtx preservada": "pub struct Process" in process and "pub ctx: UserCtx" in process,
    "trap syscall preservado": "syscall_entry" in trap and "sysretq" in trap,
    "testes unitarios de prioridade": "c3140_priority_precedes_round_robin" in sched,
    "testes unitarios de afinidade": "c3140_affinity_pins_work" in sched and "c3140_affinity_change" in sched,
    "testes unitarios de metricas": "c3140_dispatch_and_steal_metrics" in sched,
    "contrato ligado ao make": "test-c3140-beos-smp-scheduler.py" in mk,
    "documentacao C3.140 presente": (md / "README-C3.140.md").exists(),
    "nenhum txt/json solto na raiz": not any(p.is_file() and p.suffix.lower() in (".txt", ".json") for p in ROOT.iterdir()),
}
failed = []
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'FAIL'}] {name}")
    if not ok: failed.append(name)
if failed:
    print(f"\nC3.140: {len(failed)} falha(s)")
    sys.exit(1)
print(f"\nC3.140: {len(checks)} verificacoes aprovadas.")
