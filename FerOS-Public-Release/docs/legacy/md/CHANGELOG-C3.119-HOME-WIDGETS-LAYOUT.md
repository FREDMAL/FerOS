# C3.119 — Home limpa e grade de widgets

## Alterações
- Removida a fileira/cartões de aplicativos recentes que aparecia acima da pesquisa na tela principal.
- Barra de pesquisa posicionada no topo da Home; grade de aplicativos ocupa o restante da tela.
- Cartões do seletor de aplicativos abertos alterados para formato horizontal/retangular.
- Painel Widgets reorganizado em grade com blocos de larguras e alturas diferentes, inspirado nos Live Tiles do Windows Phone/Windows 8.
- Mantida a navegação lateral: deslizar para a esquerda abre Widgets; deslizar para a direita abre Aplicativos abertos.

## Limitações desta etapa
- Os blocos já aparecem em grade com tamanhos variados, mas arrastar para reposicionar e puxar a alça para redimensionar ainda não está ligado à entrada por toque.
- Os dados de clima, relógios secundários, Pomodoro e tarefas continuam sendo demonstrações visuais; não são atualizados por serviços reais nem salvos nesta etapa.
- Não foi possível executar `cargo`/`rustc` neste ambiente; validar com `make userland` no Fedora.
