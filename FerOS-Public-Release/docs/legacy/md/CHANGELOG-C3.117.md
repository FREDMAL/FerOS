# C3.117 — Flexbox: parser e metadados de layout

## Implementado nesta etapa
- `display:flex` reconhecido pelo parser CSS como modo de contêiner de bloco.
- `flex-direction`: `row`, `row-reverse`, `column`, `column-reverse`.
- `justify-content`: `flex-start`, `start`, `center`, `flex-end`, `end`, `space-between`, `space-around`, `space-evenly`.
- `align-items`: `stretch`, `flex-start`, `start`, `center`, `flex-end`, `end`.
- `flex-wrap`: `wrap`, `wrap-reverse`, `nowrap`.
- `gap`, `row-gap` e `column-gap` com valor em px (na versão inicial, gap uniforme).
- Metadados FlexStyle propagados do contêiner flex para as caixas dos blocos filhos.
- Testes unitários para os valores e propagação dos metadados.

## Limitação importante
Esta é a fundação do Flexbox no parser e no modelo de documento, não o algoritmo visual completo. O renderer atual (`fer-core/shell/browser.rs`) ainda organiza os blocos em fluxo vertical; portanto `justify-content`, `align-items`, `flex-wrap` e `gap` já são interpretados e preservados, mas ainda não reposicionam visualmente os itens. A implementação do algoritmo de distribuição/medição dos itens deve ser a próxima subetapa C3.117.1, antes de anunciar compatibilidade visual com páginas Flexbox.

## Validação
- Adicionados testes unitários no `userland/netcore/src/html/tests.rs`.
- Não foi possível executar `cargo test` neste ambiente porque `cargo` e `rustc` não estão instalados.
- Comandos para validar no ambiente Rust do projeto:
  - `cargo test --manifest-path userland/netcore/Cargo.toml --lib`
  - executar também os testes do workspace `fer-core`.
