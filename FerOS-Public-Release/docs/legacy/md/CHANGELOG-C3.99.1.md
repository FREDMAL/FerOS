# C3.99.1 — teclado na tela surgindo da barra de baixo

A animação e o formato seguem o protótipo enviado (`demonstra_o_de_teclado_emergindo_da_barra_inferior.html`).

## Formato
- O teclado agora flutua: cantos arredondados nos 4 lados (raio de 20 u) e uma borda clara fina.
- Tem sombra embaixo e um brilho fino no topo.
- Quase encosta nas laterais: 24 u de margem de cada lado, até 960 u de largura.
- Fica 8 u acima da faixa da arrinha, que continua livre para o gesto de minimizar.
- As teclas têm uma sombra leve. Cores, layout e rótulos não mudaram.

## Animação (as mesmas curvas e tempos do CSS do protótipo)
- **Surgir:** ao tocar no ícone de teclado, o painel cresce a partir do centro da barra de baixo.
  - Começa em 18 % da largura e 8 % da altura, deslocado para baixo da barra.
  - Usa `cubic-bezier(0.22, 1, 0.36, 1)` em 0,44 s.
  - A opacidade sobe em 0,24 s (ease-out).
- **Fileiras:** sobem 14 u e aparecem uma depois da outra (0,04 s + 0,02 s por fileira, 0,38 s cada).
- **Recolher:** ao fechar (ícone ou "Ocultar"), o painel volta para dentro da barra com as mesmas curvas, e as
  fileiras descem juntas.
- **Por trás da barra:** o teclado sai de trás da faixa de baixo, como no protótipo, onde a barra de gestos fica por cima.
- **Toque no meio:** tocar no ícone no meio da animação inverte a partir de onde o teclado está, sem salto.
- **Digitar já:** as teclas aceitam toques assim que o teclado começa a abrir, como o `pointer-events` do protótipo.

## Testes
- Teste visual com quadro novo `18a_navegador_teclado_surgindo` (no meio da animação). O `18b` mudou para o
  formato flutuante.
- `tests/osk_anim_frames.rs` (ignorado por padrão) grava a animação quadro a quadro para revisão:
  `FER_SNAP_DIR=/tmp/osk cargo test -p fer-core --test osk_anim_frames -- --ignored`.
- `fer-core`: 235 testes passam; as 2 falhas antigas continuam as mesmas. `fer-gui` compila para o alvo do Fer.
