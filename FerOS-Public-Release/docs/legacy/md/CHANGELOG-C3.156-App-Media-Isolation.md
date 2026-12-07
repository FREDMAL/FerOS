# FerOS C3.156 — App Media Isolation

## Objetivo

Impedir que a reprodução de vídeo ou áudio do navegador reutilize o estado visual da biblioteca do app Música. Preservar o progresso da música própria enquanto uma sessão externa toca, e pausar a mídia da janela que perde o foco por gesto horizontal.

## Alterações

- Criada `ExternalPlayback`, com proprietário (`Video` ou `Browser`), caminho, título, duração, posição, estado de reprodução, carregamento e posição inicial.
- A biblioteca, a seleção e o progresso do app Música permanecem em `MusicState`; o player de vídeo/navegador usa uma sessão externa separada.
- O relógio de áudio atualiza a sessão externa quando ela é a ativa, sem escrever na posição da faixa da biblioteca.
- O áudio de vídeo e o áudio do navegador passam a declarar proprietários distintos.
- Ao concluir um swipe para outra janela, Vídeos/Navegador/Música pausam a reprodução pertencente à janela que saiu do primeiro plano. A sessão externa de vídeo/navegador fica guardada e pausada, sem ser misturada ao player Música.
- Ao sair de Vídeos, a sessão externa é pausada e o playhead fica preservado. Ao voltar e tocar novamente, o mesmo stream retoma do PTS salvo, sem reabrir o decoder.
- Ao encerrar a sessão externa, o estado da biblioteca Música é restaurado. O hardware HDA continua sendo uma única saída de áudio compartilhada; este patch isola estados e controle, não implementa mixagem simultânea de múltiplos streams.

## Limite arquitetural importante

Os apps ainda são módulos internos do processo `fer-gui`; não foram convertidos em executáveis independentes `.fer` nem em processos/threads dedicados por aplicativo. O C3.156 resolve a contaminação de estado de mídia e o pause/resume por swipe. A migração para pacotes `.fer` executáveis e runtime com isolamento real de processo/thread exige uma etapa própria, com loader, ABI, IPC e ciclo de vida de processos.

## Testes

- `scripts/test-c3156-app-media-isolation.py`
- Regressão Rust em `shell/video.rs`: sessão externa não altera biblioteca/progresso do app Música.
- Regressão Rust em `shell/win.rs`: swipe pausa vídeo, preserva PTS e retoma por `Seek`.
