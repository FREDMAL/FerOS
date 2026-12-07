# Etapa C3.3 — Retorno por quadro de interrupção

## Objetivo

Criar um contrato explícito entre o dispatcher Rust e o stub Assembly: o dispatcher retorna o endereço do `TrapFrame` que o caminho de saída deverá restaurar.

## Alterações

- `exception_dispatch` agora retorna `*mut TrapFrame`.
- No caminho de IRQ0 que retorna, o dispatcher devolve o próprio quadro recebido.
- `isr_common` valida o ponteiro retornado e troca `%rsp` para esse endereço antes de restaurar os registradores e executar `iretq`.
- Ponteiro nulo é tratado como falha fatal (`cli; ud2`).
- Exceções fatais continuam divergindo/sem retornar.

## Limites importantes

Esta etapa **não implementa ainda a troca entre processos**. O dispatcher sempre devolve o quadro original. Para devolver um quadro de outra tarefa, o kernel ainda precisa tornar global e consistente a seleção de tarefa e coordenar, atomicamente, pelo menos: contexto completo, CR3, `TSS.RSP0`, `SYSCALL_KERNEL_RSP`, pilha de continuação e estado FPU/SSE. O scheduler atual continua cooperativo e a preempção permanece desabilitada.

## Validação

- `as --64 kernel/src/trap.S`: executado nesta etapa.
- Integridade do ZIP: verificada com `unzip -t`.
- Compilação Rust, testes unitários, geração de ISO e boot QEMU: não executados; `cargo`, `rustc` e `qemu-system-x86_64` não estão disponíveis neste ambiente.
