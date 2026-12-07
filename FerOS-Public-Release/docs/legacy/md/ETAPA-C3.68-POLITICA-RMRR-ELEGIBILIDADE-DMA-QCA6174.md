# C3.68 — Política RMRR e elegibilidade DMA QCA6174

## Objetivo
Auditar somente por leitura as regiões RMRR, seus device-scopes PCI, a alocação de tabelas C3.63 e a necessidade de preservar mapeamentos de identidade para endpoints firmware/USB/GPU.

## Implementação
- Novo cartão Configurações → Rede: **Wi-Fi · política RMRR e elegibilidade DMA (C3.68)**.
- Valida checksum DMAR, HAW, DRHD `include_all` de segmento 0 e alinhamento/base dos registradores.
- Valida BASE/LIMIT inclusivo e tamanho/alinhamento das RMRR.
- Resolve os device-scopes por PCI config, validando pontes intermediárias e endpoints.
- Confere sobreposição das regiões RMRR com a alocação C3.63 (sete páginas).
- Registra quais endpoints RMRR exigem contexto e preservação de mapeamento de identidade antes de qualquer ativação global do VT-d.
- Saída: `/downloads/wifi-qca6174-dma-policy-c368.txt`.

## Segurança e limitações
A C3.68 não escreve PCI/MMIO, não publica RTADDR, não escreve GCMD, não ativa bus-master, CE, firmware ou DMA. A ausência de sobreposição com C3.63 não prova que as regiões RMRR estejam livres nem valida o mapa físico UEFI/E820. A ativação global do IOMMU exige tratar todos os dispositivos ativos, preservar os RMRR para os scopes correspondentes, mapear buffers CE/BMI reais, implementar invalidation e fault handling e revisar coerência/cache.

## Validação
Executar `python3 scripts/test-c3-contracts.py`. Compilação Rust/ISO e teste físico devem ser reportados separadamente. Não declarar build ou teste físico sem executá-los.
