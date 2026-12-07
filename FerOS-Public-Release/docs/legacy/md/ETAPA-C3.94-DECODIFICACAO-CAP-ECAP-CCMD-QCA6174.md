# Fer 0.24.2 — C3.94 decodificação CAP/ECAP/CCMD VT-d

## Objetivo
Decodificar offline os valores brutos lidos no Surface Go 1 pela C3.93. Esta etapa não faz uma nova leitura MMIO e não escreve em PCI/VT-d.

## Valores de entrada observados na C3.93

| Unidade | CAP | ECAP | CCMD |
|---|---|---|---|
| DRHD#1 (`0xFED90000`) | `0x01c0000c40660462` | `0x0000019e2ff0505e` | `0x0800000000000000` |
| DRHD#2 (`0xFED91000`) | `0x00d2008c40660462` | `0x0000000000f050da` | `0x0000000000000000` |

## Decodificação relevante

- Ambas as unidades declaram `SAGAW=0x4` (AGAW de 48 bits suportado), mas `MGAW=39`, limitando a largura de endereçamento DMA reportada a 39 bits.
- Ambas reportam `ND=2`, equivalente a 256 domínios, `SPS=0x3` (páginas supergrandes de 2 MiB e 1 GiB), `FRO=0x400` e `NFR=1`.
- DRHD#2 declara `QI=1`, `IR=1`, `EIM=1`, `PT=1` e `SC=1`; isso são capacidades reportadas, não prova de filas ou tabelas ativas.
- DRHD#1 declara `QI=1`, `DI=1`, `IR=1`, `EIM=1`, `PT=1`; DRHD#2 declara `QI=1`, `IR=1`, `EIM=1`, `PT=1`, `SC=1`.
- DRHD#1 `CCMD=0x0800000000000000`: `ICC=0`, `CIRQ=0`, `CAIG=1`. Sem `ICC`, o snapshot não indica pedido de invalidação ativo; os demais campos não devem ser tratados como operação pendente.
- A QCA6174 é candidata declarativa a DRHD#2 via `INCLUDE_ALL`; isso não comprova que tabelas Root/Context e second-level válidas estejam publicadas.

## Gate de segurança

Permanece BLOQUEADO. Não publicar `RTADDR`, não escrever `GCMD`/`CCMD`, não ativar `GCMD.TE`, não ligar Bus Master, não iniciar CE e não enviar firmware. Antes disso, ainda é necessário validar o mapa físico de memória, todos os agentes DMA ativos, as políticas RMRR e o tratamento de faults, e construir contextos individualizados sem interferir nos dispositivos que já usam DMA.

## Testes

`python3 scripts/test-c393-dmar-unit-registers.py` e `python3 scripts/test-c394-dmar-capability-decode.py` verificam contratos estáticos. Não equivalem a compilação Rust, geração de ISO ou teste físico no Surface Go.
