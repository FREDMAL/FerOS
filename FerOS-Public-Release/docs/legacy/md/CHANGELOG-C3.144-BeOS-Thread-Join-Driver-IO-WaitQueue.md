# C3.144 — BeOS Thread Join Blocking & Driver I/O Wait Queue

## Thread join bloqueante

- `SYS_THREAD_JOIN` continua recolhendo imediatamente um código de saída já publicado.
- Se o TID pertence a uma thread ainda viva, a chamada registra o slot numa fila nomeada pelo TID e bloqueia em `TaskState::WaitQueue`.
- O contexto salvo usa `UserCtx::retry_syscall`: ao acordar, a instrução `syscall` é repetida e revalida a condição sob a trava global. Isso evita perder uma saída ocorrida entre a checagem e a inscrição.
- A saída normal da thread publica seu código no processo dono, libera o slot e acorda todos os joiners daquele TID. Apenas um joiner recolhe o código; os demais recebem `ESRCH` após a revalidação.
- Auto-join continua retornando `EDEADLK`; TIDs inexistentes continuam retornando `ESRCH`.

## Driver I/O wait queue

- Foi reservado o identificador `DRIVER_IO_WAIT_QUEUE` e o scheduler oferece `wake_queue` para acordar todos os consumidores inscritos.
- A conclusão de uma transação ATA publica a notificação, inclusive quando o driver falha.
- **Limite deliberado:** o driver ATA atual continua síncrono e baseado em polling; nenhum processo consumidor é inscrito nessa fila ainda. A fila estabelece o contrato de notificação para a futura transição para IRQ/DMA, mas não transforma o ATA em driver assíncrono nesta etapa.

## Validação

- `scripts/test-c3144-beos-thread-join-driver-io.py` verifica os contratos estáticos.
- `cargo test`, compilação bare-metal, `make iso` e execução QEMU ainda precisam ser realizados no ambiente Rust do projeto.
