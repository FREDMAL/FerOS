# C3.46 — Perfil correto CE/BMI do Qualcomm QCA6174

## Objetivo
Corrigir o modelo de filas da C3.41 antes de qualquer ativação real. A C3.45 mostrou todos os CEs nos valores de reset; não havia transporte BMI.

## Implementação
- Adiciona `athcore::qca6174` com as tabelas Host CE e Target CE de referência do `ath10k/pci.c`.
- Registra CE0 HTC OUT (16 host source; target 32 x 256), CE1 HTC/HTT IN (512 host destination; target 32 x 2048), CE2 WMI IN (128 host destination; target 64 x 2048), CE3 WMI OUT (32 host source; target 32 x 2048), CE4 HTT OUT (8192 host source; target 256 x 256), CE5 override específico QCA6174 (host RX desabilitado; target OUT 32 x 2048), CE6 HIF memcpy autônomo e CE7 janela diagnóstica/polling somente host.
- Registra o mapa de serviços WMI/HTT/controle para CE0–CE5.
- Calcula piso conservador de memória para descritores, buffers RX e janela diagnóstica.
- Adiciona cartão Configurações → Rede e relatório `/downloads/wifi-qca6174-ce-profile-c346.txt`.

## Descoberta relevante
A arena C3.40 de 256 KiB é insuficiente para o perfil completo. O piso conservador calculado é 1.456.960 bytes (aproximadamente 1,39 MiB), sem contar estruturas auxiliares, alinhamento adicional e buffers de firmware. Portanto, não é seguro reutilizar a arena C3.40/C3.41 para publicar filas completas.

## Segurança
C3.46 é somente geração/validação de perfil. Não consulta PCI, não mapeia BAR, não escreve MMIO, não faz reset, não habilita bus-master, não publica descritores e não envia BMI/firmware.

## Referência técnica
Tabelas transcritas e adaptadas do `drivers/net/wireless/ath/ath10k/pci.c` do Linux: `pci_host_ce_config_wlan`, `pci_target_ce_config_wlan`, `ath10k_pci_override_ce_config` e `pci_target_service_to_ce_map_wlan`. O override CE5 é específico do QCA6174.

## Validação
- `python3 scripts/test-c3-contracts.py`
- `make -n c3-build`
- integridade do ZIP e teste de aplicação do patch
- Compilação Rust/ISO e execução física não foram realizadas neste ambiente.
