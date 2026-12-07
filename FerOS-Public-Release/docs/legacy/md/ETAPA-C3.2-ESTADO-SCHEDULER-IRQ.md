# Fer v0.24.1 — Etapa C3.2: estado do scheduler acessível à IRQ

## Resultado

Criado um bloco de controle IRQ-safe (`SchedulerIrqState`) composto exclusivamente por atomics. A IRQ0 pode observar qual slot de usuário está ativo, contabilizar ticks, consumir o quantum e marcar `reschedule_pending`, sem acessar `Sched`, `PROCS` ou referências Rust mutáveis.

## Implementação

### `kernel/src/sched.rs`
- `SchedulerIrqState` com `AtomicUsize`, `AtomicU64`, `AtomicU8` e `AtomicBool`.
- `IRQ_STATE` global.
- `publish_running(slot)` publica o slot e reinicia quantum.
- `clear_running()` marca que não há processo de usuário elegível para contagem.
- `on_timer_tick()` contabiliza tick e consome quantum de 5 ticks.
- `reschedule_pending` é sinalizado na expiração.
- Testes unitários de quantum e estado sem tarefa.

### `kernel/src/kernel.rs`
- Publica o slot antes de entrar em Ring 3.
- Limpa o estado ao retornar ao laço cooperativo.
- A IRQ0 atualiza o estado atômico apenas quando interrompe Ring 3.
- Durante a execução do driver auxiliar, suspende a contabilização do quantum do processo chamador e restaura a publicação ao retornar.

## Garantias e limites

- O handler de IRQ não adquire locks, não cria referências `&mut` e não acessa o `Sched` local.
- Os atomics usados são nativos em x86_64; o alvo atual é single-core.
- `reschedule_pending` é apenas um pedido/sinalizador. Ainda não existe troca de contexto no handler.
- O `Sched` de política continua local a `run_group`; sua migração para uma máquina de estados persistente/IRQ-safe e o contrato de frames ficam para as próximas subetapas.
- A preempção continua DESABILITADA. Não habilitar IRQ0 para trocar tarefas com base apenas nesta entrega.

## Validação

- Revisão estática dos caminhos de publicação/limpeza.
- `trap.S` não foi alterado nesta etapa.
- Compilação Rust e testes unitários não executados: `cargo`, `rustc` e QEMU não estão disponíveis neste ambiente.
