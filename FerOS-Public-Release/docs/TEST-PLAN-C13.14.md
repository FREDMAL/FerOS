# Teste — FerOS C13.14

1. Execute `./make-iso.sh` e confirme a compilação, validação Multiboot2 e criação da ISO.
2. Execute `./make-run.sh`.
3. No terminal serial, procure `Framebuffer mapping preflight passed`.
4. Confira base física alinhada, deslocamento, comprimento e quantidade de páginas.
5. Confirme `Required attributes: READ|WRITE|DEVICE|NO_CACHE`.
6. Confirme que o log diz que a instalação das page tables NÃO foi realizada.
7. A janela QEMU pode continuar preta após o GRUB: esta etapa ainda não desenha pixels.
8. Confira também os testes anteriores de IDT/INT 0x40, ACPI/APIC e PMM/Buddy.

Não interprete o preflight como mapeamento real. Não se espera imagem desenhada nesta etapa.
