# Fer — Etapa C3.10: pilha Rust privada por tarefa

## Base e objetivo
- Base: `Fer-v0.24.1-Etapa-C3.9-Auditoria-Ring0.zip`
- Objetivo: retirar `SAVED_CALLER_RSP_BY_TASK` da pilha compartilhada de `run_group`, executando a chamada `enter_ctx` numa pilha Rust privada por slot.

## Implementado
- Adicionada `TASK_RUN_STACKS`, uma pilha kernel de 32 KiB por slot, cada uma precedida por uma página de guarda. Ela é distinta de `TASK_STACKS` (entrada IRQ/syscall) e `TASK_CONT_STACKS` (continuação Assembly de `enter_ctx`).
- Adicionado `call_on_stack` em `trap.S`: salva os registradores callee-saved, muda para o topo alinhado da pilha privada, chama um callback C ABI e retorna à pilha anterior.
- Adicionada `enter_ctx_on_task_stack` em `arch.rs`, que cria argumentos no stack do scheduler, executa FXRSTOR/`enter_ctx`/FXSAVE no callback privado e zera os ponteiros de continuação após retorno cooperativo.
- `run_group` agora usa `enter_ctx_on_task_stack` em vez de chamar diretamente `enter_ctx` na pilha compartilhada.
- Atualizadas `arch::guard_pages()` e `mm::guard_pages()` para incluir todas as novas páginas de guarda.
- A auditoria C3.9 agora valida `SAVED_CALLER_RSP_BY_TASK` dentro da pilha Rust privada do slot.

## Contrato e limites
A pilha privada remove a dependência estrutural do RSP do chamador em relação à pilha compartilhada do scheduler durante `enter_ctx`. O retorno de `call_on_stack` continua cooperativo: o callback termina e só então o scheduler recupera sua pilha original. A etapa não implementa troca de tarefa dentro do IRQ. Antes disso, ainda é necessário integrar seleção/reativação de frames com estado de tarefa, coordenar IRQ e locks/guards, validar todos os caminhos de syscall/driver e executar testes de stress em QEMU/hardware.

## Validação
- ZIP de entrada C3.9 íntegro (`testzip() == None`).
- Patch gerado para os arquivos alterados e validado por dry-run.
- `trap.S` montado com GNU `as --64`.
- Ferramentas Rust (`cargo`, `rustc`, `rustfmt`) e QEMU não estão disponíveis nesta sessão; compilação/testes Rust e boot não foram executados.
