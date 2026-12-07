# CHANGELOG C3.139

- Formalizadas identidades TeamId/ThreadId e tipos TeamIdentity/ThreadIdentity.
- Adicionada validação de pertencimento, PID/TID, owner e raiz de endereço.
- Adicionadas regras puras de ciclo de vida do Team.
- Integrado o resolvedor canônico no owner_of.
- Integrada validação antes de publicar uma thread em spawn_thread.
- Centralizada a decisão de finalização em try_finish_process.
- Mantida compatibilidade com o modelo de Process e scheduler existente.
- Adicionados testes unitários Rust e teste estático de integração.
