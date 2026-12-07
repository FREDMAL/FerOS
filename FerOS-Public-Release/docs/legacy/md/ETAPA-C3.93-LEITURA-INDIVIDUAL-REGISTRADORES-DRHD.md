# Fer — Etapa C3.93: leitura individual dos registradores DRHD

## Objetivo

A C3.92 identificou duas unidades DRHD no segmento 0: DRHD#1 (`0xFED90000`, `include_all=false`) e DRHD#2 (`0xFED91000`, `include_all=true`). A leitura VT-d anterior selecionava apenas a unidade `include_all`, portanto não demonstrava o estado individual da DRHD#1. A C3.93 acrescenta uma syscall estritamente somente-leitura para selecionar cada DRHD pela ordem ACPI.

## O que mudou

- Nova syscall `SYS_VTD_UNIT_READ` (50), limitada a índice de unidade 0..15 e seletor de registrador 0..7.
- O kernel valida uma única tabela DMAR, tamanho, checksum, limites de cada estrutura DRHD, segmento 0, base alinhada e janela de registradores abaixo de 4 GiB.
- Somente os registradores VER, CAP, ECAP, GCMD, GSTS, RTADDR, CCMD e FSTS podem ser lidos.
- A janela MMIO é mapeada como somente-leitura no kernel; nenhuma escrita é realizada.
- O relatório registra cada unidade separadamente e compara GCMD.TE, GSTS.TES e RTADDR.

## Limites de segurança

- Não escreve GCMD, GSTS, RTADDR, CCMD ou FSTS.
- Não publica Root/Context Tables, não liga tradução VT-d, não altera COMMAND/Bus Master e não inicia CE, firmware ou DMA.
- Uma leitura coerente dos registradores não comprova Context Entries, tabelas second-level, tratamento de faults, invalidação nem isolamento efetivo.
- A associação da QCA6174 à DRHD#2 por `INCLUDE_ALL` continua sendo apenas candidata declarativa.

## Como executar no Surface Go

Configurações → Rede → **Wi-Fi · registradores individuais das unidades DRHD (C3.93)**.

Relatório: `/downloads/wifi-qca6174-dmar-unit-registers-c393.txt`.

## Verificação

O teste `scripts/test-c393-dmar-unit-registers.py` verifica os contratos estáticos. Compilação Rust/ISO e validação física no Surface Go precisam ocorrer no ambiente de build/hardware e não são declaradas como concluídas.
