# C3.116 — Display e posicionamento básico

## Implementado
- CSS `display:block`, `display:inline` e `display:inline-block`.
- A propriedade `display` pode substituir o comportamento padrão da tag HTML:
  - `inline` mantém o conteúdo no fluxo textual, inclusive em tags normalmente de bloco.
  - `block` força quebra antes e depois do elemento.
  - `inline-block` cria uma caixa independente em linha própria nesta versão inicial.
- `position:static` e `position:relative`.
- Deslocamentos `left` e `top` em `px`, `em`, `rem` e zero; valores negativos são aceitos e limitados a ±4096 px.
- O deslocamento relativo altera a pintura e as áreas clicáveis sem alterar a posição reservada no fluxo.
- Teste unitário para override de display e leitura dos offsets relativos.

## Limitações conhecidas
- `inline-block` ainda ocupa uma linha própria; a composição horizontal real será refinada em etapa posterior.
- `position:absolute`, `position:fixed`, `right` e `bottom` ainda não são aplicados. O parser ignora esses modos para evitar posicionamento incorreto sem uma árvore de containing blocks.
- Elementos inline com posicionamento próprio ainda herdam o modelo da caixa de bloco que contém o texto.
- A estrutura HTML continua sendo convertida em blocos de texto; esta etapa não cria uma árvore DOM/layout completa.

## Validação
- Inspeção estática confirmou a propagação dos novos campos do parser ao layout e à pintura.
- Não foi possível executar `cargo test`: o ambiente atual não possui `cargo` nem `rustc`. Validar no ambiente Rust do projeto com `cargo test --manifest-path userland/netcore/Cargo.toml --lib` e os testes do pacote `fer-core`.
