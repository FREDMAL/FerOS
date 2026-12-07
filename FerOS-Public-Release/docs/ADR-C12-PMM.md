# ADR C12 — x86_64 Physical Memory Manager

## Decisão

Usar dois bitmaps estáticos: um indica frames ocupados e outro marca frames
reservados de forma permanente. O PMM recebe regiões disponíveis do parser
Multiboot2 e reserva intervalos críticos antes da primeira alocação.

## Reservas iniciais

- Memória física abaixo de 1 MiB.
- Imagem completa do kernel, incluindo BSS, pilhas e tabelas de páginas bootstrap.
- Estrutura Multiboot2 indicada pelo bootloader.

## Limite de endereçamento

O PMM acompanha somente os primeiros 1 GiB. Essa restrição é deliberada:
as page tables iniciais do C10 mapeiam identidade apenas 0..1 GiB. Alocar frames
acima desse limite sem um mapeamento apropriado criaria ponteiros físicos que
o kernel não consegue acessar com segurança.

## Próxima evolução

Expandir o direct map, integrar ACPI/framebuffer/módulos, conectar o PMM ao
buddy allocator e testar em máquinas com diferentes mapas de memória.
