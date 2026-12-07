# Fer v0.24.1 — Etapa C3.12
## Testes controlados de contexto e isolamento de pilhas

### Objetivo
Adicionar verificacoes deterministicas para os limites do estado IRQ do escalonador,
a classificacao round-robin de contextos e a separacao das pilhas de entrada,
continuacao e execucao Rust por slot. Esta etapa nao habilita preempcao.

### Implementacao
- `kernel/src/sched.rs`: testes de recarga do quantum, saturacao sem underflow,
  consumo unico do pedido de reagendamento e alternancia round-robin entre
  contextos novos e salvos.
- `kernel/src/arch.rs`: `StackRegionAudit` para intervalos semiabertos,
  deteccao de sobreposicao e verificacao de limites; `TaskStackLayoutAudit` e
  `audit_task_stack_layout(slot)` para inspecionar as tres pilhas reais do slot
  sem escrever nelas; testes para regioes adjacentes, sobrepostas, vazias,
  invertidas e slot invalido.
- O auditor nao examina o mapeamento das paginas de guarda na tabela de paginas;
  confirma apenas enderecos e nao sobreposicao das regioes utilizaveis. A
  protecao efetiva das guard pages continua dependente da MMU.

### Limites de seguranca preservados
- A IRQ continua sem acessar `Sched`, `PROCS` ou referencias Rust mutaveis.
- O pedido de quantum expirado continua sendo consumido somente na fronteira
  cooperativa do kernel.
- `pick_with_context` segue com o predicado de contexto salvo desabilitado no
  caminho de producao; nao restaura TrapFrames interrompidos.
- Nenhuma troca de contexto dentro da IRQ, alteracao de CR3 ou preempcao foi
  introduzida.

### Validacao realizada neste ambiente
- Integridade do ZIP: executada apos empacotamento.
- Aplicacao do patch em copia limpa da C3.11 (`patch --dry-run`): executada.
- Montagem GNU de `kernel/src/trap.S`: executada como verificacao de regressao,
  embora a etapa nao altere Assembly.
- Compilacao Rust, `cargo test`, formatacao Rust, geracao de ISO e boot QEMU:
  nao executados; `cargo`, `rustc`, `rustfmt` e QEMU nao estao instalados.
  Os novos testes foram adicionados, mas nao podem ser declarados aprovados
  em execucao.

### Proximo bloqueio tecnico
Antes de ativar retomada preemptiva, e necessario validar em toolchain real a
continuacao Ring0 por tarefa, preservar estado geral/FPU-SSE, coordenar CR3,
TSS.RSP0 e SYSCALL_KERNEL_RSP, e demonstrar testes de stress em QEMU ou hardware.
