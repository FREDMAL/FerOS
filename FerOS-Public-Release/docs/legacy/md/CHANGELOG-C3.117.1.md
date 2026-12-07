# C3.117.1 — Flexbox Layout Engine inicial

## Implementação
- Adiciona identificador de grupo flex por contêiner no parser HTML, mantendo grupos irmãos independentes.
- Associa blocos emitidos aos seus itens flex.
- Integra uma etapa de layout no `wrap_doc` do navegador, após a quebra de texto e antes do cache de linhas.
- Distribui itens em linhas horizontais, com `gap`, `flex-wrap`, `justify-content` (start/center/end/space-between/space-around/space-evenly) e alinhamento transversal start/center/end.
- Suporta `row-reverse` e `column`/`column-reverse` em fluxo vertical inicial.
- Separa métricas de fluxo (`flow_top`/`flow_h`) das métricas de pintura, permitindo que itens da mesma linha flex sejam pintados lado a lado sem somar suas alturas sequencialmente.
- Mantém posições de hit-test vinculadas às peças já deslocadas na pintura.

## Limitações desta fundação
- Um bloco de texto emitido pelo parser é tratado como um item flex; ainda não existe árvore DOM/layout completa.
- Largura intrínseca é estimada a partir das peças já quebradas; `flex-basis`, `flex-grow`, `flex-shrink`, `align-content`, margens automáticas e dimensões percentuais ainda não entram no cálculo.
- `column` usa a largura da área como viewport de referência para alinhamento principal; altura do contêiner e distribuição vertical CSS completa ficam para a próxima etapa.
- `stretch` não recalcula a largura/altura do conteúdo.
- `inline-flex` não está implementado.

## Testes e validação
- Incluído teste do parser para garantir que filhos recebem o grupo correto e contêineres flex distintos não se misturam.
- A implementação não foi compilada nesta preparação: `cargo`/`rustc` não estão disponíveis no ambiente.
- Validar com `cargo test --manifest-path userland/netcore/Cargo.toml --lib` e build completo do workspace no ambiente de desenvolvimento.
