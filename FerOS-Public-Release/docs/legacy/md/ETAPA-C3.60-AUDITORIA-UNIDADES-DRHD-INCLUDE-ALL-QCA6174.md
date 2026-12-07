# Fer C3.60 — auditoria ordenada DRHD/include_all (QCA6174)

## Objetivo
Determinar, por leitura ACPI/PCI, quais unidades DRHD foram publicadas, sua ordem na tabela DMAR, segmento, flags, base de registradores e escopos, distinguindo cobertura explícita da regra include_all.

## Ação no sistema
Configurações → Rede → **Wi-Fi · auditar unidades DRHD e include_all (C3.60)**.

Saída: `/downloads/wifi-qca6174-dmar-units-c360.txt`.

## Interpretação
- Um scope DRHD explícito correspondente ao caminho PCI é evidência declarativa de atribuição na tabela.
- `include_all=true` é fallback para dispositivos não cobertos por DRHD específico; não deve ser confundido com prova de IOMMU operacional.
- Múltiplas unidades include_all são sinalizadas para investigação, sem escolher uma automaticamente.
- A etapa não valida root/context tables, translation enable, interrupt remapping, fault registers ou status operacional do VT-d.

## Segurança
Somente leitura de configuração PCI e ACPI. Não escreve PCI/MMIO, não reseta o rádio, não ativa IOMMU, bus-master ou filas CE, não carrega firmware e não inicia DMA.

## Validação
Executar `python3 scripts/test-c3-contracts.py`, `make -n c3-build` e `bash -n scripts/setup-c3-host.sh`. Compilação Rust, ISO e teste físico devem ser reportados separadamente; não presumir aprovação sem execução.
