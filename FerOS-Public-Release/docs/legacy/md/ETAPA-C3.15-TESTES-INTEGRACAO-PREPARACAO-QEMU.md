# Fer v0.24.1 — Etapa C3.15
## Testes de integração e preparação para validação em QEMU

### Objetivo
Consolidar verificações reproduzíveis dos contratos Rust/Assembly e conectar
essas verificações ao fluxo padrão de `make check`, sem afirmar que a máquina
virtual foi inicializada quando QEMU/toolchain não estão disponíveis.

### Implementação
- Criado `scripts/test-c3-contracts.py` (Python padrão, sem dependências externas):
  1. compara os 15 registradores do `TrapFrame` com a ordem efetiva dos pushes
     de `isr_common`;
  2. compara os campos de `SyscallFrame` com a ordem dos pushes de `syscall_entry`;
  3. verifica offsets do `UserCtx` usados por `enter_ctx` e o quadro `iretq`;
  4. verifica as condições centrais de `UserEntryAudit`;
  5. confirma que o caminho `RunSaved`/preempção permanece explicitamente
     bloqueado;
  6. confirma que a suíte de QEMU exige testes Ring 3 e rejeita FALHOU/PANIC.
- Adicionado alvo `make test-c3-contracts`.
- O alvo foi incluído em `make check`, antes da geração da ISO e da execução
  dos boots de QEMU.

### Ferramentas verificadas neste ambiente
- Disponíveis: Python 3, GNU `as`, GNU `ld`, `make`.
- Ausentes: `cargo`, `rustc`, `rustfmt`, `qemu-system-x86_64`,
  `grub-mkrescue`/`grub2-mkrescue` e `xorriso`.
- Por isso, os testes estáticos Python e a montagem GNU de `trap.S` podem ser
  executados; compilação Rust, geração da ISO e boot QEMU não podem.

### Resultado
Os testes estáticos executados nesta etapa validam sincronização de layout e
guardrails de segurança, mas não executam instruções privilegiadas, não provam
a preservação dinâmica de registradores e não substituem a suíte `make test-qemu`.
A preempção e a restauração de TrapFrame interrompido continuam desabilitadas.

### Procedimento para validação completa em ambiente com toolchain
1. `make test`
2. `make test-c3-contracts`
3. `make test-userland`
4. `make iso`
5. `make test-qemu`
6. Guardar os logs `build/test-boot1.log`, `build/test-boot2.log` e
   `build/test-boot3.log` junto ao relatório de validação.

### Critério de conclusão da validação dinâmica
Exigir os marcadores `SELFTEST COMPLETE`, `TODOS OS TESTES PASSARAM`, a troca
de mensagens Shell/Root Manager em Ring 3, persistência entre boots e ausência
de `FALHOU`/`PANIC` nos três boots. Só então considerar a etapa dinamicamente
validada; esta entrega, por si, não habilita preempção.
