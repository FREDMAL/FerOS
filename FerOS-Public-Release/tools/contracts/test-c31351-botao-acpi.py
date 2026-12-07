#!/usr/bin/env python3
"""C3.135.1: o botao de energia volta a funcionar como na C3.119 (modo ACPI mantido ligado).

A C3.125 desfazia o modo ACPI (SCI_EN=0) quando o GPIO nao tinha pinos de volume. Com SCI_EN=0 o firmware trata o botao
de energia por SMI e o motor ACPI da GUI nao o enxerga mais. Agora o SCI_EN fica ligado; so /downloads/sem-acpi.txt o
deixa desligado, como antes.
"""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
U = ROOT 
botoes = (U / 'system/services/acpi-svc/src/botoes.rs').read_text()  # C21: no acpi-svc
eng = (U / 'system/drivers/bus/amlcore/src/engine.rs').read_text()
shell = (U / 'sdk/fer-core/src/shell.rs').read_text()
mk = (ROOT / 'Makefile').read_text()

checks = {
    'boot liga o modo ACPI (como na C3.119)': 'e.set_acpi_mode(true)' in botoes,
    'modo ACPI NAO e desfeito sem pinos de volume': 'e.set_acpi_mode(false)' not in botoes,
    'sem-acpi.txt continua sendo o unico jeito de ficar sem ACPI': '/downloads/sem-acpi.txt' in botoes and 'keep_legacy' in botoes,
    'diagnostico de volume mantido': 'e.volume_pins_ok()' in botoes and 'volume chega por: {}' in botoes,
    'motor ve o botao de energia por PM1_STS e Notify(PWRB)': 'self.events.push(Btn::Power)' in eng and '0x0100' in eng,
    'GUI entrega o botao de energia ao shell': 'pub fn hw_button(&mut self, kind: u8)' in shell,
    'contrato ligado ao make test-c3-contracts': 'test-c31351-botao-acpi.py' in mk,
}
for name, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + name)
if not all(checks.values()):
    raise SystemExit(1)
