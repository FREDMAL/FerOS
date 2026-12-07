# FerOS C3.152.1 — Retomada direta do aplicativo ao desbloquear

## Problema corrigido
Ao desbloquear, o shell podia exibir brevemente a página central/grade de aplicativos e, em seguida, executar a animação de abertura do aplicativo que estava ativo antes do bloqueio.

## Alterações
- `win_on_unlock` agora restaura a aba salva com `snap`, sem transição intermediária.
- A janela ativa é colocada imediatamente em tela cheia (`t.snap(1.0)`) antes de a tela de bloqueio começar a sair.
- As demais janelas continuam minimizadas (`t.snap(0.0)`).
- O aplicativo não executa uma segunda animação de lançamento após o desbloqueio.
- O conteúdo e o estado em memória do aplicativo continuam preservados; o bloqueio permanece desenhado por cima durante a animação de saída.

## Teste
Adicionado `scripts/test-c3152-1-unlock-direct-resume.py`, integrado a `make test-c3-contracts`. O teste verifica que a janela já está em tela cheia enquanto a animação de desbloqueio ainda está em andamento.

A validação estática não substitui `cargo test`, `make iso` ou o teste visual no Surface Go.
