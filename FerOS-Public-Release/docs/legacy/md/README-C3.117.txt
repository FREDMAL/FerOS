Fer v0.24.2 — C3.117
Flexbox: parser CSS e metadados de layout

Suporte interpretado:
- display:flex
- flex-direction: row | row-reverse | column | column-reverse
- justify-content: flex-start | center | flex-end | space-between | space-around | space-evenly
- align-items: stretch | flex-start | center | flex-end
- flex-wrap: nowrap | wrap | wrap-reverse
- gap / row-gap / column-gap em px (gap uniforme nesta fase)

Os valores são preservados em FlexStyle nas caixas filhas. O renderer ainda não aplica a distribuição visual; isso fica para C3.117.1.
Validação de compilação pendente: este ambiente não contém cargo/rustc.
