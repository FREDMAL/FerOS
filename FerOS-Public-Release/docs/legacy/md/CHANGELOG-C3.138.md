# CHANGELOG-C3.138 — Reorganização arquitetural BeOS-inspired

## Alterações
- Criada `kernel/src/architecture/` com namespaces platform, scheduler, team,
  ipc, memory, io, filesystem, drivers, diagnostics, media e object.
- `main.rs` registra a nova árvore de arquitetura.
- `subsystems.rs` passa a encaminhar os nomes históricos para os namespaces
  novos, mantendo os caminhos `crate::...` atuais.
- Documentados contratos Team/Thread, Ports, Semaphores, Areas e Media Graph.
- Registradas lacunas reais de scheduler, IPC, memória compartilhada e áudio/A/V.

## Não alterado
- Nenhuma implementação funcional do scheduler, IPC, memória, syscall, filesystem,
  drivers ou FerMedia foi substituída.
- Nenhuma ABI, layout de contexto, protocolo de mensagem ou Assembly foi alterado.
- Nenhum scheduler paralelo foi criado.

## Validação
- Verificação estática de namespaces, caminhos canônicos e compatibilidade.
- Cargo/rustc indisponíveis neste ambiente: testes Rust, build bare-metal, ISO e
  boot QEMU não executados; devem ser executados no ambiente Fedora do projeto.
