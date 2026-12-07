# Fer — Etapa C3.28: gerenciamento de janelas sem alterar o shell

## Objetivo

Evoluir o gerenciamento de janelas mantendo integralmente a identidade visual e a navegação próprias do shell Fer. Esta etapa não introduz barra de tarefas, dock, menu iniciar ou layout inspirado em outro sistema.

## Implementação

- API `open_windows`: lista janelas abertas da mais recente para a mais antiga.
- API `activate_window`: traz uma janela existente para primeiro plano e minimiza as demais conforme a regra atual do shell.
- API `minimize_window`: minimiza sem encerrar nem apagar o estado do aplicativo.
- API `close_window`: fecha usando a rotina de fechamento existente, incluindo regras específicas de cada app.
- O seletor original de aplicativos abertos passa a reutilizar a mesma rotina de ativação.
- Reabrir um app existente reutiliza sua janela, sem duplicá-la.
- Mantida a reprodução de música em segundo plano quando a janela é minimizada ou outro app ganha foco; fechar o player mantém a regra de parar a música.

## Layout preservado

Nenhum componente visual foi adicionado ou removido. A tela Hoje, a grade de aplicativos, o seletor em três painéis, os gestos, os cartões, a animação de abertura e o cabeçalho original permanecem como estavam na C3.27.

## Validação

- Testes estáticos C3: executados nesta etapa.
- Testes unitários novos: adicionados ao crate `fer-core`.
- Compilação Rust/ISO/QEMU: depende do toolchain e ambiente de teste do usuário; não declarada como executada aqui.
