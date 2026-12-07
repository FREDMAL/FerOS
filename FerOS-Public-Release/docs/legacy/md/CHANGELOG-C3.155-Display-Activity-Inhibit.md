# FerOS C3.155 — Display Activity Inhibit

## Objetivo
Manter o display ligado durante o uso ativo de aplicativos e durante reprodução de mídia, evitando apagamento por inatividade e bloqueio automático disparado pelo temporizador de tela.

## Alterações
- Política central `display_activity_inhibits_idle()` no shell.
- Aplicativo em primeiro plano inibe o apagamento automático.
- Música continua inibindo o apagamento mesmo quando o player está minimizado e o áudio segue em segundo plano.
- Vídeo em reprodução inibe o apagamento.
- Enquanto a política estiver ativa, os contadores `idle` e `off_t` são zerados. Ao pausar/parar a mídia ou minimizar/fechar o aplicativo, o prazo completo de inatividade começa novamente.
- O bloqueio manual pelo botão de energia continua independente dessa política.

## Testes
- Teste Rust: aplicativo em primeiro plano mantém o display ligado e, ao minimizar, o temporizador volta a funcionar.
- Teste Rust: música em segundo plano mantém o display ligado e, ao parar, o temporizador volta a funcionar.
- Teste Rust: vídeo em reprodução mantém o display ligado e, ao pausar, o temporizador volta a funcionar.
- Teste estático: `scripts/test-c3155-display-activity-inhibit.py`.

## Escopo
A inibição se aplica ao aplicativo em primeiro plano e à mídia efetivamente em reprodução. Janelas apenas minimizadas, sem áudio/vídeo tocando, não mantêm o display acordado indefinidamente. O botão físico/manual de energia ainda pode apagar e bloquear a tela.
