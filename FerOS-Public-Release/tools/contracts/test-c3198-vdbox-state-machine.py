#!/usr/bin/env python3
"""Contratos estáticos da C3.198; não substitui cargo test nem teste no Surface Go."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
gen9 = (ROOT / "system/runtime/media/fermedia/src/gen9/mod.rs").read_text()
avc = (ROOT / "system/runtime/media/fermedia/src/gen9/hwavc.rs").read_text()
vp9 = (ROOT / "system/runtime/media/fermedia/src/gen9/hwvp9.rs").read_text()

checks = {
    "VCS expõe estados Ready/Pending por slot": "pub enum SlotPoll" in gen9 and "Ready(usize)" in gen9 and "Pending { slot: usize, seq: u32, age_ms: u64 }" in gen9,
    "poll de slot não bloqueia e consulta fence": "pub fn try_prepare_slot" in gen9 and "self.done(p, seq)" in gen9 and "Ok(SlotPoll::Pending" in gen9,
    "slot registra instante de submissão": "batch_submitted_ms: [u64; BATCH_SLOTS]" in gen9 and "self.batch_submitted_ms[slot] = p.now_ms()" in gen9,
    "submissão preparada não espera pela GPU": "pub fn submit_prepared" in gen9 and "self.prepare_slot(p" not in gen9[gen9.index("pub fn submit_prepared"):gen9.index("pub fn submit<")],
    "H264 consulta slot antes de alterar sessão": avc.index("try_prepare_slot") < avc.index("self.session.decode_au"),
    "H264 retorna NoSurface enquanto slot ocupado": "SlotPoll::Pending { .. } => return Err(DecodeError::NoSurface)" in avc,
    "VP9 consulta slot sem bloquear": "try_prepare_slot" in vp9 and "submit_prepared(p, slot" in vp9,
    "VP9 não bloqueia aguardando buffer de probabilidades": "if !vcs.done(p, fence)" in vp9 and "vcs.wait(p, fence" not in vp9,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(("PASS" if ok else "FAIL") + " - " + name)
if failed:
    raise SystemExit(1)
print(f"OK: {len(checks)} contratos")
