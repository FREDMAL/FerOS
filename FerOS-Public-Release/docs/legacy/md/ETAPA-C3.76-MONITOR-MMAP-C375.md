# C3.76 — exibição da auditoria C3.75 no Monitor

## Objetivo
Expor no relatório `/downloads/mapa-memoria-boot.txt` os metadados estruturais da tag Multiboot2 mmap, sem depender do console serial.

## Alterações
- O snapshot de boot preserva os campos `tags`, `entry_size`, `version`, entradas completas, bytes residuais, tipos desconhecidos e bytes desconhecidos calculados por `mbinfo::mmap_audit`.
- Nova syscall 46 (`boot_mmap_audit`) copia esses 32 bytes para Ring 3, protegida por `CAP_BOOTMAP` e validada por `UserMem`.
- O Monitor grava uma linha `MMAP-C375` no relatório já existente.
- Nenhuma região é lida, mapeada, liberada ou alocada por esta etapa.

## Segurança
A região tipo 20 permanece desconhecida e não utilizável. A syscall expõe apenas metadados já analisados pelo kernel; não concede acesso a endereços físicos, PCI/MMIO, IOMMU, bus-master, CE ou DMA.

## Validação
Executar os testes de contrato C3.75/C3.76, a suíte Rust do workspace, compilar a ISO e validar o relatório no Surface Go. A compilação e o boot físico ainda precisam ser confirmados no host com a toolchain do projeto.
