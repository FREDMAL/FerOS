# Etapa C3.4 — banco de quadros de interrupção por tarefa

## Objetivo

Persistir o `TrapFrame` completo de cada tarefa em memória do kernel, sem depender da pilha temporária de entrada da ISR. O dispatcher pode devolver o endereço desse quadro ao stub Assembly, que já aceita um quadro alternativo desde a C3.3.

## Alterações

- Criado `SAVED_TRAP_FRAMES`, um banco indexado por slot, com cada quadro alinhado a 16 bytes.
- Criado estado de validade por slot e APIs `save_user_trap_frame`, `saved_user_trap_frame` e `clear_saved_user_trap_frame`.
- Na IRQ0 originada em Ring 3, `exception_dispatch` copia o quadro para o banco e devolve o endereço persistente.
- Ao selecionar o slot para uma nova entrada em Ring 3, o snapshot anterior é invalidado; o `UserCtx` do processo continua sendo a fonte autoritativa para retomadas cooperativas.
- O quadro salvo preserva registradores, vetor, código de erro e quadro de retorno `iretq` (RIP/CS/RFLAGS/RSP/SS).

## Limites e segurança

Esta etapa **não ativa preempção nem troca de tarefa**. A IRQ restaura o quadro da própria tarefa. O banco persistente é uma base para futura seleção de outro slot, mas uma troca real ainda precisa publicar atomicamente o contexto escolhido e coordenar CR3, TSS.RSP0, SYSCALL_KERNEL_RSP, continuação de kernel e estado FPU/SSE. Também é necessário validar o caminho completo com testes e QEMU antes de habilitar essa política.

## Validação

- `as --64 kernel/src/trap.S`: executado (o Assembly não foi alterado nesta etapa).
- Integridade do ZIP: verificada com `ZipFile.testzip()`.
- Compilação Rust, testes unitários, geração de ISO e boot QEMU: não executados; `cargo`, `rustc` e `qemu-system-x86_64` não estão disponíveis neste ambiente.
