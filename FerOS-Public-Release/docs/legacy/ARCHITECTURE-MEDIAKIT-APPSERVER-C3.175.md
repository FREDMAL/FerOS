# C3.175 — Media Kit e App Server sobre o Kernel Kit

Base: C3.174 (escalonador BeOS 0–120, semáforos, portas, áreas, fontes de tempo).

## 1. Media Kit (`userland/mediakit`)

Biblioteca `no_std`, testada no host, com os conceitos do Media Kit do BeOS:

| Peça | Arquivo | O que faz |
|---|---|---|
| Relógio de mídia | `time.rs` | `MediaClock` (âncora real ↔ apresentação, velocidade 16.16) e `DriftEstimator` (mínimos quadrados em 16 amostras; pulo > 250 ms = seek) |
| Buffers em áreas | `buffer.rs` | `BufferGroup`: N buffers numa área, estados Livre/Produtor/Em trânsito/Consumidor, **geração** por buffer (devolução velha não libera) |
| Cabeçalho | `buffer.rs` | `BufferHeader { area, id, gen, size, start_time, flags }` — só isto passa pelas portas |
| Eventos com tempo | `event.rs` | `TimedEventQueue` ordenada e estável |
| Formatos | `format.rs` | vídeo/áudio crus e codificados, negociação com curingas |
| Mensagens | `wire.rs` | `Buffer`, `Recycle`, `Start`, `Stop`, `Seek`, `TimeSource`, `Latency`, `Quit` (código i32 + até 32 bytes) |
| Nó e laço | `node.rs` | `MediaNode` + `EventLooper`: entrega cada buffer em `real_for(pts) − (latência do nó + a jusante)`; `LatePolicy::Drop` (vídeo) ou `Present` (áudio); `wake_at` diz até quando bloquear na porta |
| Roster | `graph.rs` | conectar com negociação, recusa de ciclos e de entrada ocupada, latência a jusante, mestre do relógio (saída de áudio), comandos de start/stop/seek |
| Prioridades | `priority.rs` | `suggest_thread_priority`: áudio 120, vídeo 100, decodificação de vídeo 20; `RtBudget` limita a CPU de uma thread de tempo real |
| Kernel | `rt.rs` | fonte de tempo do kernel como `ClockView`, portas como transporte, leitura com prazo absoluto |

### Grafo em uso

```
media-svc                                                             fer-gui
┌───────────────────────────┐  porta fer:vout   ┌──────────────────┐   K_FRAME   ┌──────────────┐
│ decodificador (prio 20)   │ ───cabeçalhos───▶ │ saída de vídeo   │ ──────────▶ │ apresentador │
│ GPU VDBox / software      │ ◀──reciclagem──── │ (prio 100)       │             └──────────────┘
└───────────────────────────┘ fer:vout:recycle  └──────────────────┘
        ▲ K_CLOCK → DriftEstimator → fonte de tempo "fer:media:clock" ◀── relógio do áudio
                                                                      ┌─────────────────────────┐
                                                                      │ saída de áudio (prio 120)│
                                                                      │ Som atrás de benaphore,   │
                                                                      │ fonte de tempo "fer:audio"│
                                                                      └─────────────────────────┘
```

- **Vídeo (100)**: `media-svc/src/present.rs`. O decodificador manda só o cabeçalho (superfície, geração, pts) para a
  thread de saída; ela acorda em `real_for(pts) − 25 ms` (24 ms de antecedência para a GUI + 1 ms do nó) e manda
  `K_FRAME`. Atrasado mais de 60 ms: descarta e devolve a superfície pela porta de reciclagem. Seek, fechar e troca de
  motor mudam a época e esvaziam a fila (nada velho chega à GUI). Com o relógio parado (antes do primeiro `K_CLOCK`,
  pausa) entrega na hora, como antes. O decodificador fica em 20: é trabalho pesado limitado pela fila de superfícies,
  e numa prioridade de tempo real estrito seguraria um processador.
