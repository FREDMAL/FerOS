# Fer v0.24.1 — Etapa C3.14
## Validação estrutural da entrada e saída Ring0/Ring3

### Objetivo
Fortalecer os contratos de dados entre Rust e Assembly nos caminhos `SYSCALL`,
`enter_ctx` e `iretq`, adicionando uma auditoria independente dos valores que
seriam carregados como contexto de usuário. Nenhuma troca preemptiva foi ligada.

### Implementação
- `process.rs`:
  - asserts de compilação para tamanho e offsets de `SyscallFrame`, espelhando
    a ordem dos pushes de `syscall_entry`;
  - `UserEntryAudit` e `UserCtx::audit_user_entry()`, verificando RIP/RSP não
    nulos e no intervalo canônico inferior de 48 bits, além de RFLAGS com IF
    e bit 1 ligados e sem bits privilegiados/fora da política de usuário;
  - testes para endereços nulos, endereços da metade kernel, IOPL, IF, VM,
    conversão TrapFrame -> UserCtx e retorno de syscall.
- `trap.S`:
  - comentários de contrato indicando a ordem/offsets esperados por Rust.
- `arch.rs` já possuía asserts do layout de `TrapFrame`; eles permanecem como
  contrato de `isr_common`.

### Limites
- `audit_user_entry` verifica formato/endereço canônico, não prova que RIP/RSP
  estão mapeados, executáveis ou graváveis no CR3 da tarefa.
- O auditor não é conectado como bloqueio de produção nesta etapa, para não
  converter um contexto inválido em panic global; os pontos de criação e
  restauração ainda precisam integrar uma política de erro por processo.
- Nenhum código de troca Assembly foi alterado além de comentários.
- Preempção, retomada de TrapFrame salvo, troca de CR3 por IRQ e retomada Ring0
  assíncrona permanecem desabilitadas.

### Validação neste ambiente
- Integridade do ZIP e `patch --dry-run` contra a base C3.13.
- GNU `as --64` em `trap.S`.
- Compilação Rust, `cargo test`, `rustfmt`, ISO e boot QEMU não executados:
  toolchain e QEMU não estão instalados. Os testes foram adicionados, mas não
  podem ser declarados aprovados em execução.

### Próximo critério
Executar `cargo test`/build com a toolchain do projeto e validar em QEMU as
entradas por `syscall` e `iretq`, com rastreamento de registradores e memória,
antes de conectar a auditoria ao caminho de produção.
