# Fer — Etapa C3.11: integração controlada com o escalonador

## Base
- Entrada: `Fer-v0.24.1-Etapa-C3.10-Pilha-Rust-Privada.zip`
- Objetivo: conectar os contratos de seleção/contexto e o sinal de quantum ao loop cooperativo sem permitir uma troca de contexto insegura dentro da IRQ.

## Implementado
- `run_group` usa `Sched::pick_with_context` em vez de `Sched::pick`.
- O caminho operacional é explicitamente `ContextPick::RunFresh`, pois `UserCtx` continua sendo a fonte autoritativa do contexto cooperativo.
- `ContextPick::RunSaved` é recusado explicitamente com `unreachable!`: o scheduler ainda não está autorizado a restaurar um TrapFrame persistido, pois faltam protocolo de suspensão Ring0, coordenação de FPU/SSE e garantias sobre locks/guards.
- `SchedulerIrqState::take_reschedule_pending()` consome atomicamente o sinal de quantum uma única vez.
- `run_group` consome esse sinal somente depois de `enter_ctx` retornar ao kernel. O sinal não altera o fluxo da IRQ nem interrompe o processo; a seleção seguinte continua ocorrendo no loop cooperativo.
- Testes adicionados para consumo único do sinal e seleção `RunFresh` no caminho cooperativo.

## Comportamento e limites
A IRQ0 continua limitada a atualizar contadores/atomics e salvar um snapshot diagnóstico de TrapFrame de Ring 3. Não chama `Sched`, não acessa `PROCS` mutável e não escolhe outra tarefa. O quantum expirado fica pendente até uma fronteira cooperativa. Se a tarefa não fizer syscall/bloqueio/saída, ela continua executando; portanto C3.11 NÃO implementa preempção nem multitarefa preemptiva.

O `RunSaved` permanece deliberadamente inacessível pelo loop. Não usar `resume_saved_user_context` até que o contexto salvo, o FPU/SSE e o estado de kernel possam ser retomados com contrato completo e testes de estresse.

## Validação
- ZIP C3.10 de entrada íntegro (`testzip() == None`).
- Patch gerado e validado por `patch --dry-run` contra a base limpa.
- Assembly `trap.S` montado com GNU `as --64` (sem alterações funcionais esperadas).
- `cargo`, `rustc`, `rustfmt` e QEMU não estão disponíveis nesta sessão; compilação Rust, testes unitários e boot não foram executados.
