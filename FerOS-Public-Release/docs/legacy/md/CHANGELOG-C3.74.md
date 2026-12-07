# C3.74

- Separa os totais de memória tipo 2, ACPI reclaim tipo 3, ACPI NVS tipo 4 e bad RAM tipo 5.
- Tipos fora de 1..=5 são listados individualmente e permanecem não mapeáveis/não alocáveis.
- Corrige o rótulo agregado `reservada_NVS` que misturava tipo 2 e tipo 4.
- Adiciona testes para a região desconhecida tipo 20 observada no Surface Go e para sua exclusão de `ram_regions()`.
- Mantém toda a etapa em leitura; IOMMU, bus-master, CE, firmware e DMA continuam desligados.
