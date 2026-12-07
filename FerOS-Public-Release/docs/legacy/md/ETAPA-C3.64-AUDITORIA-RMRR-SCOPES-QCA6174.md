# C3.64 — Auditoria RMRR, device-scopes e alocação C3.63

## Objetivo
Correlacionar os scopes DRHD/RMRR com o caminho PCI completo do QCA6174 e verificar se alguma região reservada RMRR se sobrepõe às sete páginas alocadas pela C3.63.

## Implementação
- Novo cartão em Configurações → Rede: **Wi-Fi · auditar RMRR e scopes (C3.64)**.
- Enumera bridges PCI e valida a cadeia de device/function a partir do `start_bus` de cada scope.
- Valida assinatura, tamanho e checksum da DMAR.
- Enumera DRHD e RMRR, segmento, base/limite, alinhamento e correspondência exata do endpoint.
- Registra a alocação C3.63 durante a mesma inicialização e verifica sobreposição com RMRR.
- Salva `/downloads/wifi-qca6174-iommu-audit-c364.txt`.

## Limites
A C3.64 é somente leitura. Não publica RTADDR, não escreve GCMD, não ativa IOMMU, bus-master, CE, firmware ou DMA. Uma auditoria declarativa aprovada não é autorização suficiente para ativar tradução: ainda faltam mapeamentos de RMRR aplicáveis, buffers reais CE/BMI, invalidation, fault handling e revisão do driver.

## Validação
Executar `python3 scripts/test-c3-contracts.py`. Compilação Rust/ISO e teste físico devem ser reportados separadamente.
