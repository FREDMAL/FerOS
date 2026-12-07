# Fer v0.24.1 — Etapa C3: auditoria de prontidão para preempção

**Resultado: C3 bloqueada para ativação segura.** Esta entrega registra o bloqueador estrutural encontrado e define a refatoração necessária. Não liga a preempção nem altera o fluxo de execução do kernel.

## 1. Bloqueador crítico encontrado

O estado de continuação salvo por `enter_ctx` não é suficiente para permitir múltiplas tarefas suspensas simultaneamente.

Em `kernel/src/trap.S`, `enter_ctx` salva os registradores callee-saved e o RSP do chamador em `SAVED_KERNEL_RSP_BY_TASK[CURRENT_TASK_SLOT]`. Porém, as chamadas a `enter_ctx` são feitas pelo mesmo laço `run_group` em `kernel/src/kernel.rs`.

Consequência: embora cada slot armazene um valor de RSP, esse RSP aponta para o mesmo stack de execução do laço do escalonador. Se a IRQ0 alternar para outro processo antes que a primeira chamada retorne, as continuações de chamadas diferentes podem se sobrepor/compartilhar o mesmo stack. Um array de RSPs não transforma um stack físico compartilhado em stacks independentes.

## 2. Outros bloqueadores

1. **Stack de chamada e stack de interrupção:** `select_task_kernel_stack()` seleciona a pilha que alimenta `TSS.RSP0` e `SYSCALL_KERNEL_RSP`; a continuação de `enter_ctx` é salva no stack do chamador. A arquitetura precisa definir explicitamente stacks distintos para continuação/supervisor e entrada de IRQ/syscall, ou uma única pilha por tarefa com layout e limites provados sem sobreposição.
2. **Estado do escalonador:** `Sched` é local a `run_group`; `exception_dispatch()` não tem acesso seguro ao objeto nem a uma operação de agendamento IRQ-safe.
3. **Estado de processo:** `PROCS`, `CUR`, `TICKS` e `DEADLINE` são globais mutáveis. A transição de IRQ precisa atualizar o estado de execução e a tarefa corrente em uma única seção crítica, com invariantes documentados.
4. **Retorno de interrupção:** `isr_common` sempre restaura o frame que recebeu. Ainda não existe contrato para o dispatcher devolver um frame alternativo, validar o frame e fazer `iretq` para outro processo.
5. **Primeiro despacho:** um processo ainda não interrompido não possui frame de IRQ. É necessário construir um frame sintético que corresponda exatamente à ordem de pushes de `isr_common` e ao frame de retorno da CPU.
6. **CR3 e pilhas privilegiadas:** ao trocar de tarefa, CR3, TSS.RSP0, `SYSCALL_KERNEL_RSP`, slot corrente e ponteiro do frame precisam corresponder ao mesmo processo antes do retorno ao userland.
7. **FPU/SSE:** `fx_save`/`fx_restore` hoje cercam a chamada `enter_ctx` no laço do kernel. Uma troca dentro da IRQ exige salvar o estado da tarefa interrompida e restaurar o da próxima tarefa sem usar SSE no kernel e sem permitir estado misturado.
8. **Watchdog e quantum:** o watchdog atual usa `DEADLINE` global para a execução corrente; o quantum por processo ainda não está conectado à IRQ0. Ambos precisam ser definidos em termos de tarefa corrente e ticks contabilizados.

## 3. Refatoração obrigatória antes de C3 funcional

### C3.1 — Contextos de kernel independentes
- Criar um stack de continuação/supervisor independente por tarefa.
- Separar formalmente esse stack do stack de entrada de IRQ/syscall, ou provar por layout que não há sobreposição.
- Fazer a chamada de entrada em Ring 3 ocorrer no stack pertencente à tarefa.
- Remover qualquer dependência de um stack compartilhado para chamadas suspensas.

### C3.2 — Estado de escalonamento acessível à IRQ
- Definir um estado global/per-CPU de scheduler com acesso IRQ-safe.
- Mover ou encapsular a tabela de estados e a decisão `pick_next` para esse estado.
- Não manter referências Rust (`&mut`) vivas através de execução em Ring 3/IRQ.
- Manter IRQ desabilitada durante mutações de scheduler e transição de CR3/stack.

### C3.3 — Frame de retorno uniforme
- Definir `TrapFrame` como ABI única de entrada/retorno.
- Implementar `isr_common` para aceitar o ponteiro de frame escolhido pelo dispatcher.
- Construir frame sintético para primeira execução.
- Validar CS/SS/RIP/RSP/RFLAGS e endereços canônicos antes de `iretq`.

### C3.4 — Troca de recursos
- Trocar CR3 e pilhas privilegiadas como uma única operação lógica.
- Salvar/restaurar FPU/SSE por tarefa (FXSAVE/FXRSTOR ou XSAVE/ XRSTOR após checar CPUID e configurar OSXSAVE).
- Atualizar quantum e watchdog por tarefa.
- Tratar estados Ready, Running, Blocked, Done e falha.

## 4. Critérios de aceite

A preempção só poderá ser habilitada quando todos estes testes passarem:

- [ ] Dois processos CPU-bound alternam sem syscall voluntária.
- [ ] Cada processo mantém RSP/RIP e registradores GPR após milhares de preempções.
- [ ] Uma syscall após preempção retorna ao processo correto.
- [ ] Page fault em Ring 3 encerra somente o processo culpado.
- [ ] CR3, TSS.RSP0 e `SYSCALL_KERNEL_RSP` correspondem sempre ao processo corrente.
- [ ] Estado x87/SSE não vaza entre processos.
- [ ] Bloqueio, sleep, exit e watchdog continuam funcionando.
- [ ] Stress test com todos os slots de processo.
- [ ] Build bare-metal, ISO e QEMU executados em CI.

## 5. Estado desta entrega

- Código de preempção: **não ativado**.
- Troca de frame na IRQ0: **não implementada**.
- Refatoração de stacks independentes: **pendente**.
- Build Rust/QEMU: **não executado neste ambiente** (ferramentas ausentes).
- Código-base: preservado a partir da entrega C2.

Esta etapa evita introduzir uma troca de contexto que poderia corromper o stack do kernel. A próxima alteração de código deve começar por C3.1, não por um `iretq` alternativo diretamente na IRQ0.
