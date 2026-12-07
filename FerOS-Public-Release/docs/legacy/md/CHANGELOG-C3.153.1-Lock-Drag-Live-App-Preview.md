# FerOS C3.153.1 — Lock Drag Live App Preview

## Objetivo

Durante o gesto de desbloqueio, revelar o aplicativo que estava em primeiro plano antes do bloqueio desde o primeiro movimento do dedo, sem mostrar a grade central ou o seletor de aplicativos abertos.

## Alterações

- Adicionado `win_preview_unlock`, que coloca a janela retomada em tela cheia sob a camada de bloqueio assim que o arrasto começa.
- O conteúdo do aplicativo acompanha visualmente a abertura da tela de bloqueio; a camada de lock continua por cima até o desbloqueio ser concluído.
- O identificador `resume_after_unlock` não é consumido durante a prévia; só é consumido no caminho normal de desbloqueio.
- Adicionado `win_cancel_unlock_preview` para ocultar novamente o app quando o gesto é cancelado ou retorna à posição bloqueada.
- Mantidos os demais aplicativos minimizados.
- Adicionado teste unitário para início da prévia no primeiro movimento e restauração após cancelamento.

## Limites

A alteração não remove a tela de bloqueio nem antecipa a autenticação: o aplicativo é mostrado apenas como camada de fundo à medida que o usuário arrasta a tela. O desbloqueio continua sendo concluído pelo fluxo já existente.
