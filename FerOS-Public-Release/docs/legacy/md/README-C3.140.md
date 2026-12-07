# FerOS C3.140 — BeOS SMP Scheduler

## Objetivo

Evoluir o scheduler SMP existente sem criar uma segunda implementação. O C3.129/C3.135 já fornecia
seleção por CPU, afinidade de fila (`home`) e work-stealing. O C3.140 acrescenta política explícita
de prioridade por thread, afinidade de CPU configurável e métricas de despacho/migração.

## Política implementada

- Quatro níveis: `Idle`, `Normal`, `High` e `Realtime`.
- Prioridade mais alta é examinada primeiro.
- Round-robin permanece dentro do mesmo nível.
- O boost interativo continua tendo precedência por evento, mas respeita afinidade.
- Cada thread recebe por padrão afinidade para todas as 32 CPUs.
- `set_affinity` rejeita máscara zero e invalida o `home` antigo se ele não for permitido.
- Work-stealing só escolhe thread elegível para a CPU que está procurando trabalho.
- Uma thread pronta, mas vinculada a outra CPU, causa `Idle` neste CPU, nunca falso `Deadlock`.
- Contadores por CPU e migrações registram os despachos e roubos reais.

## APIs

- `set_priority(slot, Priority)` / `priority(slot)`
- `set_affinity(slot, mask)` / `affinity(slot)`
- `cpu_mask(cpu)`
- `dispatches(cpu)` e `migrations()`

## Compatibilidade

- Mantém a estrutura única `Sched`, as filas por CPU e o algoritmo existente de work-stealing.
- Não altera `Process`, `UserCtx`, `SyscallFrame`, `trap.S` ou ABI de syscalls.
- Não adiciona syscall nova nesta etapa; prioridade e afinidade são APIs internas do scheduler.
- Não altera inicialização APIC, SIPI, timers ou quantidade de CPUs online.

## Testes

Foram adicionados testes unitários para precedência de prioridade, justiça no mesmo nível,
afinidade, mudança de afinidade, prevenção de falso deadlock e contadores de migração/dispatch.
Os contratos estáticos da etapa estão em `scripts/test-c3140-beos-smp-scheduler.py`.

A compilação Rust, ISO e boot QEMU dependem de toolchain disponível no ambiente.
