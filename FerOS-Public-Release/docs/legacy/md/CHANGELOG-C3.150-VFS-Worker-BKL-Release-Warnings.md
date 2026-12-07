# C3.150 — VFS Worker, BKL Release & Concurrent I/O

## Kernel

- Adicionada `VfsWorkQueue<MAX_PROCS>` para syscalls VFS pendentes.
- `RAW_FS` enfileira o pedido e bloqueia apenas o slot solicitante em uma WaitQueue dedicada.
- Worker do scheduler executa uma syscall por passagem e publica o resultado no contexto cliente.
- Fila cheia retorna `EAGAIN`, sem fallback síncrono que monopolize o caminho de despacho.
- `VFS_WORKER_ACTIVE` serializa o acesso ao `NextFS`; os slots do mesmo processo são temporariamente pausados sem alterar seu estado anterior.
- Solicitações de término do processo durante o borrow do worker são adiadas e aplicadas após o retorno.
- BKL liberada durante a execução do driver Ring 3 e durante a espera da IRQ ATA; restaurada antes de tocar novamente no estado compartilhado.
- `run_syscall` move temporariamente o `FdTable` para variável local; `SysCtx` só recebe ponteiro VFS não nulo em syscalls de arquivo, evitando alias ao VFS global em syscalls comuns de outros CPUs.
- Cada item inclui PID proprietário e TID, impedindo que um ticket antigo atinja um slot de processo reutilizado.
- O canal ATA primário continua com uma transação física ativa por vez; a concorrência é entre clientes VFS e CPU trabalhando enquanto o disco está em andamento.

## Limpeza dos warnings do log C3.149

- Corrigido cast de função para ponteiro em `nxrt`.
- Removidos contadores/variáveis de diagnóstico não consumidos no laço principal da GUI.
- Removidos métodos/variantes/fields realmente sem chamadores em `fer-core` e `fer-gui`; campos úteis (`Vol.writable`) passaram a alimentar o diagnóstico de montagem.
- Funções de auditoria manual somente leitura foram explicitamente identificadas como APIs de diagnóstico não executadas automaticamente.
- Fachadas de compatibilidade passaram a usar `pub use` para declarar reexports intencionais e eliminar `unused_imports`.
- Removido `MAX_PROCS` não utilizado do selftest.

## Validação e limites

- Contratos estáticos C3.139–C3.150 executados no ambiente de trabalho.
- O ambiente de trabalho não possui `rustc`, `cargo` ou `rustfmt`; portanto, não foi possível executar compilação Rust/ISO aqui.
- O warning `future-incompat` reportado pelo log vem do `core` da toolchain nightly (`rust-src`), não do código FerOS; deve ser acompanhado em atualização da toolchain.
- É necessário executar `make test-c3-contracts` e `make iso` com Rust nightly 1.102.0, depois testar o boot no QEMU/Surface Go.
