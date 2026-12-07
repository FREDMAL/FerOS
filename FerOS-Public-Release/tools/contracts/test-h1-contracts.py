#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
b = (R / "kernel/src/diag/benchmark.rs").read_text()
main = (R / "kernel/src/init/mod.rs").read_text()
k = (R / "kernel/src/runtime/mod.rs").read_text()
mm = (R / "kernel/src/mem/kernel_space.rs").read_text()
checks = {
    "IPC ping-pong broker tem amostras e dois sentidos": "ipc_broker_pingpong_2way" in b and "send_authorized(req" in b and "send_authorized(rsp" in b,
    "syscall dispatch mede somente caminho Rust": "record_syscall_dispatch" in b and "rust_dispatch_only" in b,
    "IRQ0 reporta intervalo, nao latencia de entrega": "tick_interval_not_delivery_latency" in b and "record_irq0_entry" in k,
    "scheduler pick nao e rotulado como context switch": "scheduler_pick_policy_only" in b and "context_switch status=NOT_MEASURED" in b,
    "round-trip syscall fica explicitamente pendente": "syscall_roundtrip status=NOT_MEASURED" in b,
    "pool mede maior bloco e fragmentacao sem alocar": "largest_free_run" in mm and "fragmentation_permille" in mm,
    "H1 roda depois dos autotestes e respeita selftest=0": "benchmark::run_boot_baseline()" in main and "H1] SKIPPED" in main,
    "relatorio comparativo automatico existe": (R / "tools/bench/compare-h1.py").exists(),
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
