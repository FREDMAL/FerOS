# C3.143 — BeOS IPC WaitQueue Integration

## Objetivo

Conectar o bloqueio de `recv` à fila de espera identificada pelo endpoint IPC, aproveitando as primitivas e o estado `WaitQueue` da C3.142.

## Implementação

- Ao retornar de `recv` bloqueante (`RAW_BLOCKED`), o kernel registra a thread em `WaitQueue` usando o endpoint IPC como identificador estável.
- Antes de selecionar uma tarefa, o scheduler revalida endpoints em espera. Quando `IPC.pending(endpoint) > 0`, a thread volta a `Ready`, recebe boost de evento e o `recv` é reexecutado.
- A verificação ocorre sob a serialização do scheduler, evitando que a transição para bloqueado e a observação de mensagem fiquem separadas por uma janela sem proteção.
- Filas genéricas que não correspondem ao endpoint continuam dependendo de `wake_waiter`; mensagens em outro endpoint não as acordam.

## Limites explícitos

Esta etapa integra o caminho de recepção IPC. `thread_join` ainda retorna `EAGAIN` quando a thread alvo está ativa; a espera bloqueante de join exige armazenar a relação alvo/esperador e acordar o chamador na saída da thread. Os caminhos de I/O de driver ainda usam seus protocolos `DrvWait`/IRQ próprios e não foram convertidos integralmente para WaitQueue. Não declarar essas integrações como concluídas.

## Validação

Testes unitários adicionados para: acordar automaticamente `recv` quando o endpoint recebe mensagem; manter filas não-IPC bloqueadas até wake explícito. Execute `cargo test` e `make iso` no host Rust do projeto.
