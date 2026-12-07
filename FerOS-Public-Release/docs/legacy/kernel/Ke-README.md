# Ke — Kernel Core

Scheduler e SMP, IPC, interrupções/arquitetura (HAL), timers, sincronização e código de execução do kernel.

- `sched.rs`: scheduler
- `smp.rs`, `smp_hw.rs`: SMP e infraestrutura de CPU
- `ipc.rs`, `shm.rs`: IPC e memória compartilhada
- `ring0/`: syscalls internas, scheduler Ring 0, MM Ring 0 e drivers internos
