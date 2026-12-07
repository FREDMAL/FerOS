# Fer v0.24.1 — Etapa C3.1: pilhas independentes

## Resultado

Implementada a separação física entre:
- **Pilha de entrada por tarefa:** usada por `TSS.RSP0` e `SYSCALL_KERNEL_RSP` para entradas de IRQ/syscall vindas do Ring 3.
- **Pilha de continuação por tarefa:** usada por `enter_ctx` para guardar os registradores callee-saved e suspender a continuação do processo.
- **Pilha de guarda:** uma página não mapeada antes de cada uma das pilhas acima.

Cada slot (processos + driver persistente) recebe ambas as pilhas de 32 KiB, cada uma precedida por 4 KiB de guarda.

## Alterações

### `kernel/src/arch.rs`
- Criada `TASK_CONT_STACKS`, separada de `TASK_STACKS`.
- Criada a tabela exportada `TASK_CONT_STACK_TOPS`.
- `select_task_kernel_stack(slot)` agora seleciona e publica os topos das pilhas de entrada e continuação.
- `guard_pages()` inclui as duas famílias de pilhas.
- Adicionada assertiva de tamanho/layout de `GuardedStack`.
- Criado `SAVED_CALLER_RSP_BY_TASK` para preservar o RSP do chamador Rust separadamente do RSP privado da continuação.

### `kernel/src/trap.S`
- `enter_ctx` guarda o RSP original do chamador e muda para a pilha de continuação privada antes de salvar registradores.
- `SAVED_KERNEL_RSP_BY_TASK` passa a apontar para o frame de continuação privado.
- `resume_kernel` restaura os registradores a partir da pilha privada e só então retorna ao RSP original do chamador.
- Slot sem pilha de continuação configurada cai em `ud2`, em vez de prosseguir com RSP nulo.

### `kernel/src/mm.rs`
- A lista de páginas de guarda foi ampliada para cobrir pilhas de entrada e continuação de todos os slots.

## Limites importantes

Esta é a etapa C3.1, não a preempção. A ativação de IRQ0 ainda está desligada.

A pilha de ativação Rust do laço `run_group` continua pertencendo ao scheduler cooperativo. A C3.1 remove o uso dessa pilha como armazenamento dos registradores callee-saved da continuação `enter_ctx`, mas não cria ainda um scheduler Rust independente por tarefa. Isso exige a C3.2/C3.3: contexto de kernel por tarefa, estado do scheduler IRQ-safe e contrato de frame de retorno.

Não se deve habilitar troca de tarefa na IRQ0 com base apenas nesta etapa.

## Validação executada

- `trap.S` montado com GNU `as --64`: **aprovado**.
- Integridade do ZIP: **aprovada**.
- Compilação Rust, link bare-metal, ISO e QEMU: **não executados**, pois `cargo`, `rustc` e `qemu-system-x86_64` não estão disponíveis neste ambiente.