- **Áudio (120)**: `fer-gui/src/som_rt.rs`. Depois que o driver HDA sobe, uma thread `B_REAL_TIME_PRIORITY` alimenta o
  anel do DMA a cada ~5 ms (`snooze_until` com prazo absoluto; o tique do kernel arredonda para 10 ms) e publica o relógio
  do áudio na fonte de tempo `fer:audio`. A interface só passa comandos (faixa, posição, volume, sons) segurando o
  benaphore por uma expressão. O arquivo `som.txt` continua sendo gravado pela interface (E/S fora do tempo real).
- **Recuos**: `mediakit=0` em `/downloads/fermedia.txt` e `rt=0` em `/downloads/som.cfg` voltam aos caminhos antigos;
  qualquer falha ao criar porta, fonte de tempo, benaphore ou thread também.

## 2. App Server (`userland/appserver` + `userland/app-server`)

- **Processo próprio**: `app-server.fer`, aberto pelo catálogo de aplicativos. Mostra a área de trabalho pela superfície
  de aplicativo da GUI (1280x800, dentro do limite de 4 MiB). Prioridade `B_DISPLAY_PRIORITY` (15).
- **Janelas dos clientes**: o cliente (`appserver::client::Window`, no estilo `BWindow`) cria uma área
  `B_CLONEABLE_AREA` com o buffer XRGB8888 e uma porta de eventos; o servidor clona a área **só para leitura**.
- **Mensagens assíncronas por portas** (`proto.rs`): `AS_CREATE_WINDOW` (a única espera do cliente: o id, até 1 s),
  `AS_INVALIDATE`, `AS_SET_TITLE`, `AS_SET_TAB`, `AS_CLOSE_WINDOW`; do servidor: `AS_MOUSE`, `AS_KEY`,
  `AS_QUIT_REQUESTED`, `AS_FRAME_RESIZED`, `AS_ACTIVATED`. O servidor escreve com prazo zero: cliente lento perde eventos,
  nunca trava o servidor; porta apagada (processo morto) fecha as janelas dele.
- **Abas nas bordas** (`desktop.rs`): a aba fica em cima, à direita, embaixo ou à esquerda (texto na vertical nas laterais).
  Toque duplo na aba gira a borda; Shift + arrastar (ou botão secundário) desliza a aba ao longo da borda; arrastar move
  a janela; soltar a aba sobre a aba de outra janela **empilha** (mesma moldura, abas lado a lado, uma visível); arrastar
  uma aba empilhada para fora separa. Moldura redimensiona até o tamanho do buffer do cliente.
- **Recorte e dano** (`region.rs`, `compose.rs`): regiões de retângulos disjuntos; o compositor pinta de cima para baixo
  só o dano, recortando cada janela pela parte que ainda falta — nenhum pixel é pintado duas vezes (teste confere).
- **fer-demo** abre a janela no App Server se a porta `fer:app_server` existir; senão usa a superfície da GUI, como antes.

## Limitações conhecidas

- Uma thread de composição no servidor (o BeOS tinha uma thread por janela no servidor); os clientes podem ter quantas
  threads quiserem.
- A GUI do FerOS continua dona da tela: o App Server é uma janela dela. Trocar a GUI pelo App Server como compositor
  principal é outro passo.
- Pacotes `.fer` (`build/apps/app-server.fer`) entram em `/apps` como o `fer-demo` (Instalador), não na ISO.

## Validação

- `cargo test -p mediakit` (12), `-p appserver` (9), `-p gpucore` (49), `-p fermedia` (30), `-p hdacore` (31): todos passando.
- `cargo check` de `media-svc`, `fer-gui`, `app-server` e `fer-demo`: sem erros.
- `scripts/test-c3175-mediakit-appserver.py` e contratos anteriores do Makefile.
- **Não validado no Surface Go**: latência real das threads de 100/120, comportamento do áudio sob carga, entrega de
  quadros no tempo e interação por toque no App Server dependem do aparelho. Sem ISO/QEMU neste ambiente.
