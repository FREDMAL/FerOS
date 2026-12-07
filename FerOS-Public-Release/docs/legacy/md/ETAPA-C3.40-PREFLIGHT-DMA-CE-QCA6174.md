# C3.40 — Preflight seguro de DMA e Copy Engines do QCA6174

Base: C3.39 (mantem os diagnosticos PCI/MMIO/ROM e a base BMI da C3.38).

## Objetivo
Preparar e validar a memoria host necessaria aos Copy Engines antes de qualquer DMA real. O QCA6174 usa enderecos de descritor de 32 bits; por isso a arena deve ser contigua, alinhada a 4 KiB e terminar abaixo/ate 4 GiB.

## Implementacao
- `userland/athcore/src/preflight.rs`: valida endereco fisico, tamanho e `Ce::layout`.
- Reserva 64 paginas (256 KiB), suficiente para o layout host atual dos oito CEs (layout calculado pelo proprio `Ce::layout`).
- Registra offsets e profundidades dos aneis e buffers CE0..CE7.
- Faz um teste CPU-only no primeiro e ultimo byte da arena, depois limpa ambos.
- Ativacao manual: criar `/downloads/wifi-ce-preflight.cfg`.
- Resultado: `/downloads/wifi-ce-preflight-diagnostico.txt`.

## Limites de seguranca
Esta etapa NAO e a sequencia warm-reset do ath10k e NAO inicia a ROM. Nao habilita bus-master, nao escreve na BAR, nao programa CE, nao toca em interrupcoes, nao envia BMI nem firmware. Isso e intencional: os logs do Surface Go ainda mostram `FW_INDICATOR=0`, e o Linux alerta que resetar Copy Engines enquanto a CPU do alvo pode estar usando-os pode travar o controlador PCIe e o host. Antes de habilitar DMA real, e necessario validar no hardware o reset/estado do alvo e a ordem dos passos.

## Validacoes locais
- Testes de contrato Python e verificacoes de estrutura executadas.
- `make -n c3-build` (dry-run) executado.
- Compilacao Rust/ISO nao executadas neste ambiente (toolchain ausente).

## Proximo marco
Com o arquivo de diagnostico do Surface Go, implementar o primeiro reset controlado/CE0-CE1 em etapa separada, com mecanismo de desativacao do bus-master em todos os caminhos de erro.
