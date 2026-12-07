from pathlib import Path

root = Path(__file__).resolve().parents[2]
acpi = (root / 'system/services/acpi-svc/src/acpi.rs').read_text()  # C21: no acpi-svc
doc = (root / 'docs/legacy/md/ETAPA-C3.81-AUDITORIA-GPIO-ACPI-TOUCHSCREEN.md').read_text()
touch = (root / 'apps/shell/src/touch.rs').read_text() + (root / 'system/services/input-svc/src/touch.rs').read_text()  # C22
checks = {
    'scans DSDT': 'b"DSDT"' in acpi,
    'scans SSDT': 'b"SSDT"' in acpi,
    'scans PSDT': 'b"PSDT"' in acpi,
    'uses existing read-only GPIO decoder': 'acpicore::gpio_list(t, 1200)' in acpi,
    'counts GpioInt candidates': 'entry.contains("GpioInt")' in acpi and 'candidatos_GpioInt' in acpi,
    'writes report to downloads': '/downloads/acpi-gpio-c381.txt' in acpi,
    'explicitly does not enable IRQ': 'nenhuma IRQ/SCI/GPE/GPIO habilitada' in acpi,
    'keeps C3.80 polling policy': 'poll_interval_ms' in touch and 'manter polling C3.80' in acpi,
    'documents that GpioInt is not proof': 'não prova' in doc or 'não prova' in doc.lower() or 'nao prova' in doc,
    'requires confirmed controller and pin': 'controlador GPIO' in doc and 'pino' in doc,
    'does not introduce GPIO writes': 'write32' not in acpi and 'gpio_write' not in acpi,
}
for name, ok in checks.items():
    print(('PASS' if ok else 'FAIL') + ': ' + name)
if not all(checks.values()):
    raise SystemExit(1)
print(f'RESULT: {sum(checks.values())}/{len(checks)} checks passed')
