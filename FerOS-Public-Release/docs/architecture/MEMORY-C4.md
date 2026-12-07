# Memory Management Architecture — C4

## Implementado
- PMM com bitmap fornecido pelo chamador: alocar, liberar e reservar frames.
- Endereços físicos e virtuais independentes da largura do ponteiro.
- Contrato VMM, validação de mapeamentos, tamanhos de página e flags.
- Limites de backend de page tables para x86_64, AArch64 e ARM32.
- Primitiva de heap bump sobre região já mapeada.
- Validação de regiões MMIO e restrições de segmentos DMA.

## Limitações explícitas
- Os backends de page table retornam `Unsupported`: não instalam tabelas reais
  nem executam invalidação de TLB.
- O PMM opera sobre um intervalo e bitmap fornecidos; ainda não interpreta mapas
  de memória de firmware, lacunas, zonas ou NUMA.
- O heap bump não libera memória, não coalesce blocos e não integra `GlobalAlloc`.
- MMIO e DMA apenas validam descritores; não programam dispositivos ou IOMMU.
- O layout ARM32 e o regime short-descriptor/LPAE devem ser escolhidos por SoC.
