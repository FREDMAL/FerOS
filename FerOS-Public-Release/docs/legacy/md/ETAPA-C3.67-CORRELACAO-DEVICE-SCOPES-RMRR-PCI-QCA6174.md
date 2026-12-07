# C3.67 — correlação PCI dos device-scopes RMRR / QCA6174

## Objetivo
Resolver cada caminho `start_bus + device.function` dos device-scopes RMRR da tabela ACPI DMAR contra a configuração PCI observada no Surface Go.

## Implementação
- Enumera pontes PCI válidas (classe 06:04) por leitura de configuração.
- Lê identidade, classe e números de barramento de cada hop de cada scope RMRR.
- Distingue PCI endpoint, PCI sub-hierarchy, IOAPIC, MSI-HPET, ACPI namespace e tipos desconhecidos.
- Verifica se endpoint final ou sub-hierarquia corresponde/abrange o QCA6174.
- Registra caminhos ausentes, inválidos e contadores de correlação.
- Relatório: `/downloads/wifi-qca6174-iommu-scope-correlation-c367.txt`.

## Segurança e limitações
Somente leitura ACPI/PCI config. Não escreve PCI/MMIO, não publica RTADDR, não envia GCMD.TE, não habilita bus-master, CE, firmware ou DMA. Correlação declarativa não é autorização para ativação: ainda é necessário validar a política de memória RMRR, buffers CE/BMI, invalidation e fault handling.

## Teste no Surface Go
Executar C3.67 em Configurações → Rede após boot e enviar o relatório gerado.
