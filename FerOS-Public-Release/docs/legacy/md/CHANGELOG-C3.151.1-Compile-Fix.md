# FerOS C3.151.1 — correção de compilação do shell

## Correções

- Removidos os campos `w` e `h` das duas inicializações de `settings::Live` em `fer-core/src/shell/win.rs`; a estrutura atual não declara esses campos.
- Tornado exaustivo o `match` de `pointer_cancel` para todas as variantes de `Drag`.
- Cancelar arrasto da grade ou do seletor restaura a posição de rolagem inicial.
- Cancelar arrasto da janela restaura a janela em primeiro plano, evitando minimização involuntária.
- Cancelar gestos do painel de ajustes restaura o estado aberto/fechado anterior.

## Validação

- Contratos C3.151: 11/11.
- Novo teste estático C3.151.1: 6/6.
- `make test-c3-contracts`: executado.
- A compilação Rust e `make iso` precisam ser confirmados no Fedora do usuário; este ambiente não dispõe de `cargo`/`rustc`.
