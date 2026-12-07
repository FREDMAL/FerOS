Fer v0.24.2 — Etapa H1 / C3.78

Leia docs/ETAPA-H1-BENCHMARK-BASELINE.md para metodologia, escopo e limites.

Validacao estatica: make h1-contracts
Build completo: make iso (requer toolchain nightly + rust-src + target x86_64-unknown-none e dependencias descritas no README).
Capturar logs seriais com [H1] BEGIN e [H1] END. Comparar: python3 scripts/compare-h1.py antes.log depois.log --out relatorio-h1.md --json relatorio-h1.json
O comparador verifica BEGIN/END, duplicatas, unidades e direcao de melhora; ausencias e NOT_MEASURED nunca viram zero.

Os benchmarks sao somente leitura e nao habilitam DMA, VT-d nem preempcao. Ciclos TSC nao sao nanossegundos sem calibracao.
