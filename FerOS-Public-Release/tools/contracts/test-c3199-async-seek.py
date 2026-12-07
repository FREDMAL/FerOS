#!/usr/bin/env python3
"""Contratos estáticos C3.199 para seek incremental; não substitui build/teste físico."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
main = (ROOT / "system/services/media-svc/src/main.rs").read_text()

seek = main[main.index("    fn seek("):main.index("    /// Um passo de trabalho.")]
step = main[main.index("    fn step("):main.index("    /// A GPU falhou")]
checks = {
    "handler de seek GPU não espera por fence": "g.vcs.wait" not in seek,
    "seek repetido substitui o destino pendente": "v.pending_seek = Some((t, preview))" in seek,
    "seek GPU é drenado em etapas no step": "while let Some(front) = g.inflight.front().copied()" in step,
    "superfície só é devolvida após fence concluída": step.index("g.vcs.done(&mut p, front.fence)") < step.index("g.dec.output_done(done.surface)"),
    "seek pendente preserva a GPU sem submeter amostras": "v.pending_seek.is_none() && g.inflight.len() < 2" in step,
    "seek travado aciona watchdog e fallback": "seek_gpu_hang" in step and "self.fall_to_cpu(Some(GPU_FENCE_TIMEOUT_TEXT))" in step,
    "salto automático de sincronização não bloqueia": "v.pending_seek = Some((secs_of(k), false))" in step and "while let Some(s) = g.inflight.pop_front()" not in step,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(("PASS" if ok else "FAIL") + " - " + name)
if failed:
    raise SystemExit(1)
print(f"OK: {len(checks)} contratos")
