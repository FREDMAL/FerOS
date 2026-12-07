#!/usr/bin/env python3
from pathlib import Path
import sys

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "kernel" / "src"
TEAM = SRC / "proc" / "group"  # C14: Team (BeOS) -> Group (estrutura propria)
kernel = (SRC / "runtime/mod.rs").read_text()
model = (TEAM / "model.rs").read_text()
life = (TEAM / "lifecycle.rs").read_text()
group_mod = (TEAM / "mod.rs").read_text()
sched_mod = (SRC / "sched" / "mod.rs").read_text()
process = (SRC / "proc/task.rs").read_text()
sched = (SRC / "sched/engine.rs").read_text()
trap = (SRC / "arch/x86_64/trap.S").read_text()

checks = {
    "Team e Thread como descritores tipados": "pub struct Team {" in model and "pub struct Thread {" in model,
        "GroupId e ThreadId tipados": "pub struct GroupId" in model and "pub struct ThreadId" in model,
    "GroupIdentity valida lider": "from_leader" in model and "InvalidLeader" in model,
    "worker exige mesmo Team": "WrongTeam" in model and "pid != self.id.0" in model,
    "worker exige mesma raiz": "WrongAddressSpace" in model and "root != self.address_space_root" in model,
     "worker exige owner correto": "owner != Some(self.leader_slot)" in model,
    "validate_member não usa comparação Option em const": "pub fn validate_member(" in model and "pub const fn validate_member(" not in model,
    "thread principal identificada": "ThreadKind::Main" in model,
    "worker identificado": "ThreadKind::Worker" in model,
    "owner_of usa resolvedor central": "group::leader_slot_for" in kernel,
    "spawn_thread valida antes de publicar": "team.validate_member(ns, t.pid, t.root, t.owner, t.tid)" in kernel,
    "finalização aguarda workers": "group::may_finalize" in kernel and "has_live_workers" in kernel,
    "modulo proc::group exporta o modelo": "pub use model::{" in group_mod and "GroupIdentity" in group_mod,
    "UserCtx layout legado preservado": "size_of::<UserCtx>() == 144" in process and "offset_of!(UserCtx, rip) == 120" in process,
    "scheduler legado preservado": "pub const MAX_PROCS: usize = 32" in sched and "DEFAULT_QUANTUM_TICKS: u8 = 20" in sched,
    "trap.S ainda usa ABI SYSCALL": "syscall_entry" in trap and "sysretq" in trap,
    "sem scheduler duplicado": sched_mod.count("pub mod engine;") == 1,
    "regras lifecycle puras": "may_finalize" in life and "belongs_to_group" in life,
    "tests Rust de modelo incluídos": "#[test]" in model and "rejects_wrong_team" in model,
}
failed = []
for label, ok in checks.items():
    print(f"[{'OK' if ok else 'FAIL'}] {label}")
    if not ok:
        failed.append(label)
if failed:
    print(f"\nC3.139: {len(failed)} falha(s)")
    sys.exit(1)
print(f"\nC3.139: {len(checks)} verificações aprovadas.")
