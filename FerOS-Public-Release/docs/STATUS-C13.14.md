# FerOS C13.14 — Framebuffer Mapping Preflight

## Objetivo
Preparar e validar o intervalo físico completo do framebuffer para o futuro mapeamento, sem instalar PTEs e sem acessar a memória de vídeo nesta etapa.

## Implementação
- Calcula a base física alinhada a 4 KiB, o deslocamento inicial e o comprimento arredondado.
- Calcula a quantidade de páginas necessária.
- Verifica overflow e limita o endereço físico ao intervalo arquitetural conservador de 52 bits.
- Define a política pretendida como READ | WRITE | DEVICE | NO_CACHE (UC).
- Mantém proposta de mapeamento identidade, sem instalar tabelas de páginas.

## Limitações deliberadas
- O backend x86_64 genérico de page tables ainda não implementa map/unmap.
- Nenhum endereço de framebuffer é desreferenciado e nenhum pixel é escrito.
- A política UC é registrada como requisito; ainda não foi aplicada a uma PTE.
- Esta etapa é preflight, não é ainda o mapeamento real do framebuffer.

## Testes
- Testes unitários cobrem alinhamento/intervalo multi-página, overflow, intervalo vazio e endereço além de 52 bits.
- A compilação e a execução em QEMU devem ser confirmadas no Fedora pelo usuário.
