# FerOS C12 — x86_64 Physical Memory Manager Integration

## Entregue

- PMM baseado em bitmap com bitmaps separados para frames ocupados e reservados.
- Inicialização do PMM a partir das regiões `available` do mapa Multiboot2.
- Alinhamento conservador das regiões disponíveis para páginas completas.
- Reserva de memória baixa (0..1 MiB).
- Reserva do intervalo completo do kernel via `__kernel_start` / `__kernel_end`.
- Reserva do bloco de informações Multiboot2.
- Alocação e liberação de frames físicos de 4 KiB.
- Proteção contra liberação de frame reservado, desalinhado ou já livre.
- Capacidade limitada aos primeiros 1 GiB, coerente com o identity map atual.
- Teste de alocação/liberação executado no bring-up e diagnóstico serial.
- Mantidos somente `make-iso.sh` e `make-run.sh` na raiz.

## Limites intencionais

- O PMM rastreia somente 1 GiB, pois a paginação inicial mapeia apenas 0..1 GiB.
- O bitmap é estático e ocupa 64 KiB no total (dois bitmaps de 32 KiB).
- Não há coalescência, zonas DMA/NORMAL, NUMA, memória hotplug ou SMP.
- Não há mapeamento direto de memória física acima de 1 GiB.
- O PMM não substitui o buddy allocator; ele fornece frames físicos.
- O mapa Multiboot2 é limitado a 64 entradas armazenadas.
- Frames usados para o próprio bitmap ficam dentro da imagem do kernel e são
  cobertos pela reserva do intervalo do kernel.
- A validação de build/boot QEMU ainda precisa ser executada no host do usuário.

## Saída serial esperada

- `[OK] Multiboot2 magic`
- `[OK] IDT carregada`
- `Memory map entries: ...`
- `[OK] PMM inicializado`
- `Frames livres: ...`
- `PMM allocate test: ...`
- `[OK] PMM allocate/free test`
- `[OK] Memory Discovery + PMM concluídos`

## Próxima integração

Conectar o PMM ao alocador buddy do kernel, adicionar testes de múltiplas regiões,
expandir o mapa direto de memória e definir a política de reserva/liberação para
ACPI, framebuffer, módulos de boot e dispositivos MMIO.
