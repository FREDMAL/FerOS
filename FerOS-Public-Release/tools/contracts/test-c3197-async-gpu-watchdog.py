#!/usr/bin/env python3
"""Contratos estáticos da C3.197; não substitui build Rust nem teste no Surface Go."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
main = (ROOT / "system/services/media-svc/src/main.rs").read_text()

checks = {
    "cada quadro em voo registra o instante de submissão": "submitted_ms: u64" in main and "submitted_ms: sys::time_ms()" in main,
    "watchdog usa prazo explícito de 500 ms": "GPU_FENCE_TIMEOUT_MS: u64 = 500" in main,
    "watchdog consulta a cerca sem Vcs::wait bloqueante": "g.vcs.done(&mut p, f.fence)" in main and "g.vcs.wait(&mut p, f.fence, 500)" not in main,
    "timeout gera falha recuperável para migração à CPU": "gpu_err = Some(GPU_FENCE_TIMEOUT_TEXT)" in main,
    "watchdog continua ativo sem superfície de saída livre": "Dec::Gpu(g) if !g.inflight.is_empty()" in main,
    "diagnóstico registra fence e idade do travamento": "watchdog GPU: fence {} sem progresso ha {} ms" in main,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(("PASS" if ok else "FAIL") + " - " + name)
if failed:
    raise SystemExit(1)
print(f"OK: {len(checks)} contratos")
