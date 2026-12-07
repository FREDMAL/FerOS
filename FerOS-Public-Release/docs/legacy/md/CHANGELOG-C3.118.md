# C3.118 — Home contínua e painel de widgets

## Tela inicial
- Remove o comportamento de gaveta retrátil e o recolhimento automático por inatividade.
- Mantém os ícones dos aplicativos permanentemente na Home.
- Reorganiza a Home: cartões dos aplicativos abertos no topo, busca logo abaixo e grade de aplicativos na parte inferior.
- Os cartões recentes refletem as janelas abertas e usam o ícone e o nome do aplicativo; ainda não são miniaturas vivas do conteúdo das janelas.
- Preserva o gesto horizontal entre o painel de widgets à esquerda e a Home central.

## Painel de widgets
- Substitui o painel Hoje por Widgets.
- Adiciona cartões visuais de relógios mundiais, foco Pomodoro, lista de tarefas e clima, mantendo o relógio do sistema.
- Os fusos de referência e o clima são demonstrativos nesta etapa; Pomodoro e tarefas ainda não possuem persistência nem controles interativos.

## Validação
- Atualizado o teste para garantir que a Home não recolhe os aplicativos após inatividade.
- Compilação/testes não executados neste ambiente: Rust/Cargo não estão instalados.
