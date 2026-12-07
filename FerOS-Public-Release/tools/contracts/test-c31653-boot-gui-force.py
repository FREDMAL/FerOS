#!/usr/bin/env python3
from pathlib import Path
r = Path(__file__).resolve().parents[2]
main = (r / "kernel/src/init/mod.rs").read_text()
grub = (r / "boot/x86_64/grub/grub.cfg").read_text()
doc = (r / "docs/legacy/C3.165.3-BOOT-GUI-DIAGNOSTICO.md").read_text()
checks = {
    "parametro de diagnostico e reconhecido": 'cmdline_has(m, "fer.gui.force=1")' in main,
    "GUI continua condicionada por padrao": 'if ok == total || force_gui' in main,
    "aviso registra bypass explicito": 'apesar de {}/{} autotestes aprovados' in main,
    "falha normal explica bloqueio": 'Interface bloqueada porque houve falha' in main,
    "GRUB oferece entrada de diagnostico": 'fer.gui.force=1' in grub and 'diagnostico + interface grafica mesmo com falhas' in grub,
    "documentacao alerta que falhas continuam": 'continuam registrados no log' in doc,
}
for name, ok in checks.items(): print(f"{'OK' if ok else 'FALHOU'}: {name}")
print(f"{sum(checks.values())}/{len(checks)}")
raise SystemExit(0 if all(checks.values()) else 1)
