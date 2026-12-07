# CHANGELOG C3.140

- Adicionado modelo `Priority` com quatro níveis por thread.
- Adicionada configuração de afinidade por máscara de CPUs.
- Work-stealing agora respeita afinidade.
- Prioridade é aplicada antes da seleção round-robin.
- Boost interativo preservado e limitado pela afinidade permitida.
- Threads prontas em outra CPU não geram falso deadlock.
- Adicionados contadores de dispatch por CPU e migrações.
- Incluídos cinco testes unitários C3.140.
- Movidos todos os `.txt` e `.json` que estavam na raiz para `md/`.
