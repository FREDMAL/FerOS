#!/usr/bin/env python3
"""C3.131: a interface tem prioridade (toma o processador na hora quando fica pronta) e as syscalls rapidas do laco da
GUI saem sem a trava global.

Contratos de texto; a regra do escalonador tem teste no `cargo test` do kernel (fura a fila por evento, nao por ceder a
vez). `make test-qemu` e `test-gui.py` rodam com isto ligado.
"""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'
kern = (K / 'runtime/mod.rs').read_text()
sched = (K / 'sched/engine.rs').read_text()
smp_hw = (K / 'arch/x86_64/smp_hw.rs').read_text()
mk = (ROOT / 'Makefile').read_text()
irq = kern[kern.index('pub extern "C" fn exception_dispatch'):]
irq = irq[:irq.index('let name = arch::EXCEPTION_NAMES')]
sysr = kern[kern.index('pub extern "C" fn syscall_rust'):]
sysr = sysr[:sysr.index('fn syscall_inner')]

checks = {
    # 3. prioridade
    'classe interativa e passe por evento no escalonador': 'interactive: u32' in sched and 'boost: u32' in sched and 'fn boosted(' in sched,
    # C3.174: a escolha virou uma chave por classe; o interativo com passe e a classe 2 e nao gira o rodizio (take(..., class != 2))
    'interativo com passe fura a fila sem mexer no rodizio': '// C3.131: o interativo que ganhou a vez por um evento passa na frente' in sched
        or ('else if self.boosted(i) { (2, 0) }' in sched and 'return self.take(cpu, i, class != 2);' in sched),
    'teste: fura por evento, nao por ceder a vez': 'c3131_the_interface_jumps_the_queue_when_an_event_wakes_it_but_not_when_it_just_yields' in sched,
    'quem desenha (CAP_FB) e interativo': 'sched.set_interactive(new_slot, caps & CAP_FB != 0);' in kern and 'g.sched.set_interactive(slot, sp.caps & CAP_FB != 0);' in kern,
    'passe: ganha ao bloquear/dormir, perde ao ser preemptado ou ceder': 'let boost = raw == RAW_BLOCKED || (raw == RAW_SLEEP' in kern,
    'classe por processador e pedido de preempcao': 'static RUN_CLASS' in kern and 'static PREEMPT_REQ' in kern,
    'abrir espaco: ocioso primeiro, senao preempta processo de fundo (nunca a interface)': 'fn make_room_for_interactive()' in kern and 'CLASS_NORMAL' in kern and 'crate::arch::x86_64::smp_hw::kick_cpu(c)' in kern,
    'mensagem para a interface abre espaco': 'if g.sched.interactive_runnable(now_ms(), pending) { make_room_for_interactive(); }' in kern,
    'tick do PIT abre espaco quando a interface acorda': 'NEXT_WAKE_IA_MS' in irq and 'make_room_for_interactive();' in irq,
    'tick preempta por quantum OU pedido': 'let wanted = quantum_expired || PREEMPT_REQ[me].load(Ordering::Acquire);' in irq,
    '"acorde" vindo do Ring 3 com pedido preempta na hora': 'if f.cs & 3 == 3 && PREEMPT_REQ[me].load(Ordering::Acquire)' in irq,
    'processo de fundo cede a vez ao voltar da syscall que acordou a interface': 'p.ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), f.rax);' in sysr,
    'fer.preempt=0 desliga tambem a prioridade': 'if !PREEMPT_ENABLED.load(Ordering::Relaxed) { return; }' in kern,
    # 5. syscalls sem trava
    'time_ms/getpid/caps/recv vazio antes da trava': sysr.index('fast_syscall(f)') < sysr.index('BKL.acquire(me);'),
    'fast path so le (relogio, o proprio processo, a fila com trava propria)': 'fn fast_syscall(f: &SyscallFrame) -> Option<i64>' in kern and 'IPC.pending(p.ipc_id)' in kern,
    'fast path respeita a defesa do RCX e os pedidos de morte': 'if f.rcx >= USER_BASE && f.rcx < USER_END' in sysr and 'KILL_REQ[slot].load(Ordering::Acquire) != 0 { return None; }' in kern,
    'recv rapido valida o ponteiro como o caminho completo': 'UserMem::check(&user, f.rdi' in kern,
    'driver de disco sempre no caminho completo': 'if slot >= MAX_PROCS ||' in kern,
    # diagnostico
    'serial: preempcoes pela interface e syscalls sem trava, a cada 30 s': 'pela interface {}' in kern and 'syscalls sem trava {}' in kern and 'now_ms().saturating_sub(last_stats) >= 30_000' in kern,
    'helpers de IPI dirigido': 'pub fn kick_cpu(c: usize)' in smp_hw and 'pub fn any_idle()' in smp_hw,
    'contrato ligado ao make test-c3-contracts': 'test-c3131-prioridade.py' in mk,
}

for name, ok in checks.items():
    print(('ok   - ' if ok else 'FAIL - ') + name)
assert all(checks.values())
print(f'C3.131 prioridade + syscalls sem trava: {len(checks)} contratos ok')
