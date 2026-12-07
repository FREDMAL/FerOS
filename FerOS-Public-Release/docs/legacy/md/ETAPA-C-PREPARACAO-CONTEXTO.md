# Fer v0.24.1 — Etapa C1: preparação do contexto de preempção

## Escopo entregue

Esta entrega prepara e verifica os contratos de dados necessários para a preempção, mas **não liga a troca de tarefas dentro da IRQ**.

### Alterações

- `kernel/src/arch.rs`
  - Asserções em tempo de compilação para o layout de `TrapFrame` compartilhado com `trap.S`.
  - Método `TrapFrame::from_user()` para distinguir interrupções vindas do Ring 3.
- `kernel/src/process.rs`
  - `UserCtx::from_trap_frame()` captura os registradores do usuário e saneia RFLAGS.
  - Recusa frames originados no Ring 0, que não possuem RSP/SS empilhados pelo processador.
  - Testes para captura, preservação de registradores e remoção de IOPL/ID.
- `kernel/src/sched.rs`
  - `QuantumBudget` implementa orçamento de cinco ticks (50 ms com PIT a 100 Hz), reset e expiração sem underflow.
  - Teste unitário do orçamento.

## Por que a preempção ainda está desligada

O runtime atual chama `enter_ctx()` e usa o símbolo global `SAVED_KERNEL_RSP` para retornar ao único loop de escalonamento. Se uma IRQ simplesmente trocar para outro processo, o próximo `enter_ctx()` sobrescreverá esse estado global e a tarefa interrompida não terá uma continuação de kernel independente para retornar.

Além disso, `exception_dispatch()` pode encerrar o processo atual chamando `resume_kernel()`, e o timer atual só contabiliza ticks. A preempção real exige substituir essa continuação global por estado de retorno por tarefa, definir um caminho de primeiro despacho e de retorno de IRQ, salvar/restaurar FPU/SSE por troca e garantir que a IRQ só escolha contextos plenamente inicializados.

Ativar a troca agora poderia corromper a pilha do escalonador ou retornar ao processo errado. Portanto, esta etapa deliberadamente não modifica `trap.S` para alternar tarefas, não muda o comportamento de IRQ0 e não declara o sistema preemptivo.

## Validação

Testes adicionados, ainda pendentes de execução neste ambiente:

- layout `TrapFrame` compilado contra os offsets do stub;
- captura de frame Ring 3 e saneamento de flags;
- recusa de frame Ring 0;
- expiração e recarga do quantum.

Não foi possível executar `cargo test`, `make iso` ou QEMU: `cargo`, `rustc` e `qemu-system-x86_64` não estão disponíveis nesta sessão.

## Próxima etapa C2 necessária

1. Remover `SAVED_KERNEL_RSP` global e criar `KernelContinuation` por processo.
2. Projetar a ABI de `iretq` de primeiro despacho e retorno de IRQ.
3. Guardar ponteiro do frame de interrupção por processo, sem referências Rust vivas através da troca.
4. Fazer IRQ0 selecionar próximo contexto pronto e restaurar CR3/TSS.RSP0/FX state de forma consistente.
5. Manter preempção atrás de feature flag até passar testes QEMU de alternância, bloqueio, término, syscall e watchdog.
