#!/usr/bin/env python3
"""C3.174 — contratos estaticos do Kernel Kit e do escalonador BeOS (nao substitui `cargo test -p fer-kernel`)."""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
rd = lambda p: (root / p).read_text()
kk = rd('kernel/src/kobj/mod.rs')
sem = rd('kernel/src/kobj/sem.rs')
port = rd('kernel/src/kobj/port.rs')
area = rd('kernel/src/kobj/area.rs')
ts = rd('kernel/src/kobj/timesrc.rs')
sched = rd('kernel/src/sched/engine.rs')
kernel = rd('kernel/src/runtime/mod.rs')
syscall = rd('kernel/src/syscall/mod.rs')
shm = rd('kernel/src/ipc/shm.rs')
kmain = rd('kernel/src/init/mod.rs')
smp = rd('kernel/src/arch/x86_64/smp_hw.rs')
nk = rd('system/runtime/fer-rt/src/kernel_kit.rs')
abi = rd('system/runtime/fer-rt/src/abi.rs')
nlib = rd('system/runtime/fer-rt/src/lib.rs')
make = rd('Makefile')

checks = {
    # escalonador
    'escala de prioridades do BeOS (0..120, tempo real >= 100)': all(f'pub const {n}: u8 = {v};' in sched for n, v in [
        ('B_IDLE_PRIORITY', 0), ('B_LOW_PRIORITY', 5), ('B_NORMAL_PRIORITY', 10), ('B_DISPLAY_PRIORITY', 15),
        ('B_URGENT_DISPLAY_PRIORITY', 20), ('B_REAL_TIME_DISPLAY_PRIORITY', 100), ('B_URGENT_PRIORITY', 110), ('B_REAL_TIME_PRIORITY', 120)]),
    'tempo compartilhado proporcional ao peso (sem inanicao)': 'pub const fn weight(p: u8) -> u64' in sched and 'pub fn account(&mut self, i: usize, ran_us: u64)' in sched and 'vruntime' in sched,
    'tempo real estrito, interface com a vez, fundo por ultimo': '(3, p as i128)' in sched and 'else if self.boosted(i) { (2, 0) }' in sched and 'else { (0, 0) }' in sched,
    'heranca de prioridade no escalonador': 'pub fn set_inherited(&mut self, i: usize, p: u8)' in sched and 'self.priority[i].max(self.inherited[i])' in sched,
    'WaitQueue com prazo (timeouts de semaforo/porta)': 'pub fn block_on_wait_queue_until(&mut self, i: usize, queue_id: u32, wake_at: u64)' in sched and 'wq_deadline' in sched,
    'credito limitado para quem acorda': 'pub const WAKE_CREDIT_US: u64' in sched and 'fn place(&mut self, i: usize)' in sched,
    'testes da politica BeOS': all(t in sched for t in ['c3174_time_sharing_is_proportional_and_starvation_free', 'c3174_real_time_preempts_everything_strictly',
        'c3174_inherited_priority_lifts_a_mutex_holder_into_real_time', 'c3174_timed_wait_queue_wakes_at_the_deadline']),
    'preempcao por prioridade entre processadores': 'fn make_room_for_priority(p: u8)' in kernel and 'static RUN_PRIO' in kernel and 'fn preempt_wanted(me: usize)' in kernel,
    'interface nunca toma o processador do tempo real': 'B_FIRST_REAL_TIME_PRIORITY;\n    let pick' in kernel,
    # C22.9: o mesmo tempo também vai para o processo (o Monitor mostra quem gasta)
    'tempo de CPU contabilizado por thread': ('g.sched.account(i, now_us().saturating_sub(t_run));' in kernel) or ('let ran_us = now_us().saturating_sub(t_run);' in kernel and 'g.sched.account(i, ran_us);' in kernel),
    # kernel kit
    'Kernel Kit (kobj) registrado no kernel': 'pub mod kobj;' in (Path(__file__).resolve().parents[2] / "kernel/src/lib.rs").read_text(),
    'semaforos: FIFO estrito, delete acorda, contagem do BeOS': 'pub fn try_acquire' in sem and 'sem furar a fila' in sem and 'get_sem_count' in sem,
    'semaforo-mutex com heranca transitiva': 'SEM_INHERIT_PRIORITY: u32 = 0x1000' in sem and 'pub fn inheritance(&self, base: &[u8; MAX_SLOTS])' in kk,
    'portas: bloqueio nos dois sentidos, entrega reservada, close/delete': 'pub fn wait_read' in port and 'pub fn wait_write' in port and 'reserved_for' in port and 'pub fn close' in port,
    'areas: create/clone/delete com mesmo endereco e so leitura': 'pub fn can_clone' in area and 'B_CLONEABLE_AREA' in area and 'pub fn map_owner' in shm and 'pub fn drop_owner' in shm and 'Perm::USER_RO' in shm,
    'relogio de midia (time source) com drift': 'pub fn perf_at(&self, real: u64) -> i64' in ts and 'pub fn real_for(&self, perf: i64)' in ts,
    'prazos absolutos e relativos com o mesmo significado do BeOS': 'pub fn deadline(now: u64, flags: u32, timeout: u64) -> u64' in kk and 'B_ABSOLUTE_TIMEOUT: u32 = 0x10' in kk,
    'espera sobrevive a reexecucao com o prazo original': 'sem_wait_survives_retries_keeps_its_absolute_deadline_and_times_out' in kk,
    'thread/team que morre devolve tudo': 'pub fn thread_died' in kk and 'pub fn team_died' in kk and 'kkit_slot_died(g, j);' in kernel and 'kkit_team_died(p.pid, p.name);' in kernel,
    'sem heap: tudo em tabelas fixas': 'Box' not in kk.split('#[cfg(test)]')[0] and 'Vec' not in kk.split('#[cfg(test)]')[0],
    # syscalls e runtime
    'syscalls do Kernel Kit numeradas 62..81': 'pub const SYS_CREATE_SEM: u64 = 62;' in syscall and 'pub const SYS_TIME_SOURCE: u64 = 81;' in syscall and 'pub fn is_kit_call' in syscall,
    'syscalls executadas sob a trava, bloqueio por reexecucao': 'fn kkit_syscall(' in kernel and 'UserCtx::retry_syscall(f, arch::syscall_user_rsp())' in kernel and 'block_on_wait_queue_until(slot, queue, wake_ms)' in kernel,
    'system_time em us na origem do relogio do kernel': 'pub fn now_us() -> u64' in kernel and 'pub fn now_us_tsc() -> u64' in smp,
    'nxrt: API do Kernel Kit com RAII': all(x in nk for x in ['pub struct Sem', 'pub struct Port', 'pub struct Area', 'pub struct TimeSource', 'pub struct Benaphore', 'pub fn system_time', 'pub fn snooze_until', 'pub fn set_thread_priority']),
    'nxrt: numeros iguais aos do kernel': 'pub const SYS_CREATE_SEM: u64 = 62;' in abi and 'pub const SYS_TIME_SOURCE: u64 = 81;' in abi and 'pub mod kernel_kit;' in nlib,
    'contrato no make test-c3-contracts': 'test-c3174-beos-kernel-kit.py' in make,
}
for name, ok in checks.items():
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(checks.values())}/{len(checks)} contratos')
raise SystemExit(0 if all(checks.values()) else 1)
