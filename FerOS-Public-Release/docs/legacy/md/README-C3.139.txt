FerOS C3.139 — Team & Thread Manager
====================================

Referência: BeOS Team/Thread, implementado sobre o runtime já existente.
Não foi criado scheduler paralelo nem uma segunda tabela de processos.

Novos arquivos:
  kernel/src/architecture/team/model.rs
  kernel/src/architecture/team/lifecycle.rs
  docs/ARCHITECTURE-BEOS-C3.139.md
  scripts/test-c3139-team-thread.py

Integrações:
  - owner_of usa leader_slot_for;
  - spawn_thread valida TeamId, espaço de endereçamento e owner;
  - try_finish_process centraliza a condição de finalização;
  - subsystems::team expõe a fachada tipada.

Compatibilidade:
  - Process/PROCS, UserCtx, SyscallFrame, SYSCALL/SYSRET e trap.S preservados.
  - Nenhuma mudança no scheduler ou nos contratos multimídia nesta etapa.

Build Rust/ISO/QEMU requer toolchain no ambiente de desenvolvimento.
