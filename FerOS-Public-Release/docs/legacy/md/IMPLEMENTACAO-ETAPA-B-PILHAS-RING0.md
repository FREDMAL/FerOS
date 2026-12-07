# Fer v0.24.1 — Etapa B: pilhas Ring0 dedicadas por tarefa

## Objetivo

Preparar a separação de contexto privilegiado antes de implementar preempção. Cada slot de processo e o driver persistente passam a usar uma pilha Ring0 dedicada. A mesma ponta de pilha é publicada em `SYSCALL_KERNEL_RSP` (entrada SYSCALL) e em `TSS.RSP0` (interrupções/exceções originadas em Ring3).

## Alterações

- `kernel/src/arch.rs`
  - Criado pool estático de 9 pilhas: 8 slots de processos (`MAX_PROCS`) e 1 slot para o driver persistente.
  - Cada pilha tem 32 KiB e uma página de guarda imediatamente antes dela.
  - `guard_pages()` agora enumera as guard pages do fallback, IST1 e todas as pilhas por tarefa.
  - `select_task_kernel_stack(slot)` seleciona a pilha e atualiza tanto `SYSCALL_KERNEL_RSP` quanto `TSS.RSP0`.
  - As pilhas são pintadas com o padrão de diagnóstico durante `init_gdt_tss`.
- `kernel/src/mm.rs`
  - O mapeamento definitivo do kernel passa a deixar sem mapeamento todas as novas guard pages.
- `kernel/src/kernel.rs`
  - O driver seleciona o slot reservado antes de entrar em Ring3.
  - Cada processo seleciona seu próprio slot antes de cada entrada em Ring3, inclusive após chamadas auxiliares ao driver.

## Segurança e limites desta etapa

- **Preempção continua desabilitada.** Esta mudança não habilita interrupções no kernel nem troca de tarefa dentro de um IRQ.
- As pilhas são dedicadas por slot, mas o escalonador ainda executa tarefas nas fronteiras do kernel.
- O pool é estático e consome aproximadamente 288 KiB de `.bss` (9 × 32 KiB mais 9 páginas de guarda).
- A pilha de fallback global permanece para inicialização e caminhos anteriores à primeira entrada em Ring3.
- A seleção é válida no modelo atual single-core. SMP exigirá estado de pilha e TSS por CPU.

## Validação

A inspeção estática confirmou:

- os 8 slots de processo e o slot do driver estão cobertos;
- `SYSCALL_KERNEL_RSP` e `TSS.RSP0` recebem o mesmo topo;
- as guard pages são incluídas na filtragem de mapeamento do kernel;
- o slot do processo é selecionado novamente antes de reentrar após serviços auxiliares.
- os arquivos alterados mantêm contagem equilibrada de delimitadores.

**Build e testes não executados:** `cargo`, `rustc` e QEMU não estão instalados/disponíveis nesta sessão. Esta entrega deve ser compilada e testada antes de habilitar qualquer preempção.

## Critérios de aceitação pendentes

1. `cargo test --target x86_64-unknown-linux-gnu --workspace` (ou `make test`) passa.
2. `make iso` gera a imagem sem erro.
3. `make test-qemu` completa o boot e os testes existentes.
4. Teste específico: syscall em cada processo usa o topo correto, sem sobrescrever pilhas de outras tarefas.
5. Teste específico: overflow de uma pilha Ring0 atinge sua guard page e gera falha diagnosticável.
6. Teste específico: o driver de disco usa seu slot e, ao retornar, o processo chamador volta a usar o próprio slot.

## Próxima etapa

Implementar e validar um `TrapContext` completo e uma rotina de retorno de IRQ que permita salvar/restaurar o contexto de usuário. Somente depois disso implementar preempção por quantum, inicialmente atrás de uma feature flag e mantendo-a desligada por padrão.
