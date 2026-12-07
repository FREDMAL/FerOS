#!/usr/bin/env python3
from pathlib import Path

root = Path(__file__).resolve().parents[2]
svc = (root / "system/services/media-svc/src/main.rs").read_text()
checks = {
    "benchmark has per-video counters": "struct BenchStats" in svc and "bench: BenchStats" in svc,
    "CPU decode plus source-read timing": "cpu_decode_ms" in svc and "next_frame_step(&mut src, sys::time_ms)" in svc,
    "CPU I420 packing timing": "cpu_pack_ms" in svc and "vpe::pack_i420" in svc,
    "GPU submission plus source-read timing": "gpu_submit_ms" in svc and "dec.decode(&mut p" in svc,
    "GPU detile and cache flush timing": "gpu_detile_ms" in svc and "vpe::detile_nv12" in svc,
    # C3.197 trocou a espera bloqueante (Vcs::wait 500 ms) pelo watchdog assíncrono: mede a idade da cerca
    "GPU fence wait timing": "gpu_wait_ms" in svc and ("g.vcs.wait(&mut p, f.fence, 500)" in svc or ("g.vcs.done(&mut p, f.fence)" in svc and "GPU_FENCE_TIMEOUT_MS" in svc)),
    "late and hidden frames counted once on retirement": "if late { v.bench.gpu_late_frames += 1; }" in svc,
    "effective FPS is reported": "fps={}.{:02}" in svc,
    "1080p30 and 1080p60 frame budgets reported": "1080p30=33ms, 1080p60=16ms" in svc,
    "benchmark summary emitted at end of playback": "v.bench.report(v.frames, v.gpu_frames, dt)" in svc,
    "stream codec resolution engine and audio reported without inventing nominal fps": "stream={} {}x{} nominal_fps=unknown engine={} audio={}" in svc and "v.info.fps" not in svc,
    "benchmark version banner": "C3.153 Video Benchmark" in svc,
}
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'ERRO'}] {name}")
print(f"Resultado: {sum(checks.values())}/{len(checks)}")
raise SystemExit(0 if all(checks.values()) else 1)
