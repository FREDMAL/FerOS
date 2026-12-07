# Fer H1 — Baseline de desempenho (C3.78)

## Objetivo

Registrar uma linha de base reproduzivel antes de otimizar IPC, escalonador e memoria. A etapa nao altera politicas de DMA/VT-d, tabelas de pagina, drivers ou o modo de escalonamento.

## O que esta implementado

- `ipc_broker_pingpong_2way`: 256 amostras do broker IPC em Ring 0, send/receive 1→2 e 2→1. Mede o custo do broker/fila com spinlock; **nao** e IPC completo entre processos Ring 3.
- `scheduler_pick_policy_only`: 512 amostras da decisao round-robin (`Sched::pick`). **Nao** mede troca de contexto de CPU.
- `syscall_dispatch`: instrumenta ciclos no despacho Rust de syscalls realmente executadas durante os autotestes. Nao inclui a ida/volta completa SYSRET/Ring 3.
- `irq0_interval`: intervalos TSC entre entradas IRQ0 durante os autotestes. E uma medida de regularidade do tick, **nao** latencia de entrega da interrupcao.
- `kernel_frame_pool`: snapshot de capacidade, frames livres/alocados, maior sequencia contigua livre e fragmentacao estimada do pool fisico do kernel.
- Marcadores `NOT_MEASURED` para round-trip real de syscall, troca de contexto real e latencia de entrega IRQ. Esses itens exigem workloads Ring 3 controlados e/ou relogio de referencia independente.

## Unidade e interpretacao

Todos os tempos sao registrados em ciclos TSC. O projeto nao converte ciclos em ns/us porque ainda nao existe calibracao validada de frequencia TSC/invariante para este equipamento. Cada medicao tem escopo explicitado no campo `scope` ou `note`. O overhead de leitura TSC esta incluido nas amostras; compare sempre builds executados no mesmo equipamento, modo de energia e condicoes termicas.

## Execucao

1. Compile a ISO normalmente (`make iso`, com toolchain e dependencias do projeto).
2. Inicie no QEMU e no Surface Go. A linha de base do aparelho deve ser coletada no Surface Go.
3. Deixe os autotestes habilitados (nao use `fer.selftest=0`).
4. Capture o console serial desde `[H1] BEGIN` ate `[H1] END` e salve em `h1-before.log`.
5. Depois das futuras otimizacoes, salve a nova captura em `h1-after.log`.
6. Compare com `python3 scripts/compare-h1.py h1-before.log h1-after.log`.

## Relatorio

Cada metrica e emitida como uma linha `[H1] metric=... key=value`. O comparador calcula variacao percentual somente para metricas que possuem mesma unidade e campos numericos comparaveis. Para latencias/ciclos, valor negativo significa melhora; para `free` e `largest_free_run`, aumento e melhora. `NOT_MEASURED`/`NO_SAMPLES` nao sao convertidos em zero.

## Seguranca e limites

- O benchmark IPC usa uma instancia local do broker e endpoints temporarios 1 e 2; nao toca nos endpoints do sistema.
- O snapshot de memoria e somente leitura.
- A coleta de IRQ0 usa atomics e leitura TSC no handler existente; nao muda EOI, PIC, PIT nem habilita preempcao.
- O escalonador permanece `RoundRobinAtKernelBoundaries`.
- A regiao Multiboot2 desconhecida continua sem mapear/alocar; DMA e VT-d permanecem desativados.

## Aproximacoes que ainda faltam

H1 nao afirma cumprir 20–100 ns de IPC, nem fornece garantia de tempo real. Para medir isso corretamente sera necessario implementar um par de processos Ring 3 dedicados, um wrapper de syscall que leia TSC nos dois lados, um caminho de troca controlada entre duas tarefas e uma referencia independente para latencia IRQ. Essas sao etapas posteriores e separadas.
