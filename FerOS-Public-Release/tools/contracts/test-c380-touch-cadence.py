#!/usr/bin/env python3
from pathlib import Path
R = Path(__file__).resolve().parents[2]
touch = (R / "apps/shell/src/touch.rs").read_text() + (R / "system/services/input-svc/src/touch.rs").read_text() + (R / "system/services/input-svc/src/main.rs").read_text()  # C22
main = (R / "apps/shell/src/main.rs").read_text()
checks = {
    "idle cadence is 20 ms": "if touch_down { 8 } else { 20 }" in touch,
    "active contact cadence is 8 ms": "assert_eq!(poll_interval_ms(true), 8)" in touch,
    "idle cadence has unit coverage": "assert_eq!(poll_interval_ms(false), 20)" in touch,
    "first poll starts immediately": "let mut next_touch_poll_ms = sys::time_ms();" in main,
    "polling is gated by next deadline": "if sys::time_ms() >= next_touch_poll_ms" in main,
    # C22.7: o painel é lido no input-svc no ritmo do contato (8 ms tocando, 20 ms em repouso, com a consulta leve de 2
    # bytes em repouso); a interface lê o anel a cada volta (coalescência por quadro)
    "cadence follows contact state": "next_touch = now + if svc.down { 8 } else { 20 };" in touch and "for _ in 0..32 {" in main,
    "idle panel probe is the 2-byte read": "t.probe()" in touch,
    "recovery triggers immediate next poll": "next_touch_poll_ms = sys::time_ms();" in main,
    "I2C counters remain tied to actual poll": "acc.polls += 1; acc.poll_ticks += tsc().wrapping_sub(tp0);" in main,
    "automatic recovery remains present": "t.recover(&mut lg)" in main,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
