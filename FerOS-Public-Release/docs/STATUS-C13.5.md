# FerOS C13.5 — SMP Foundation e Política de Locks

## Implementado

- Registro fixo e genérico de CPUs (`CpuRegistry<N>`).
- Estados atômicos Offline, Claiming, Starting, Online e Failed.
- Reserva de slot com compare-exchange para impedir dupla reivindicação.
- Publicação de APIC ID antes de publicar `Starting`.
- Contagem de CPUs efetivamente online.
- `UNKNOWN_APIC_ID` para não fingir que o ID físico já é detectado.
- Política documentada de uso de `SpinLock` e `IrqSpinLock`.
- Testes unitários para registro BSP, ciclo de vida de AP e falha de startup.

## Não implementado nesta etapa

ACPI/MADT, descoberta real de CPUs, leitura do APIC ID, inicialização LAPIC,
trampoline de AP, INIT/SIPI, IPI, TLB shootdown e execução SMP real. O kernel
continua inicializando somente o BSP e mantém interrupções desabilitadas.

## Verificação

O ambiente de empacotamento não dispõe de `cargo`/`rustc`; portanto esta entrega
foi submetida a inspeção estática e validação de sintaxe dos scripts, mas ainda
precisa ser compilada e testada no Fedora do usuário.
