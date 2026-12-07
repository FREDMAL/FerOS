# C3.141 — BeOS Kernel Synchronization

## Objetivo

Adicionar uma camada `no_std` de sincronização para o kernel, alinhada ao modelo
BeOS/Haiku e compatível com o scheduler SMP C3.140. A implementação não cria
um scheduler alternativo nem uma tabela paralela de threads.

## Primitivas adicionadas

- `TicketLock<T>`: spinlock FIFO por ticket, com `lock`, `try_lock` e guarda RAII.
- `SpinLock<T>`: spinlock de exclusão mútua com `lock`, `try_lock` e guarda RAII.
- `KernelMutex<T`: alias explícito para o mutex spin-based desta etapa.
- `Semaphore`: contador atômico com `try_acquire`, `acquire`, `release` e proteção
  contra overflow.
- `ConditionVariable`: geração atômica com `notify_one`, `notify_all` e espera
  por mudança de geração.
- `LockTracker<N>`: rastreador explícito por CPU/contexto, com hierarquia de ranks,
  validação LIFO e capacidade limitada.

## Limites desta etapa

As esperas são ativas (`spin-wait`). `Semaphore::acquire` e
`ConditionVariable::wait_for_change` não colocam a thread para dormir e não
fazem handoff ao scheduler. `notify_one` e `notify_all` avançam a geração; a
distinção entre acordar uma ou todas as threads depende da futura integração
com filas de espera. O chamador deve revalidar seu predicado após retornar de
uma variável de condição.

O `LockTracker` é estado explícito: cada CPU/contexto deve manter sua própria
instância. A etapa não instala TLS, não desabilita interrupções automaticamente
e não detecta deadlocks globais. Não manter spinlocks durante I/O ou seções
longas.

## Integração

- Exportado em `crate::architecture::synchronization`.
- Reexportado pela fachada `crate::subsystems::synchronization`.
- Testes unitários incluídos no módulo.
- Contratos estáticos conectados ao alvo `test-c3-contracts` do Makefile.
