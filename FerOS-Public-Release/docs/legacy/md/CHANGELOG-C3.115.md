# C3.115 — CSS Box Model inicial

## Implementado

- `margin` e `padding` nos formatos abreviados de 1 a 4 valores.
- `margin-top/right/bottom/left` e `padding-top/right/bottom/left`.
- `border`, `border-width`, `border-top/right/bottom/left-width` e `border-color`.
- `width` e `height` com comprimentos em `px`, `em`, `rem` e zero sem unidade.
- Metadados `BoxModel` paralelos aos blocos do documento; a estrutura `Block` foi preservada para reduzir impacto em consumidores existentes.
- Integração no layout do navegador: margens verticais, recuo horizontal, padding, largura/altura mínima e desenho básico de fundo/borda.
- Limites defensivos de 4096 px por medida e rejeição de valores negativos/não finitos.
- Testes unitários adicionados para abreviações, lados e dimensões.

## Limitações conhecidas desta etapa

- Percentuais, `auto`, `calc()`, margens negativas e colapso de margens ainda não são calculados.
- O modelo ainda é aplicado ao bloco textual emitido pelo parser; contêineres com vários filhos não possuem uma árvore de caixas independente.
- A borda é desenhada como contorno simples do bloco textual; raios, estilos tracejados e bordas por lado com cores distintas ficam para etapas posteriores.
- `height` funciona como altura mínima do bloco renderizado, não como recorte rígido de conteúdo.
- Não implementa ainda Flexbox, Grid, posicionamento ou layout inline real.

## Validação

Foram adicionados testes em `userland/netcore/src/html/tests.rs`. A execução de `cargo test` não foi possível neste ambiente porque o executável `cargo` não está instalado. É necessário executar `cargo test --manifest-path userland/netcore/Cargo.toml --lib` no ambiente de desenvolvimento com Rust.
