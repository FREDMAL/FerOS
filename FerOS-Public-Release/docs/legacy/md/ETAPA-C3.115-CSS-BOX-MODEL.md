# Etapa C3.115 — CSS Box Model

Objetivo: iniciar a passagem de CSS interpretado para medidas efetivas no layout do navegador.

A implementação adiciona `html::BoxModel`, alinhado por índice com `Doc::blocks`, sem alterar os campos públicos de `Block`. O parser calcula as propriedades no elemento e associa o modelo de caixa ao bloco textual correspondente. O navegador consome essas medidas ao calcular a largura útil, o recuo, o espaçamento vertical e o contorno/fundo do bloco.

Propriedades reconhecidas nesta etapa:

- `margin`, `margin-top`, `margin-right`, `margin-bottom`, `margin-left`;
- `padding`, `padding-top`, `padding-right`, `padding-bottom`, `padding-left`;
- `border`, `border-width`, `border-*-width`, `border-color`;
- `width` e `height`.

Unidades: `px`, `em`, `rem` e `0` sem unidade. `em`/`rem` são aproximados como 16 px nesta primeira entrega. Valores são limitados a 4096 px.

A etapa não afirma compatibilidade integral com CSS moderno: percentuais, `auto`, cálculo de margens, caixas aninhadas independentes, Flexbox e Grid permanecem fora do escopo. Ver `CHANGELOG-C3.115.md`.
