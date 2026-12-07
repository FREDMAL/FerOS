# C3.119.2 — Miniaturas reais no seletor de aplicativos

- O seletor de aplicativos abertos agora desenha uma miniatura do conteúdo de cada janela usando a mesma rotina `draw_app` da janela em primeiro plano.
- Os cartões passaram a ter formato vertical, com três colunas, borda arredondada e botão de fechar sobreposto.
- As miniaturas são geradas em baixa resolução e mantidas em cache por janela para reduzir o custo de renderização.
- O cache de uma janela é invalidado quando ela volta ao primeiro plano, para que a próxima abertura do seletor mostre o conteúdo atualizado.
- A ação de tocar no cartão para reabrir o aplicativo e o botão de fechar foram preservados.

## Limitações

- O cache é atualizado quando o aplicativo volta ao primeiro plano; conteúdo alterado por tarefas em segundo plano pode não aparecer até a próxima ativação.
- Não foi possível executar `cargo check`/`make userland` neste ambiente porque Cargo/Rust não está instalado.
