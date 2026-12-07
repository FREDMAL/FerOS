# ADR C10 — Primeiro caminho de boot x86_64

## Decisão

Usar GRUB + Multiboot2 para o primeiro bring-up em QEMU. Isso evita introduzir
um firmware UEFI loader próprio antes de o kernel ter uma entrada observável.

## Sequência

GRUB/Multiboot2 -> stub 32-bit -> GDT + page tables -> long mode -> Rust entry
-> serial diagnostics -> halt.

## Motivos

- Caminho de boot amplamente suportado por QEMU/GRUB.
- Diagnóstico inicial pela porta serial COM1.
- Separação entre o kernel comum e o pacote específico x86_64.
- Possibilidade de adicionar UEFI loader posteriormente sem mudar a entrada
  lógica do kernel.

## Segurança e limites

O kernel não habilita interrupções sem IDT. O mapa de páginas é deliberadamente
mínimo e não deve ser tratado como gerenciamento de memória final.
