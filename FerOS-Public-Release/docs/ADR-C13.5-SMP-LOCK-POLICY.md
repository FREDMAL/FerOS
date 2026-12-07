# ADR C13.5 — SMP foundation e política de locks

## Objetivo

Estabelecer contratos mínimos para a futura execução em múltiplos CPUs sem
ativar APIC, enviar IPI ou iniciar APs nesta etapa.

## Registro de CPUs

- Cada CPU recebe um índice lógico fixo (slot).
- Estados: `Offline -> Claiming -> Starting -> Online` ou `Starting -> Failed`.
- A transição de reserva usa CAS; o estado `Starting` é publicado com Release
  somente depois de armazenar o APIC ID.
- Leitores usam Acquire. `UNKNOWN_APIC_ID` deve ser usado até existir leitura
  real do ID local do APIC.
- Um CPU em `Starting` ou `Failed` não é contado como online.

## Política de locks

1. `SpinLock` protege dados compartilhados entre CPUs, mas não desabilita IRQs.
2. `IrqSpinLock` é obrigatório quando o mesmo dado puder ser acessado por
   contexto normal e por uma IRQ local.
3. Não adquirir o mesmo lock recursivamente.
4. Não dormir, fazer I/O bloqueante ou aguardar evento enquanto mantém spinlock.
5. Manter seções críticas curtas.
6. Ao introduzir mais de um lock, documentar ordem global de aquisição e nunca
   inverter essa ordem.
7. Não habilitar interrupções/APIC nem iniciar APs nesta etapa.

## Limites explícitos

O registro é uma estrutura de software. Não faz descoberta ACPI/MADT, leitura
de APIC ID, inicialização de LAPIC, trampoline, SIPI, TSC sincronizado, IPI,
TLB shootdown ou teste SMP real. A execução atual continua BSP-only.
