Fer v0.24.2 — Etapa C3.116
CSS Display + Position Relative

Principais mudanças:
- display block / inline / inline-block
- position static / relative
- left / top, inclusive offsets negativos
- deslocamento visual e de hitboxes sem deslocar o fluxo do documento

Limitações:
- inline-block ainda é representado em linha própria
- absolute/fixed/right/bottom ainda não implementados
- árvore DOM/layout completa fica para etapas seguintes

Validação pendente em toolchain Rust: cargo e rustc não estão instalados no ambiente de preparação.
