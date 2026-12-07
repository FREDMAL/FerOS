# C3.77 — captura forense da entrada Multiboot2 desconhecida

## Objetivo
Preservar no relatório do Monitor os campos brutos definidos no cabeçalho de 24 bytes da entrada desconhecida: índice, tipo, base, tamanho, reservado e `entry_size`.

## Alterações
- `mbinfo::mmap_unknown_entries` percorre apenas a tag Multiboot2 já delimitada e copia os campos inteiros com leituras verificadas.
- `bootmap` guarda até oito entradas desconhecidas no snapshot imutável.
- Syscall 47 (`boot_mmap_unknown`) entrega 32 bytes para Ring 3, com `CAP_BOOTMAP` e validação de `UserMem`.
- Monitor escreve `MMAP-C377-UNKNOWN` em `/downloads/mapa-memoria-boot.txt`.

## Limites
Isto confirma a representação recebida do bootloader, não identifica por si só a origem UEFI/firmware do tipo 20. A tag Multiboot2 é uma representação normalizada. Não consultar nem ler o endereço físico da região; não mapear, alocar, liberar, escrever PCI/MMIO, alterar RTADDR/GCMD, ativar bus-master, CE/BMI, IOMMU ou DMA.

## Critério para avançar
Capturar `reserved` e confirmar índice/base/tamanho/tipo no Surface Go. Para atribuir origem, será necessária uma trilha confiável do mapa UEFI antes de `ExitBootServices` (ou instrumentação equivalente do bootloader), correlacionada com o registro Multiboot2. Não inferir o tipo a partir apenas do valor 20.

## Validação
Executar `python3 scripts/test-c377-contracts.py`, `python3 scripts/test-c376-contracts.py`, `python3 scripts/test-c375-contracts.py`, `cargo test --workspace` e build/boot em host com toolchain completa. A suíte Rust e a compilação física não são consideradas aprovadas neste ambiente sem essas ferramentas.
