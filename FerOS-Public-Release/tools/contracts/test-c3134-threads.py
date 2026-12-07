#!/usr/bin/env python3
"""C3.134: threads no kernel (mesmo processo em varios nucleos) e a GUI dividindo o plano de video entre eles."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'; U = ROOT 
kern = (K / 'runtime/mod.rs').read_text(); sched = (K / 'sched/engine.rs').read_text(); proc = (K / 'proc/task.rs').read_text()
sysc = (K / 'syscall/mod.rs').read_text(); user = (K / 'syscall/user.S').read_text(); st = (K / 'diag/selftest.rs').read_text()
rt = (U / 'system/runtime/fer-rt/src/rt.rs').read_text(); par = (U / 'system/runtime/fer-rt/src/par.rs').read_text(); thr = (U / 'system/runtime/fer-rt/src/thread.rs').read_text()
nsys = (U / 'system/runtime/fer-rt/src/sys.rs').read_text(); yuv = (U / 'system/runtime/media/mp3core/src/yuvplane.rs').read_text()
gvid = (U / 'apps/shell/src/video.rs').read_text(); gmain = (U / 'apps/shell/src/main.rs').read_text()
mk = (ROOT / 'Makefile').read_text()
checks = {
    # C3.191: 16 processos por grupo (era 8): os apps separados enchiam o grupo
    '32 entradas no escalonador, 16 processos por grupo': 'pub const MAX_PROCS: usize = 32;' in sched and 'pub const MAX_PROCESSES: usize = 16;' in sched,
    'teto de processos aplicado no spawn e no run_group': 'count() >= MAX_PROCESSES { return tree::EAGAIN; }' in kern and 'specs.len() > MAX_PROCESSES' in kern,
    'entrada de thread aponta a principal (owner/tid/dying/codigos)': 'pub owner: Option<usize>,' in proc and 'pub dying: Option<RunResult>,' in proc and 'pub thread_codes: [(u32, i64); THREAD_CODES],' in proc,
    'syscalls 54/55/56 (spawn/exit/join)': 'pub const SYS_THREAD_SPAWN: u64 = 54;' in sysc and 'pub const SYS_THREAD_EXIT: u64 = 55;' in sysc and 'pub const SYS_THREAD_JOIN: u64 = 56;' in sysc,
    'entrada e pilha conferidas (janela do usuario, alinhamento 16)': 'args[1] % 16 != 0' in sysc and 'TreeReq::Thread { rip: args[0], rsp: args[1], arg: args[2] }' in sysc,
    'thread criada pelo escalonador com o espaco do processo': 'fn spawn_thread(sched: &mut Sched, slot: usize' in kern and 't.owner = Some(m);' in kern and 'Process::new(main.pid, main.name, main.root)' in kern,
    'syscall: contexto da thread, recursos do processo': 'let me: *mut Process' in kern and 'let main_slot = if slot == DRV_SLOT { slot } else { owner_of(slot) };' in kern,
    'arquivos e syscalls rapidas usam os dados do processo': 'core::mem::take(&mut p.fds)' in kern and 'PROCS.get()[owner].as_mut()' in kern and 'PROCS.get())[owner_of(slot)]' in kern,
    'thread_exit so libera a entrada; codigo guardado para o join': 'RAW_THREAD_EXIT' in proc and 'unsafe { arch::resume_kernel(RAW_THREAD_EXIT) }' in kern and 'fn reap_thread(j: usize, g: &mut Group)' in kern,
    'falta/exit em qualquer thread derruba o processo inteiro': 'fn task_died(g: &mut Group, i: usize, result: RunResult)' in kern and 'fn process_die(g: &mut Group, m: usize, result: RunResult)' in kern,
    'espaco de enderecos so volta depois da ultima thread parar': 'fn try_finish_process(g: &mut Group, m: usize)' in kern and 'KILL_REQ[j].store(THREAD_KILL_VECTOR' in kern,
    'deadlock marca todos antes (filho em deadlock nao vira orfao)': 'victims |= 1 << m;' in kern,
    'autotestes em Ring 3: join 49, falta, principal saindo, tabela cheia, sem vazar frames':
        all(f'uprog_{n}' in user for n in ('threads', 'thread_fault', 'thread_orphan', 'thread_many')) and 'thread: nenhum frame vazou' in st,
    'heap do nxrt com trava (threads alocando ao mesmo tempo)': 'compare_exchange_weak(false, true, Ordering::Acquire' in rt and 'let _g = self.lock();' in rt,
    'nxrt: spawn/join com pilha do heap e entrada em assembly': 'pub fn spawn<F: FnOnce() -> i64 + Send' in thr and 'nx_thread_start:' in thr and 'pub fn thread_join(tid: u32)' in nsys,
    'pool sem syscall no caminho quente; quem chama tambem trabalha': 'pub fn run(&self, n: usize, f: &(dyn Fn(usize) + Sync))' in par and 'pub fn worker_step(&self) -> bool' in par and 'every_index_runs_exactly_once' in par,
    'auxiliares ociosas dormem (1 ms, depois 8 ms)': 'let nap = if idle_ms < 100 { 1 } else { 8 };' in thr,
    'plano de video em faixas independentes (testado igual a passada unica)': 'pub fn plan_bands<' in yuv and 'pub fn run_band(' in yuv and 'bands_written_one_by_one_match_the_single_pass' in yuv,
    'GUI: plano de video dividido entre as threads': 'pub fn blit_par(' in gvid and 'POOL.for_each_mut(&mut bands' in gvid,
    'GUI sobe 2 auxiliares; /downloads/nucleos.cfg muda (0 = como antes)': 'Workers::start(&video::POOL, aux)' in gmain and 'auxiliares=' in gmain,
    'contrato ligado ao make test-c3-contracts': 'test-c3134-threads.py' in mk,
}
for n, ok in checks.items(): print(('ok   - ' if ok else 'FAIL - ') + n)
assert all(checks.values()); print(f'C3.134: {len(checks)} contratos ok')
