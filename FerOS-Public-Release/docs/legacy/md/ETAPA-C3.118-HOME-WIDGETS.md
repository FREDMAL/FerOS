# C3.118 — Home contínua e widgets

A gaveta foi removida do fluxo de uso. A tela central mantém os aplicativos visíveis e organiza os cartões recentes acima da busca, com a grade na parte inferior. O painel lateral esquerdo agora é o painel Widgets.

Os cartões de aplicativos recentes são cartões de identificação (ícone/nome), não capturas vivas do conteúdo das janelas. Os relógios secundários e o clima são demonstrativos; o Pomodoro e a lista de tarefas são protótipos visuais nesta etapa, sem persistência ou interação.

Para validar no ambiente Rust do projeto:
- `cargo test --manifest-path userland/fer-core/Cargo.toml --lib`
- executar os testes de integração e o build completo do workspace.
