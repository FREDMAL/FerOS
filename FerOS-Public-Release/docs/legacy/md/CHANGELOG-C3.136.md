# CHANGELOG-C3.136 — Consolidação da arquitetura NT do FerOS

## Alterações
- Criada a fachada `kernel/src/subsystems.rs` para expor os subsistemas sem compilar cópias.
- `main.rs` registra a fachada mantendo os caminhos `crate::...` existentes nesta etapa.
- Removidos espelhos de arquivos na raiz de `kernel/src` somente quando eram byte a byte idênticos aos arquivos canônicos organizados.
- Removida a fachada `kernel/src/ring0/` quando idêntica à implementação canônica `kernel/src/Ke/ring0/`.
- Atualizado `kernel/src/ARCHITECTURE.md` com propriedade, contratos e limitações verificadas.

## Não alterado
- Nenhuma implementação funcional de scheduler, memória, syscalls, drivers ou filesystem foi substituída.
- Não foram inventadas implementações para `Ob` ou componentes ausentes de `Ex`.

## Validação
- Comparação SHA-256 usada para decidir quais espelhos idênticos poderiam ser removidos.
- Verificação estática de referências e caminhos de módulos executada.
- `cargo test`, build bare-metal, ISO e QEMU: **não executados**, pois `cargo` e `rustc` não estão instalados neste ambiente.
- Removidos também os espelhos idênticos `kernel/src/ap_boot.S`, `kernel/src/vfs/` e `kernel/src/drivers_ring3/`, mantendo `HAL/ap_boot.S`, `Fs/vfs/` e `Io/drivers_ring3/` como fontes canônicas.
