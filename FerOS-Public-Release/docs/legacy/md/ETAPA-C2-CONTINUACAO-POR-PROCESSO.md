# Fer v0.24.1 — Etapa C2: continuação por processo

## Escopo desta entrega

Esta etapa remove o ponto único `SAVED_KERNEL_RSP` do caminho `enter_ctx`/`resume_kernel` e cria estado de continuação associado a cada slot. Também adiciona um contrato Rust para capturar um frame de IRQ de Ring 3 por processo.

### Alterações

- `kernel/src/arch.rs`
  - Adicionado `CURRENT_TASK_SLOT`.
  - Adicionado `SAVED_KERNEL_RSP_BY_TASK`, com um RSP por slot de processo e um slot reservado ao driver.
  - `select_task_kernel_stack(slot)` agora seleciona também o slot usado pelo Assembly.
- `kernel/src/trap.S`
  - `enter_ctx` grava a continuação do chamador no índice `CURRENT_TASK_SLOT`.
  - `resume_kernel` retoma a continuação do mesmo slot.
  - Não existe mais referência ao símbolo global único `SAVED_KERNEL_RSP`.
- `kernel/src/process.rs`
  - Adicionado `KernelContinuation`, com RSP salvo, cópia de `TrapFrame` e estado de validade.
  - Captura aceita somente frames originados em Ring 3 e rejeita RSP nulo, não alinhado ou não canônico.
  - Cada processo recebe uma continuação e um `QuantumBudget` próprios.
  - Testes unitários para captura válida, rejeição de frame de Ring 0 e validação do RSP.

## Limite importante: ainda não é preempção real

A troca automática de tarefa dentro da IRQ0 continua desligada. O dispatcher atual (`exception_dispatch`) retorna para o mesmo frame de interrupção; ele ainda não escolhe outro frame e não restaura outro processo com `iretq`.

A continuação Rust `KernelContinuation` é o contrato de dados para essa implementação, mas ainda não está conectada a um dispatcher que altere o frame de retorno. O estado x87/SSE também continua sendo salvo/restaurado nas fronteiras existentes, não em cada IRQ de preempção.

Portanto, esta entrega corrige o compartilhamento indevido do RSP de retorno de `enter_ctx`, mas não deve ser anunciada como escalonador preemptivo funcional.

## Validação executada

- `as --64 -o /tmp/fer-trap-c2.o kernel/src/trap.S`: **passou** (sintaxe Assembly aceita).
- Inspeção dos símbolos do objeto: `enter_ctx` e `resume_kernel` presentes; referências a `SAVED_KERNEL_RSP_BY_TASK` e `CURRENT_TASK_SLOT` resolvidas como símbolos externos esperados.
- Busca estática: nenhuma referência restante a `SAVED_KERNEL_RSP` (símbolo global antigo) no código-fonte.

## Validação pendente

Não foi possível executar `cargo test`, `cargo build`, `make iso` ou QEMU nesta sessão: `cargo`, `rustc` e `qemu-system-x86_64` não estão instalados/disponíveis.

## Próxima etapa C3

1. Criar frame de primeiro despacho compatível com o layout de `isr_common`.
2. Implementar caminho de IRQ0 que capture o frame atual, escolha a próxima tarefa pronta e retorne pelo frame dela.
3. Atualizar CR3, TSS.RSP0, pilha de syscall e estado FPU/SSE de forma atômica com IF=0.
4. Definir o tratamento de tarefa nova, bloqueada, encerrada e interrompida.
5. Manter a troca de tarefas atrás de feature flag até testes QEMU cobrirem alternância, syscall, bloqueio, fault, watchdog e preservação de registradores.
