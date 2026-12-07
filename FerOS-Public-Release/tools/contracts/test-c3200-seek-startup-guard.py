#!/usr/bin/env python3
"""Contratos estáticos C3.200 para proteger a abertura contra seek automático precoce."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
main = (ROOT / "system/services/media-svc/src/main.rs").read_text()
step = main[main.index("    fn step("):main.index("    /// A GPU falhou")]
checks = {
    "salto automático exige três quadros já entregues": "if v.frames >= 3 && v.clock_moving" in step,
    "salto automático exige relógio efetivamente em movimento": "v.frames >= 3 && v.clock_moving" in step,
    "seek manual continua assíncrono": "v.pending_seek = Some((t, preview))" in main,
    "seek pendente não submete novas amostras": "v.pending_seek.is_none() && g.inflight.len() < 2" in step,
    "dispositivo GPU ausente não deixa seek pendurado": "seek_gpu_hang = true;" in step and "self.fall_to_cpu(Some(GPU_FENCE_TIMEOUT_TEXT))" in step,
    "superfície só retorna após fence concluída": step.index("g.vcs.done(&mut p, front.fence)") < step.index("g.dec.output_done(done.surface)"),
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(("PASS" if ok else "FAIL") + " - " + name)
if failed:
    raise SystemExit(1)
print(f"OK: {len(checks)} contratos")
