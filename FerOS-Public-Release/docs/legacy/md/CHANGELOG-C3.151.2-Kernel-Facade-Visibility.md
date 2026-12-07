# FerOS C3.151.2 — correção de visibilidade das fachadas do kernel

## Problema
A compilação bare-metal falhava com E0364/E0365 porque fachadas em
`kernel/src/architecture/**/mod.rs` e `kernel/src/subsystems.rs` reexportavam
módulos privados do crate com `pub use`.

## Correção
- Reexports das fachadas alterados para `pub(crate) use`.
- `IMPLEMENTED` permanece `pub(crate)` e sua fachada não tenta ampliar a visibilidade.
- Módulos raiz continuam privados (`mod`), sem exposição pública desnecessária.
- Nenhuma implementação foi duplicada e nenhuma lógica de drivers/scheduler foi alterada.

## Validação
Executar `python3 scripts/test-c3152-kernel-facade-visibility.py`.
A compilação Rust/ISO precisa ser confirmada no ambiente Fedora com `make iso`.
