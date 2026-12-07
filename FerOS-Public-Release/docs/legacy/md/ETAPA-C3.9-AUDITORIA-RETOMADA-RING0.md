# Fer — Etapa C3.9: auditoria da retomada Ring0

## Base e escopo
- Base: `Fer-v0.24.1-Etapa-C3.8-Continuidade-Segura.zip`
- Objetivo: auditar as condições reais de `enter_ctx`/`resume_kernel` e tornar os limites verificáveis/documentados, sem habilitar troca preemptiva.

## Achados principais
1. Cada slot tem uma pilha de entrada (TSS.RSP0/SYSCALL_KERNEL_RSP) e uma pilha de continuação usada por `enter_ctx`.
2. `enter_ctx` grava `SAVED_KERNEL_RSP_BY_TASK` na pilha privada de continuação depois de seis pushes callee-saved. Com topo alinhado a 16 bytes, o RSP salvo deve permanecer alinhado a 16 bytes e dentro dos limites da pilha.
3. `SAVED_CALLER_RSP_BY_TASK` guarda o RSP do chamador Rust antes de abandonar sua pilha. Esse endereço é da pilha compartilhada do scheduler/chamador, e não de uma pilha Rust independente por processo.
4. `resume_kernel` usa `CURRENT_TASK_SLOT` para localizar os dois ponteiros e então volta ao chamador. Alterar o slot antes de retomar a mesma execução pode selecionar a continuação de outra tarefa.
5. O IRQ atual retorna ao próprio TrapFrame e não suspende a cadeia Rust do dispatcher como uma continuação retomável. Portanto, não é correto tratar o snapshot Ring3 como se fosse, por si só, um contexto Ring0 completo.

## Implementado
- `KernelResumeAudit` e `audit_kernel_resume_slot(slot)` expõem uma auditoria estrutural dos endereços persistidos: slot, topo da pilha, RSP salvo dentro da pilha, alinhamento de 16 bytes e presença/localização do RSP do chamador.
- Comentários de contrato no Assembly documentam que `resume_kernel` exige o mesmo `CURRENT_TASK_SLOT` que entrou em `enter_ctx`.
- Teste unitário para a função de intervalo half-open da pilha.
- Sem mudança no fluxo executável do Assembly e sem habilitação de preempção.

## Bloqueador para C3.10+
A pilha Rust do scheduler/chamador ainda é compartilhada. Para suspender e retomar tarefas independentemente, a próxima arquitetura deve manter toda a continuação Rust em uma pilha kernel privada por tarefa (ou abandonar a retomada da cadeia Rust e usar uma transição de retorno ao scheduler projetada explicitamente). Também será necessário definir propriedade de locks/guardas, estado de interrupção e FPU/SSE durante a troca. A auditoria atual não autoriza troca direta de tarefa dentro da IRQ.

## Validação executada
- ZIP C3.8 de entrada verificado (`testzip() == None`).
- Patch gerado para as alterações C3.9; será verificado por dry-run contra a base limpa.
- Assembly `trap.S` será montado com GNU `as --64`.
- `cargo test`, `cargo check`, `rustfmt` e boot/QEMU não disponíveis neste ambiente; validação Rust completa permanece pendente.
