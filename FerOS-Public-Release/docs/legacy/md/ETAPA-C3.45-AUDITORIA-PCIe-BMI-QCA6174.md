# C3.45 — Auditoria PCIe/BMI do Qualcomm QCA6174

## Objetivo
Investigar os pré-requisitos de transporte host-target depois que C3.44 confirmou que os oito Copy Engines permanecem nos valores de reset e que FW_INDICATOR continua zero.

## Implementação
- Novo cartão Configurações → Rede: `Wi-Fi · auditoria PCIe/BMI (C3.45)`.
- Registra PCI command/status, class/revision, BAR0/BAR1, subsystem, cache line, latency timer e interrupt line/pin.
- Percorre a lista padrão de capacidades PCI com limite de 48 entradas e detecção de ciclo; registra PCIe capability, Device Control/Status, Link Control/Status e MSI capability quando presentes.
- Acorda o SoC pelo mecanismo documentado, lê chip ID, RTC_STATE, FW_INDICATOR e os registradores dos oito Copy Engines.
- Confirma que PCI command permanece sem bus-master ao final.
- Saída: `/downloads/wifi-pcie-bmi-c345.txt`.

## Limites de segurança
Somente leituras PCI/MMIO, exceto escrita SOC_WAKE=1/0 para acordar/dormir o SoC. Não executa cold/warm reset, não altera PCI command, não habilita bus-master, não programa registradores CE, não publica descritores DMA e não envia BMI/firmware.

## Validação
Executar `python3 scripts/test-c3-contracts.py`, `make -n c3-build`, verificar ZIP e patch. Compilação Rust/ISO e execução no Surface Go não são declaradas quando indisponíveis no ambiente de preparação.

## Próxima etapa
Usar o resultado real para decidir se o primeiro transporte BMI pode ser inicializado. A inicialização CE/DMA exige validação explícita de coerência de cache, endereços DMA e sequência de reset antes de qualquer escrita nos registradores do dispositivo.
