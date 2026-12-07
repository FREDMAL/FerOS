# Fer v0.24.2 — Etapa C3.79: relatório comparativo H1

## Base

- Base funcional: C3.78 / H1 High Performance Baseline.
- Arquitetura: híbrida; prioridade de desempenho.
- Hardware de referência: Surface Go.

## Alterações

- Comparador H1 agora valida marcadores BEGIN/END e sinaliza métricas duplicadas.
- Compara campos numéricos comuns apenas quando unidade e status são compatíveis.
- Compara `median`, `avg`, `p95`, `p99` e `max` para custos/latências, conforme disponibilidade.
- Para memória, compara maior bloco livre, páginas livres, fragmentação e páginas alocadas com direção de melhora apropriada.
- Gera relatório Markdown e, opcionalmente, JSON estruturado.
- Métricas `NOT_MEASURED`, `NO_SAMPLES`, ausentes e unidades divergentes permanecem não comparáveis; nunca viram zero.
- Adicionados testes isolados para direção de melhora, fragmentação, ausência, unidade divergente e integridade da captura.

## Segurança e limites preservados

- Não ativa preempção nem troca de contexto real.
- Não altera ABI de syscall, paginação, drivers, DMA, VT-d, MMIO ou política PCI.
- Não converte ciclos TSC em ns/us sem calibração validada.
- Touchscreen, áudio, bateria, carregador e indicadores permanecem sem alterações.

## Como usar

```sh
make h1-contracts
python3 scripts/compare-h1.py h1-before.log h1-after.log --out relatorio-h1.md --json relatorio-h1.json
```

## Validação

Esta etapa deve ser validada com os contratos Python e `make c3-build-inputs`. Build Rust, ISO, QEMU e boot no Surface Go dependem da toolchain/ambiente de desenvolvimento e não são declarados como executados aqui.
