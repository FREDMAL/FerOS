# keyboard_driver — teclado HID (Type Cover do Surface Go)

Parser do descritor de relatório HID + conversor de relatórios para eventos scancode set 1 (formato do `KeyMap` do Fer).
**Sem transporte** (I²C-HID/LPSS+ACPI+IRQ ainda não existem no Ring 3); não testado com o Type Cover real. Ver `docs/legacy/SURFACE-GO.md`.
