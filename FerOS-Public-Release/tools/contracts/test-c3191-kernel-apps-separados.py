#!/usr/bin/env python3
"""C3.191 — contratos estaticos das correcoes do kernel para os apps separados: a entrada do escalonador volta para a
tabela quando o processo termina, mensagem para app pausado conta como trabalho, limites de processos e enderecos
maiores, enderecos em rodizio, livelock nao derruba a interface, revogacao cobre a tabela inteira e a interface nao
encerra um app so porque a fila dele encheu. Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
kern, sched, ipc, tree = rd("kernel/src/runtime/mod.rs"), rd("kernel/src/sched/engine.rs"), rd("kernel/src/ipc/messages.rs"), rd("kernel/src/proc/tree.rs")
user, gui, mkf, build = rd("kernel/src/syscall/user.S"), rd("apps/shell/src/main.rs"), rd("Makefile"), rd("tools/build/build-userland.sh")
checks = {
    "processo recolhido devolve a entrada do escalonador (antes ficava Done para sempre)":
        "pub fn release(&mut self, i: usize) -> bool {" in sched
        and "if !g.sched.release(m) { g.sched.set(m, TaskState::Done); }" in kern
        and "if !g.sched.release(j) { g.sched.set(j, TaskState::Free); }" in kern,
    "entrada reaproveitada sem restos do morto (quadro salvo, pedido de morte, resultado anterior)":
        "unsafe { arch::clear_saved_user_trap_frame(m); }\n    KILL_REQ[m].store(0, Ordering::Release);" in kern
        and "if let Some(prev) = g.out[m].take() {" in kern,
    "recv bloqueante com mensagem conta como trabalho (sleep(0) cede, ocioso acorda)":
        "fn ipc_ready(&self, i: usize, pending: &impl Fn(TaskId) -> usize) -> bool {" in sched
        and "TaskState::WaitQueue => self.wait_queue_id[i] == id && pending(id) > 0," in sched
        and "TaskState::WaitQueue => (self.wq_deadline[i] != 0 && now >= self.wq_deadline[i]) || self.ipc_ready(i, &pending)," in sched
        and "TaskState::WaitRecv | TaskState::WaitQueue => self.ipc_ready(i, &pending)," in sched,
    "16 processos por grupo e 32 enderecos": "pub const MAX_PROCESSES: usize = 16;" in sched and "pub const MAX_ENDPOINTS: usize = 32;" in ipc,
    "autoteste da largura acompanha o limite": ".equ TREE_FLAT_CHILDREN, 15" in user and "cmp $TREE_FLAT_CHILDREN, %ebx" in user
        and '("TREE_FLAT_CHILDREN", crate::sched::engine::MAX_PROCESSES as u64 - 1)' in ipc,
    "enderecos de filhos em rodizio": "pub fn next_free_endpoint(start: u32" in sched and "match next_free_endpoint(start, |id| IPC.claim(id).is_ok())" in kern
        and "static NEXT_EP: AtomicU32 = AtomicU32::new(3);" in kern,
    "livelock poupa quem tem a tela (interface e Root Manager)": "let keep = |g: &Group, k: usize| g.sched.is_interactive(owner_of(k));" in kern
        and "&& !keep(g, k) { victims |= 1 << k; }" in kern,
    "revogacao copia a tabela inteira": "let snapshot: [Option<Node>; crate::sched::engine::MAX_PROCS] = {" in tree,
    "testes do kernel": all(t in sched for t in ("fn c3191_finished_entries_go_back_to_the_table()",
        "fn c3191_message_for_a_paused_app_counts_as_work()", "fn c3191_endpoints_are_handed_out_round_robin()")),
    "interface: fila cheia (EAGAIN) adia, nao encerra o app": "struct AppOutbox {" in gui
        and "Err(fer_rt::app::LaunchError::Kernel(EAGAIN)) => return Ok(())," in gui
        and gui.count(".deliver(&app_manager, pid, msgs)") == 3
        and "if let Err(e) = app_manager.send_to(pid, kk, &p) {" not in gui,
    "versao C3.191 ou depois": (any(f"version=0.24.0-C3.{v}" in build for v in range(191, 200)) or "version=0.25.0-C14" in build),  # C3.192 subiu a versao
    "Makefile roda este contrato": "test-c3191-kernel-apps-separados.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
