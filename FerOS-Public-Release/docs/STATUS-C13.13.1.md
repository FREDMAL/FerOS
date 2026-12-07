# FerOS C13.13.1 — GRUB Graphics Mode

- Multiboot2 header inclui framebuffer request tag (tipo 5), pedindo 1024x768x32.
- GRUB carrega `all_video` e `gfxterm`, define `gfxmode=1024x768x32`.
- `gfxpayload=keep` preserva o modo gráfico na transferência ao kernel.
- Diagnóstico serial informa o `framebuffer_type` recebido quando a tag for rejeitada.

O kernel continua sem escrever nem desreferenciar o endereço físico do framebuffer.
C13.14 fará o mapeamento seguro antes de qualquer acesso.

Teste: execute `./make-iso.sh` e `./make-run.sh` no Fedora e confira os metadados
de framebuffer e os testes anteriores de IDT/INT 0x40, ACPI/APIC e PMM/Buddy.
