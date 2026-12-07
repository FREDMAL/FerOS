# C3.43 — Observação pós-reset da ROM Qualcomm QCA6174

## Objetivo

Investigar o `TargetTimeout` observado na C3.42 sem repetir cold reset/warm reset e sem ativar DMA. A C3.42 mostrou que `RTC_STATE` saiu do estado de reset (`0x2073` para `0x73`), mas `FW_INDICATOR` permaneceu zero.

## Implementação

- Novo cartão em Configurações → Rede: **Wi-Fi · diagnóstico da ROM (C3.43)**.
- Ação explícita e independente do cartão C3.42.
- Confere PCI ID, command/status, classe/revisão, subsystem e BAR0/BAR1.
- Mapeia BAR0 e lê `RTC_STATE` antes de acessar os registradores do alvo.
- A única escrita MMIO é `PCIE_SOC_WAKE=1` para acordar e `PCIE_SOC_WAKE=0` para devolver o SoC ao repouso.
- Após confirmar `RTC_STATE & 7 == 3`, lê chip ID, reset control, LF timer, core control, interrupt enable e global reset.
- Amostra `FW_INDICATOR` em 0, 1, 10, 50, 100, 250, 500, 1000, 2000 e 3000 ms, registrando valor bruto, RTC e classificação.
- Trata `0xffffffff` como MMIO indisponível e `0xdeadbeef` como sentinela suspeita; não os classifica como firmware válido.
- Confere PCI command ao final sem alterar a configuração PCI.

## Segurança

Não executa cold reset, warm reset, escrita em `FW_INDICATOR`, programação de Copy Engines, alocação DMA, habilitação de bus-master, carregamento de firmware ou BMI. O diagnóstico é observacional, exceto pelo wake/sleep documentado do SoC.

## Saída

`/downloads/wifi-rom-observacao-c343.txt`

## Validação

- `scripts/test-c3-contracts.py`: 49 testes estáticos aprovados.
- `make -n c3-build`: verificação de dry-run; não é compilação.
- ZIP validado com `unzip -t`.
- Rust/Cargo e ISO não executados neste ambiente; teste físico pendente no Surface Go.

## Interpretação esperada

O relatório permitirá distinguir leitura inválida enquanto o SoC dorme, dispositivo inacessível, ROM ainda não inicializada e eventual sinalização de `FW_IND_INITIALIZED`. Nenhum resultado é presumido antes do teste físico.
