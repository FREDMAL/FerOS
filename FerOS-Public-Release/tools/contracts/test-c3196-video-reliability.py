#!/usr/bin/env python3
"""Contratos estáticos da C3.196; não substitui cargo test nem teste no Surface Go."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

def read(rel):
    return (ROOT / rel).read_text()

main = read("system/services/media-svc/src/main.rs")
gen9 = read("system/runtime/media/fermedia/src/gen9/mod.rs")
hwavc = read("system/runtime/media/fermedia/src/gen9/hwavc.rs")

checks = {
    "Link::send retorna sucesso/falha": "fn send(&self, kind: u16, p: &[u8]) -> bool" in main,
    "fetch usa receive não bloqueante": "sys::recv_nowait(&mut msg)" in main,
    "fetch possui timeout": "READ_TIMEOUT_MS: u64 = 2_000" in main,
    "falha de K_FRAME devolve a superfície": "v.out.release(i, gen);" in main,
    "deliver propaga resultado": "-> bool {" in main[main.index("fn deliver("):main.index("fn read_cfg_overlay")],
    "reset exige READY_TO_RESET": "if p.now_ms().saturating_sub(t0) >= 20" in gen9 and
        "p.wr(GEN6_GDRST, GEN6_GRDOM_MEDIA);" in gen9,
    "reset cancela handshake no timeout": "p.wr(RING_RESET_CTL, masked_off(RESET_CTL_REQUEST_RESET));\n            return false;" in gen9,
    "H264 limpa referência no erro": "if r.plan.reference { self.pool.drop_ref(surface); }" in hwavc,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(("PASS" if ok else "FAIL") + " - " + name)
if failed:
    raise SystemExit(1)
print(f"OK: {len(checks)} contratos")
