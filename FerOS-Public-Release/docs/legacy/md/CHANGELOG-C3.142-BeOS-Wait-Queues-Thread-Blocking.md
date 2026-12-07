# C3.142 — BeOS Wait Queues & Thread Blocking

## Entregue
- `WaitQueue<N>` FIFO limitada, sem heap, que armazena slots de thread.
- Operações `enqueue`, `wake_one`, `wake_all`, `remove`, `len` e `capacity`.
- Erros explícitos para fila cheia e inscrição duplicada.
- Novo estado `TaskState::WaitQueue` e APIs `Sched::block_on_wait_queue`, `wake_waiter` e `wait_queue_id`.
- Threads aguardando evento externo deixam o scheduler em `Idle`, não são classificadas como deadlock.
- Acordar uma thread a devolve a `Ready` e ativa o boost interativo existente.

## Protocolo de uso
O chamador deve serializar a fila e o scheduler sob a mesma trava do kernel: registrar o slot na fila, marcar a thread com `block_on_wait_queue`, e ao sinalizar retirar o slot com `wake_one`/`wake_all` antes de chamar `wake_waiter`. Isso evita acordar slots que já terminaram e mantém a ordem FIFO.

## Limites desta etapa
A primitiva e o estado do scheduler estão implementados e testados, mas ainda não foram conectados a syscalls públicas nem a todos os produtores de eventos (IPC, I/O, join). Não há suspensão de frames de Ring 0: a troca continua ocorrendo somente nas fronteiras já existentes de retorno ao kernel. A integração de cada subsistema deve seguir em etapas próprias.
