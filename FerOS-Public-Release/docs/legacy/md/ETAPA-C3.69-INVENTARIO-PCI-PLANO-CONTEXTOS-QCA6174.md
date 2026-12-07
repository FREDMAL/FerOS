# C3.69 — Inventário PCI e plano de contextos IOMMU QCA6174

## Escopo
Auditoria somente leitura. Enumera até 256 funções PCI pela ABI `SYS_PCI_ENUM`, lê o registrador Command e correlaciona endpoints dos device-scopes RMRR da DMAR.

## Saída
`/downloads/wifi-qca6174-iommu-context-plan-c369.txt`

## Interpretação
- `DRHD include_all=true` faz a tradução abranger os dispositivos do segmento, não apenas o QCA6174.
- Cada endpoint associado a RMRR precisa de contexto e mapeamento de identidade da faixa reservada.
- As tabelas preliminares C3.63 não são arena CE/BMI.
- O inventário PCI não substitui auditoria do mapa UEFI/E820 nem prova que todos os agentes DMA do chipset foram enumerados.

## Segurança
C3.69 não escreve PCI/MMIO, não publica RTADDR, não altera GCMD, não liga bus-master, não aloca buffers DMA e não envia comandos ao QCA6174. O gate permanece bloqueado até validação do mapa de memória, contextos para todos os agentes relevantes, invalidação e fault handling.

## Testes
Execute `python3 scripts/test-c3-contracts.py`. A compilação Rust/ISO e o teste físico devem ser reportados separadamente.
