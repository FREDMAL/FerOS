# C3.39 — Preflight de inicializacao da ROM QCA6174

## Objetivo
Avancar a investigacao do QCA6174 hw3.2 do Surface Go sem repetir resets experimentais nem habilitar DMA antes de existir um caminho de transporte validado.

## O que mudou
- Novo modulo `athcore::rom` com classificacao do FW_INDICATOR e snapshot de registradores conhecidos.
- O diagnostico da etapa 2 e o relatorio da etapa 3 passam a registrar chip ID, RTC_STATE, SOC_RESET_CONTROL, SOC_LF_TIMER_CONTROL0, CORE_CTRL, PCIE_INTR_ENABLE, SOC_GLOBAL_RESET e FW_INDICATOR.
- O snapshot e somente leitura; a unica escrita continua sendo PCIE_SOC_WAKE=1/0 da etapa 2.

## Interpretacao importante
FW_INDICATOR=0 significa que o bit INITIALIZED nao esta ativo. Isso nao prova falha da ROM: BMI e transportado pelos Copy Engines, que ainda nao foram inicializados. A sequencia Linux do QCA6174 e cold reset, espera do target, warm reset completo (inclui preparacao/reset dos CEs), nova inicializacao dos pipes e nova espera. O codigo anterior que apenas aplicava CPU warm reset nao reproduzia essa sequencia completa.

## Seguranca
Esta versao NAO faz cold reset, warm reset, escrita em SOC_RESET_CONTROL, limpeza do LF timer, reset de CE, DMA, bus-master ou transferencia de firmware. Nao tenta contornar o timeout com escritas especulativas. A proxima etapa, apos analisar o snapshot, deve implementar a sequencia ath10k CE/bootstrap com buffers DMA contiguos e validacao de enderecos antes de ativar o bus-master.

## Validacao
- Testes de contrato do novo snapshot: classificacao dos quatro estados e garantia de nenhuma escrita.
- Testes gerais do projeto devem ser executados no host de compilacao do usuario; este ambiente nao possui rustc/cargo.
