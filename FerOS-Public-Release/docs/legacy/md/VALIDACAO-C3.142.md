# Validação C3.142

- Fila FIFO limitada e sem alocação dinâmica.
- Duplicidade e overflow rejeitados explicitamente.
- Remoção seletiva e wake-all preservam a ordem dos slots restantes.
- Scheduler reconhece `WaitQueue` como bloqueio por evento externo.
- Wake explícito restaura `Ready`; wake duplicado é rejeitado.
- Mantidos `UserCtx`, `Process` e ABI de syscalls sem alteração.

Os testes estáticos da etapa verificam contratos de fonte; não substituem `cargo test`, `make iso` ou validação em QEMU/hardware.
