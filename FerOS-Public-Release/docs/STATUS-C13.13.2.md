# FerOS C13.13.2 — QEMU Graphical Window

Correção do launcher de teste:
- Remove `-display none`, que desativava explicitamente a janela do QEMU.
- Usa `-display gtk` para abrir uma janela gráfica no desktop Fedora.
- Define `-vga std` como dispositivo VGA virtual.
- Mantém `-serial stdio`, portanto o log serial continua no terminal.
- Mantém o monitor QEMU desativado.

Importante: abrir a janela do emulador não significa que o kernel já desenha nela.
Nesta etapa a janela pode mostrar GRUB e depois ficar sem conteúdo gráfico do kernel.
O framebuffer será mapeado e usado nas próximas etapas.
