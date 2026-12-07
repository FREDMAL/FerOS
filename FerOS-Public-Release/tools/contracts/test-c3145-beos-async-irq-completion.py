#!/usr/bin/env python3
"""Contratos estaticos C3.145; nao substitui cargo test/make iso."""
from pathlib import Path
import sys
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
IRQ = (ROOT / 'kernel/src/io/irq_completion.rs').read_text()
MAIN = (ROOT / 'kernel/src/init/mod.rs').read_text()
IO = (ROOT / 'kernel/src/io/mod.rs').read_text()  # C14: io/ e o modulo canonico
KERNEL = (ROOT / 'kernel/src/runtime/mod.rs').read_text()
MAKEFILE = (ROOT / 'Makefile').read_text()
checks = {
    'mailbox fixo por vetor IRQ': 'MAX_IRQ_SOURCES: usize = 256' in IRQ,
    'publicacao IRQ sem locks via atomicos': 'compare_exchange(FREE, WRITING' in IRQ and 'Ordering::Release' in IRQ,
    'consumo diferido com acquire': 'compare_exchange(READY, READING' in IRQ and 'Ordering::Acquire' in IRQ,
    'payload preserva request id e status': 'request_id: u32' in IRQ and 'status: i32' in IRQ,
    'evento pendente nao e sobrescrito': 'duplicate_pending_completion_is_not_allowed_to_overwrite' in IRQ,
    'fontes IRQ tem vagas independentes': 'different_irq_sources_have_independent_slots' in IRQ,
    'modulo compilado no kernel': 'pub mod io;' in (Path(__file__).resolve().parents[2] / "kernel/src/lib.rs").read_text(),
    'modulo io exporta completion': 'pub mod irq_completion;' in IO,
    'handler MSI publica sem acessar scheduler': 'IRQ_COMPLETIONS.publish(crate::arch::x86_64::msi::VEC_DEVICE' in KERNEL,
    'group_step consome fora do handler': 'IRQ_COMPLETIONS.take(crate::arch::x86_64::msi::VEC_DEVICE)' in KERNEL,
    'waiter continua acordado no caminho diferido': 'IRQ_WAITER.load(Ordering::Acquire)' in KERNEL and 'g.sched.wake_now(s)' in KERNEL,
    'contrato C3.145 ligado ao make': 'test-c3145-beos-async-irq-completion.py' in MAKEFILE,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'FAIL'}] {name}")
print(f"C3.145: {len(checks)-len(failed)}/{len(checks)} contratos")
sys.exit(1 if failed else 0)
