# Teste — C13.13.1 GRUB Graphics Mode

Execute `./make-iso.sh` e `./make-run.sh`.

Verifique compilação e validação Multiboot2, modo GRUB 1024x768x32,
`gfxpayload=keep`, tag framebuffer detectada e endereço/resolução/pitch/bpp/máscaras.
Se o tipo não for RGB, o kernel deve imprimir o valor de `framebuffer_type`.
Nenhuma escrita no framebuffer nesta etapa. Confirme IDT/INT 0x40, ACPI/APIC e PMM/Buddy.
