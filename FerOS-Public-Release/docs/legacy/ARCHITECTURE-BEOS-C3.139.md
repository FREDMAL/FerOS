# FerOS C3.139 — Team & Thread Manager

## Base real herdada da C3.138/C3.137

O C3.137 já implementava threads desde C3.134. Não seria correto introduzir
outro gerenciador paralelo. O runtime existente representa:
- Team pelo processo principal (`Process` com `owner=None`);
- worker thread por outra entrada `Process` com `owner=Some(leader_slot)`;
- PID do líder como identidade do Team;
- TID próprio por worker;
- raiz de espaço de endereçamento, capabilities, IPC e descritores herdados
  logicamente do líder;
- saída de thread via `RAW_THREAD_EXIT`, com código recolhido por `thread_join`;
- encerramento do Team aguardando workers ativos antes de liberar recursos.

## Implementação C3.139

- `architecture/team/model.rs`: descritores `Team` e `Thread`, IDs tipados
  `TeamId`/`ThreadId`, aliases `TeamIdentity`/`ThreadIdentity`, `ThreadKind`
  e erros de associação.
- `architecture/team/lifecycle.rs`: regras puras de pertencimento e condição
  de finalização.
- `Ke/kernel.rs::owner_of`: usa a resolução central de slot líder.
- `spawn_thread`: valida a identidade do Team antes de publicar a nova entrada.
- `try_finish_process`: usa a regra central para não finalizar o Team enquanto
  o líder executa ou houver worker registrado.
- `subsystems::team`: fachada de compatibilidade para o novo modelo.

## Garantias preservadas

- `UserCtx` repr(C), tamanho 144 bytes e offsets RIP/RSP/RFLAGS inalterados.
- `SyscallFrame` e ABI SYSCALL/SYSRET inalterados.
- `HAL/trap.S` inalterado.
- `Process` continua sendo a estrutura legada que o runtime e a tabela PROCS
  conhecem; não foi adicionada uma segunda tabela global de Team/Thread.
- `Sched`, `MAX_PROCS`, quantum e política de escalonamento não foram alterados.
- Espaço de endereçamento e recursos de Team só são liberados pelo ciclo de vida
  já existente em `process_die`/`try_finish_process`.

## Limites deliberados

C3.139 formaliza identidade e ciclo de vida Team/Thread; não muda ainda o
algoritmo do scheduler, a ABI de syscalls, pilhas, preempção ou prioridades.
Também não implementa Ports/Semaphores/Areas completos nem sincronização A/V.
Essas mudanças dependem de contratos e testes próprios nas próximas etapas.
