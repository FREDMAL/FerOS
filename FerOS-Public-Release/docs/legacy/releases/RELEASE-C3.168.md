# FerOS C3.168 — Grade 9-colunas e painel Widgets estilo notificações/feed

## Alterações

- Na Home em paisagem, o launcher passa a exibir nove aplicativos por linha. Em retrato, a grade continua adaptativa para preservar a legibilidade.
- Os ícones são redimensionados para a nova densidade horizontal.
- O painel Hoje/Widgets foi redesenhado conforme as referências: cabeçalho com dia/data e clima, seção de notificações, ação Limpar, seção Feed, ação Atualizar, avatar, publicação com imagem panorâmica e indicador inferior.
- As notificações exibidas vêm da fila real do shell. Quando não há notificações, o painel informa que não há notificações recentes.
- O Feed é demonstrativo/local nesta etapa; não há integração de rede ou sincronização social.

## Validação

- `scripts/test-c3168-home-layout.py`: contratos estáticos do layout.
- Testes Rust, compilação ISO e boot em hardware devem ser executados no Fedora do usuário.
