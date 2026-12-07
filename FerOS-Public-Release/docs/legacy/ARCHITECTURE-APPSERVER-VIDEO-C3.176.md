# C3.176 — App Server dono da tela, uma thread por janela e o vídeo 1080p

Base: C3.175.

## 1. Por que o vídeo travou na C3.175

Revendo o código da C3.175, quatro coisas pioravam o vídeo:

| Problema | Efeito | Correção |
|---|---|---|
| Decodificador em prioridade 20, interface e auxiliares do quadro em 10 | as faixas do plano de vídeo (quem põe o quadro na tela) ficavam atrás do decodificador | decodificador em **10**, interface e auxiliares em **15** (`B_DISPLAY`) |
| Thread de áudio (120) dormia no benaphore atrás da interface (10), que decodifica a música segurando o `Som` | inversão de prioridade: o relógio do áudio, que o vídeo segue, engasgava | a thread de 120 usa **`try_lock`** e adia a volta (o anel tem ~680 ms) |
| O relógio do vídeo era estimado com a hora em que o `K_CLOCK` **chegava** ao media-svc (atrasada enquanto ele decodifica) | relógio torto → rajadas de quadros "atrasados" descartados | `K_CLOCK` leva o **instante real** em que a GUI leu o relógio |
| O decodificador ocioso esperava 5 ms na porta de reciclagem em vez da caixa da GUI | cada superfície devolvida (`K_RELEASE`) esperava até 5 ms | volta a dormir na caixa da GUI; só olha a reciclagem quando há devolução pendente |

Também: antecedência do nó de saída 24 → 50 ms e tolerância 60 → 120 ms (a GUI já pula sozinha o quadro que passou).

## 2. Otimizações do caminho 1080p (medidas no host, uma thread)

| Etapa | C3.175 | C3.176 | Como |
|---|---|---|---|
| Tile-Y → NV12 linear (media-svc), 1920x1080 | 0,85 ms | **0,27 ms** | um tile de 4 KiB por vez (leitura sequencial), sem recalcular o endereço a cada 16 bytes |
| Plano de vídeo 1080p → 1800x1012 (GUI), brilho 100 % | 5,06 ms | **3,50 ms** | coleta sem conferência de limites por pixel; linha que não se repete vai convertida direto ao destino |
| O mesmo com brilho por software | 5,66 ms | **3,88 ms** | brilho dentro do SSE2 (mesmo inteiro de antes, testado pixel a pixel) |
| Descarga do cache das superfícies | `clflush` | **`clflushopt`** se a CPU tem | as descargas não se serializam |
| vsync (opção) | girava lendo o contador o quadro inteiro | **dorme** até ~1,5 ms antes do quadro | período medido do painel |

No Pentium 4415Y os números absolutos são maiores (estimativa: 3–4x); a proporção deve se manter. O plano roda em
faixas nas 3 threads da GUI.

## 3. App Server dono da tela (`app-server` + `fer-gui/src/desk.rs`)

```
           GUI (drivers de toque/teclado, shell)                         app-server (CAP_FB, prioridade 15)
 ┌──────────────────────────────────────────────┐   portas    ┌───────────────────────────────────────────┐
 │ shell → camada (área 1800x1200, formato da    │ ──dano────▶ │ compõe a TELA: camada da GUI embaixo,      │
 │ tela) ; vídeo → direto na tela, no buraco     │ ──overlay─▶ │ janelas por cima (abas nas bordas),        │
 │ toque/tecla: mapa da tela diz de quem é       │ ──entrada─▶ │ menos o buraco do vídeo                    │
 │                                               │ ◀──mapa──── │ mapa da tela (seqlock): janelas, foco,     │
 └──────────────────────────────────────────────┘  (área)     │ vídeo coberto                              │
                                                              └───────────────────────────────────────────┘
```

- A GUI lança `app-server.fer` com `CAP_FB` (só ele). Ao achar a porta `fer:app_server`, entrega a tela
  (`AS_DESKTOP_ATTACH`): a camada, o passo, onde está a imagem na abertura (também no modo nativo da C3.173), a ordem
  de cor e o brilho por software.
- A interface passa a ser apresentada na camada (o mesmo apresentador por linhas); as linhas mudadas viram dano.
- **Vídeo = overlay**: a GUI continua escrevendo o vídeo direto na tela, no retângulo dele; o servidor não pinta ali.
  Nenhuma cópia a mais por quadro. Se uma janela cobre o vídeo, o mapa avisa e o vídeo passa pela camada (RGB), como
  quando um menu da GUI o cobre; o servidor repinta a sobreposição por alguns quadros para apagar a corrida.
- **Entrada**: os drivers continuam na GUI. Toque numa janela (ou arrasto que começou numa) vai ao servidor; tecla, se
  o foco está numa janela de aplicativo; toque no fundo tira o foco das janelas e fica com o shell.
- **Retomada**: servidor fechado/morto, ou rotação, escala interna ou resolução mudando → a GUI retoma a tela e
  redesenha tudo. `dono=gui` em `/downloads/tela.cfg` mantém o modo janela da C3.175.
- Fechar a janela de informações do App Server fecha o servidor (a tela volta para a GUI).

## 4. Uma thread por janela

- Cada janela de cliente ganha uma porta e uma thread no servidor (`ServerWindow`), em `B_DISPLAY_PRIORITY`. Os pedidos
  da janela vão para essa porta (o cliente recebe o número em `AS_WINDOW_CREATED`); a criação de janelas e a GUI
  continuam na porta do servidor.
- Para compor, a thread principal calcula o **plano**: a parte do dano de cada janela que nenhuma janela acima cobre
  (regiões disjuntas) e o fundo. Cada thread pinta a sua parte ao mesmo tempo; a principal pinta o fundo e as janelas
  sem thread e espera as outras (semáforo, prazo de 2 s). O mundo (pilha de janelas) não fica preso enquanto se pinta:
  as threads pintam uma cópia, e os pedidos dos clientes continuam sendo atendidos.
- No máximo 6 threads de janela (o kernel tem 32 entradas para todos os processos e threads); além disso, ou se o
  kernel recusar, a janela é pintada pela principal.

## Limitações

- O vídeo ainda passa pela CPU: Tile-Y → linear no media-svc e YUV → RGB com escala na GUI. O passo seguinte é o plano
  de hardware NV12 da Intel (plano 2 do pipe A, com o escalador): zero cópias. O `overlay_preflight` da C3.121 já lê o
  que ele precisa; falta programar e conferir no aparelho.
- Decodificação por software (VP9/AV1, ou H.264 que a GPU recusou) de 1080p é limitada pela CPU do Surface Go.
- Rotação e escala interna da GUI: o App Server só é dono da tela sem rotação e com a tela 1:1.

## Validação

- Testes de host: appserver 12, mediakit 12, mp3core 71, fermedia 30, gpucore 49, hdacore 31; fer-core com as 12 falhas
  que já existiam (e o teste de snapshots, que já falhava).
- `cargo check`: fer-gui, media-svc, app-server, fer-demo.
- `scripts/test-c3176-appserver-owner-video.py` e os contratos anteriores.
- **Não validado no Surface Go**: a fluidez do 1080p, o App Server como dono da tela (cores, brilho, modo nativo),
  a entrada por toque roteada e as threads de janela dependem do aparelho. Sem ISO/QEMU neste ambiente.
