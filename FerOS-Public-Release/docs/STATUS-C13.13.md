# FerOS C13.13 — Framebuffer Detection

Implementa localização e validação da tag Multiboot2 tipo 8: RGB, 24/32 bpp,
dimensões, pitch, tamanho, overflow e máscaras RGB. Reporta metadados pela serial
e informa se o intervalo cabe no identity map atual de 1 GiB.

Não mapeia, desreferencia nem escreve na memória do framebuffer. C13.14 deverá
criar o mapeamento seguro e definir política de cache antes de qualquer escrita.
A compilação, ISO e teste QEMU precisam ser executados no Fedora.
