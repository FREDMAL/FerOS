# Fer — Etapa C3.5: contrato de selecao e validacao de contexto

## Objetivo
Ligar o banco de quadros persistidos da C3.4 ao contrato do escalonador, distinguindo tarefas que precisam iniciar por `UserCtx` daquelas que ja possuem um `TrapFrame` de Ring 3 salvo.

## Alteracoes
- `kernel/src/arch.rs`: adicionada `validated_user_trap_frame(slot)`. A funcao so retorna um snapshot previamente publicado, alinhado em 16 bytes, com CS e SS em DPL3 e bit reservado de RFLAGS presente.
- `kernel/src/kernel.rs`: o dispatcher valida o snapshot salvo antes de devolve-lo ao Assembly. Se a validacao falhar, mantem o quadro original da interrupcao.
- `kernel/src/sched.rs`: adicionados `ContextPick` (`RunFresh`, `RunSaved`, `Deadlock`, `AllDone`, `Idle`) e `Sched::pick_with_context`, que classifica a proxima tarefa conforme a disponibilidade de contexto persistido.
- Testes unitarios novos cobrem a distincao entre tarefa nova e salva e a preservacao dos estados Idle/Deadlock/AllDone.

## Limites deliberados
- `pick_with_context` e uma API de selecao/teste; o loop principal ainda usa o escalonamento cooperativo legado.
- Nenhum `TrapFrame` alternativo e restaurado como troca de tarefa nesta etapa.
- Nao foi habilitada preempcao. Antes disso ainda e necessario integrar o estado de CR3, TSS/RSP0, pilha de syscall, continuacao Rust e FPU/SSE por tarefa, alem de executar testes em QEMU.
- A compilacao Rust e os testes nao foram executados neste ambiente se `cargo`/`rustc` nao estiverem instalados.

## Arquivos modificados
- `kernel/src/arch.rs`
- `kernel/src/kernel.rs`
- `kernel/src/sched.rs`
- `CHANGELOG.md`
