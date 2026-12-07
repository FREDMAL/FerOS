#!/usr/bin/env python3
"""C3.135: filas por processador (com roubo de trabalho) e travas finas tirando syscalls da trava global."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'
kern = (K / 'runtime/mod.rs').read_text(); sched = (K / 'sched/engine.rs').read_text(); smp = (K / 'sched/smp.rs').read_text()
sysc = (K / 'syscall/mod.rs').read_text(); mm = (K / 'mem/kernel_space.rs').read_text(); ser = (K / 'platform/serial.rs').read_text()
ipc = (K / 'ipc/messages.rs').read_text(); st = (K / 'diag/selftest.rs').read_text(); mk = (ROOT / 'Makefile').read_text()
rust = kern[kern.index('pub extern "C" fn syscall_rust'):]
checks = {
    'fila (dono) por entrada e rodizio por processador': 'home: [u8; MAX_PROCS],' in sched and 'last: [usize; MAX_CPUS],' in sched,
    'escolha por processador: interface, propria fila, depois roubo': 'pub fn pick_on(&mut self, cpu: usize' in sched and 'for pass in 0..2 {' in sched,
    'quem roda num processador nunca e roubado; migracao contada': 'self.steals += 1;' in sched and 'fn take(&mut self, cpu: usize, i: usize' in sched,
    'cada processador escolhe pela propria fila': 'g.sched.pick_with_context(arch::cpu(), now_ms()' in kern,
    'afinidade e roubo testados no host': 'each_processor_keeps_its_own_queue_and_steals_only_when_it_is_empty' in sched,
    'trava fina reutilizavel (Spin) com contagem de esperas': 'pub struct Spin {' in smp and 'pub fn lock_bounded(&self, spins: u32)' in smp,
    'serial com trava propria (limitada: panico nao cala a serial)': 'pub static SERIAL_LOCK: crate::sched::smp::Spin' in ser and 'SERIAL_LOCK.lock_bounded(' in ser,
    'pool de frames com trava propria': 'static FRAMES_LOCK: crate::sched::smp::Spin' in mm and mm.count('FRAMES_LOCK.lock()') >= 6,
    'fila de entrada com trava propria': 'static INPUT_LOCK: crate::sched::smp::Spin' in kern and 'let _g = INPUT_LOCK.lock();' in kern,
    'IPC continua com a sua trava curta': 'locked: AtomicBool,' in ipc,
    'syscalls leves (console, send, recv, input_poll, fb_info) sem a trava global': 'pub fn dispatch_lite(c: &mut LiteCtx' in sysc and 'if lite_syscall(f) { return; }' in rust and rust.index('if lite_syscall(f)') < rust.index('BKL.acquire(me);'),
    'leve e completo dividem o mesmo codigo (mesmo resultado)': 'fn ipc_send(user: &mut dyn UserMem' in sysc and 'fn sys_send(c: &mut SysCtx, a: [u64; 6]) -> Result<i64, i64> { ipc_send(' in sysc,
    'equivalencia leve x completo testada passo a passo': 'lite_dispatch_gives_exactly_what_the_full_dispatch_gives' in sysc,
    'recv que bloqueia, morte ou preempcao voltam para o caminho da trava': "Some(SysResult::Ret(v)) => v, _ => return false" in kern and 'BKL.acquire(me);\n        let k = KILL_REQ[slot]' in kern,
    'mensagem para a interface toma um processador sem a trava': 'IA_ENDPOINTS.load(Ordering::Acquire) & (1 << to) != 0 { make_room_for_interactive(); }' in kern,
    'diagnostico: leves, esperas das travas finas e migracoes': 'travas finas: esperas serial {} frames {} entrada {}; migracoes entre filas {}' in kern,
    'autoteste: console e IPC atendidos sem a trava global': 'crate::runtime::lite_syscalls() > lite0' in st,
    'contrato ligado ao make test-c3-contracts': 'test-c3135-travas-finas.py' in mk,
}
for n, ok in checks.items(): print(('ok   - ' if ok else 'FAIL - ') + n)
assert all(checks.values()); print(f'C3.135: {len(checks)} contratos ok')
