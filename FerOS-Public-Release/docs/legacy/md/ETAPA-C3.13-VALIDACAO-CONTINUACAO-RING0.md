# Fer v0.24.1 — Etapa C3.13
## Validação estrutural da continuação Ring0

### Objetivo
Fortalecer a auditoria dos ponteiros de continuação cooperativa Ring0 antes de
qualquer futura tentativa de retomar tarefas interrompidas. Esta etapa não
altera o caminho Assembly de troca de contexto e não habilita preempção.

### Implementação
- `KernelResumeAudit` agora verifica:
  - layout das pilhas do slot (bem-formadas, alinhadas e sem sobreposição);
  - topo da pilha de continuação configurado corretamente;
  - RSP salvo dentro da pilha privada de continuação e alinhado a 16 bytes;
  - espaço completo dos seis registradores callee-saved dentro da pilha;
  - RSP do chamador dentro da pilha Rust privada da tarefa;
  - espaço para o endereço de retorno do chamador;
  - alinhamento ABI esperado na entrada de função x86_64 (RSP mod 16 = 8).
- Adicionado `is_coherent_for_cooperative_resume()`, que exige todas as
  invariantes acima simultaneamente.
- Adicionados testes unitários para o caso coerente e para falhas em limites,
  alinhamento ABI e configuração da pilha.
- O auditor lê o estado, mas não altera os ponteiros persistidos nem restaura
  registradores.

### Segurança preservada
- `resume_kernel` continua sendo exclusivamente cooperativo.
- Nenhum `iretq` a partir de contexto interrompido foi conectado ao scheduler.
- Nenhuma mudança em IRQ, CR3, TSS.RSP0, SYSCALL_KERNEL_RSP ou estado FPU/SSE.
- A validação é estrutural; não certifica que o mapeamento MMU/guard pages está
  correto nem que o estado de CPU foi restaurado integralmente.

### Validação realizada neste ambiente
- Integridade do ZIP e teste de aplicação do patch sobre a C3.12.
- Montagem GNU de `kernel/src/trap.S` como regressão (Assembly não foi alterado).
- Compilação Rust, `cargo test`, `rustfmt`, ISO e boot QEMU não executados:
  ferramentas ausentes neste ambiente. Os testes adicionados não foram
  executados e não são apresentados como aprovados.

### Critério para próxima etapa
A próxima etapa deve executar compilação e testes com a toolchain oficial,
inspecionar o mapeamento das guard pages e validar em QEMU a entrada/saída
cooperativa, antes de considerar qualquer restauração de contexto interrompido.
