# ADR C11 — IDT e descoberta de memória x86_64

## Decisões

- Instalar uma IDT completa antes de qualquer futura habilitação de IRQ.
- Usar stubs Assembly pequenos para normalizar error code e salvar registradores.
- Manter o dispatcher em Rust, sem alocação dinâmica.
- Ler o mapa Multiboot2 com parser bounded e buffer fixo.
- Não habilitar interrupções externas nesta etapa.

## Motivos

A instalação de uma IDT válida reduz o risco de triple fault quando uma exceção
ocorre durante o bring-up. O mapa Multiboot2 fornece a primeira visão das regiões
físicas sem exigir ACPI ou um allocator já funcional.

## Regra de segurança

Não ativar IF até que os vetores de IRQ, controlador, acknowledge/EOI e caminho
de retorno estejam implementados e testados.
