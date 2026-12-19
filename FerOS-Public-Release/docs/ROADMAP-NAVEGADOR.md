# Navegador próprio do FerOS — mapa até o YouTube

Decisão (C23): o navegador do FerOS continua próprio. Não usa Chromium, Gecko nem WebKit. A meta é rodar a web
moderna, com o YouTube como prova final, no tempo que levar.

Escala, para calibrar: o Ladybird é o único motor independente feito do zero nesta década. Ele entrou em alfa em
23/11/2026, depois de 4 anos de equipe dedicada (7 anos desde o começo no SerenityOS). Ainda antes do MSE, o YouTube já
mandava para ele vídeo 360p H.264 de reserva; depois do MSE, chegou ao 4K. Esse caminho em dois passos está copiado
abaixo (N4a e N4b).

## Como se mede

Toda etapa tem uma régua automática no host. Nada passa de etapa "porque parece funcionar":
- **JavaScript:**
  - `jscore/tests/linha_de_base.rs`: tempo, com o resultado conferido;
  - fatias do test262: porcentagem por área.
- **DOM/CSS:** fatias do WPT (web-platform-tests) que rodam no host; quadros dourados do motor de layout.
- **Rede:** testes de `netcore` (pedaço por pedaço, picotado de todas as formas) e o `test-net`/`test-tls` no QEMU.
- **Sites-alvo de cada etapa:** HTML salvo em `tools/vectors/sites/` (quando a licença deixa) e conferência no aparelho.

## Onde está (C24)

| Parte | Hoje | Falta para o YouTube |
|---|---|---|
| Rede | HTTP/1.1 com conexão mantida, gzip/deflate, `chunked`, cache HTTP, cookies no disco, `Range`, resposta em fluxo (arquivo + progresso), TLS 1.2/1.3 (rustls); codec HTTP/2 pronto | HTTP/2 ligado (ALPN), fluxo por memória compartilhada, IPv6, brotli |
| HTML/DOM | analisador HTML5 pela especificação (`html5`, 1792/1792 no html5lib); o motor de CSS desenha a árvore dos scripts direto | o `Doc` antigo (toque e formulários) saindo da árvore; DOM completo (WPT `dom/`) |
| CSS/layout | bloco, linha, flex, grid, tabela, flutuantes, posicionado | layout incremental, transforms, animações e transições, variáveis, fontes da web (WOFF2), SVG |
| JavaScript | bytecode de registradores com inline caches (C28) e o interpretador de árvore para o resto; ES5 + boa parte do ES2015–2020; laço de 1e6 em ~60 ms (era ~450) | bytecode, *inline caches*, GC incremental, ES2024 completo, depois JIT |
| Mídia | H.264 e VP9 por hardware (HD 615), AV1/VP8 por software, Opus/AAC/Vorbis/FLAC, WebM e MP4 fragmentado | `HTMLMediaElement` de verdade, MSE, sincronia de duas trilhas, troca de qualidade |
| WebAssembly | nada | interpretador, depois compilador |
| Processos | navegador numa sandbox (só `/cache`), cópia de superfície | um processo por site, *compositor* com o Compasso |

## Etapas

### N1 — Fundação da rede e da busca (C23: **entregue**)

- [x] Palavras na barra de endereço viram busca. Antes viravam `fer://palavras` e nada acontecia.
- [x] Busca pela versão HTML do DuckDuckGo. O Google exige JavaScript completo desde jan/2025.
- [x] HTTP/1.1 com `Transfer-Encoding: chunked` e `Content-Encoding: gzip/deflate`, aos pedaços. A descompressão tem
      teto (uma bomba de compressão para no teto do pedido).
- [x] Cookies (RFC 6265):
  - domínio, caminho, `Secure`, `HttpOnly`, `Max-Age`/`Expires`, prefixos `__Host-`/`__Secure-`;
  - recusa sufixo público;
  - valem já no pedido do redirecionamento;
  - o pote fica no `net-svc`, então a sandbox não vê as `HttpOnly`.
- [x] Endereço de até 8 KiB (antes 255 B) e até 10 redirecionamentos (antes 4).
- [x] Endereço final depois de redirecionamento: a aba mostra o endereço final e os links relativos partem dele.
- [x] `<meta http-equiv=refresh>` de até 10 s. O de dentro do `<noscript>` é ignorado, porque o Fer roda JS.
- [x] Identificação `Mozilla/5.0 (X11; FerOS x86_64) Fer/0.23`: o token de compatibilidade que todo navegador manda,
      com o nome verdadeiro.
- [x] Linha de base do JavaScript medida (tabela abaixo).

### N2 — Rede de navegador de verdade (C24: **em boa parte entregue**)

- [x] Conexão mantida (*keep-alive*) e um *pool* por servidor (8 conexões, 15 s). Conexão reaproveitada que morre antes
      da resposta é refeita uma vez.
- [~] Resposta **em fluxo**: o corpo é gravado enquanto baixa, com aviso de progresso a cada 256 KiB (`MODE_STREAM`,
      `K_PROG`). Falta passar por memória compartilhada em vez de arquivo crescendo; é isso que o vídeo vai usar.
- [x] `Range` (e qualquer cabeçalho permitido) vindo de `fetch`/XHR; `206` e `Content-Range` passam inteiros.
      Cabeçalhos proibidos pela especificação Fetch são barrados.
- [x] Cache HTTP (`Cache-Control`, `Expires`, `ETag`, `Last-Modified`, `304`) em `/cache/http`, teto de 48 MiB; o
      índice é relido do disco quando o `net-svc` nasce.
- [x] Cookies persistentes no disco (`/config/cookies.txt`): só o `net-svc` lê.
- [ ] Brotli (as fontes WOFF2 precisam dele).
- [ ] Resolução AAAA e IPv6 no smoltcp.
- [~] HTTP/2: codec pronto e conferido contra o `h2`/`hpack` do Python (HPACK, quadros, controle de fluxo). Falta o
      ALPN `h2` no rustls e a conexão multiplexada no `net-svc`. HTTP/3/QUIC fica para depois.
- [ ] Retomada de sessão TLS.

**Régua:** 40 imagens de um mesmo host em menos de 2× o tempo de uma; um vídeo de 100 MiB passando sem ocupar 100 MiB
em `/cache`.

### N3 — JavaScript: de interpretador de árvore a motor de bytecode

O maior bloco. O YouTube, o Google e quase todo site grande dependem dele.

1. **N3a, bytecode** (C28: **entregue, primeira versão** — `jscore/src/vm/`, números em `docs/STATUS-C28.md`). Compilador da AST para um bytecode de registradores, e uma VM com:
   - *shapes* (classes ocultas) e *inline caches* nas leituras de propriedade;
   - inteiros de 31 bits sem alocação;
   - pilha própria.

   O `Rt` atual continua sendo o "lado de fora" (objetos nativos, DOM). Os mesmos testes do `jscore` passam nos dois
   motores, comparados lado a lado até o antigo sair.
2. **N3b, linguagem completa** (C29: **1ª parte entregue** — geradores, `async` e geradores `async` como corrotinas, `for await`, for…of preguiçoso que fecha o iterador, `Proxy`/`Reflect` completos; `docs/STATUS-C29.md`. C31: **2ª parte entregue** — `Symbol` completo, `BigInt`, `ArrayBuffer`/arrays tipados/`DataView` com memória compartilhada, `WeakRef`/`FinalizationRegistry`, módulos ES com `<script type=module>`, `import()` e `import.meta`, `Intl` mínimo, buracos de array; `docs/STATUS-C31.md`): geradores e `async` de verdade (corrotinas na VM), `Proxy`/`Reflect`, `Symbol` completo,
   `TypedArray`/`ArrayBuffer`/`DataView`, `BigInt`, `WeakMap`/`WeakRef`, módulos ES (`import`/`export`, `<script
   type=module>`), `Intl` mínimo (pt-BR e en).
3. **N3c, GC incremental e geracional**, com pausas abaixo de 2 ms (cabem no Compasso).
4. **N3d, JIT de base x86-64.** Exige do kernel uma syscall de página W^X (RW → RX), só para o processo do navegador.

**Régua:**

| Caso (`linha_de_base.rs`, release, host) | C23 (árvore) | C28 (bytecode) | Meta N3a (bytecode) | Meta N3d (JIT) |
|---|---|---|---|---|
| laço numérico (1e6 somas) | 395,7 ms | 61,6 ms | ≤ 60 ms | ≤ 8 ms |
| recursão fib(22) | 30,3 ms | 6,8 ms | ≤ 6 ms | ≤ 1 ms |
| propriedades (200 mil leituras) | 136,8 ms | 31,7 ms | ≤ 20 ms | ≤ 3 ms |
| vetor (50 mil push + sort) | 180,1 ms | 73,5 ms | ≤ 40 ms | ≤ 10 ms |
| closures e métodos (100 mil) | 81,1 ms | 30,6 ms | ≤ 15 ms | ≤ 3 ms |
| texto (20 mil concatenações) | 21,6 ms | 11,5 ms | ≤ 8 ms | ≤ 4 ms |
| script minificado de 2,5 MiB (análise + execução) | 288,9 ms | 396,8 ms (C28.1: 203–212 ms) | ≤ 120 ms | ≤ 120 ms |

A coluna C28 foi medida noutro computador que a C23: nele a árvore dá 455 / 37,6 / 153 / 209 / 92 / 25,3 / 384 ms nos
mesmos casos (a comparação justa está em `docs/STATUS-C28.md`). O script grande é quase todo análise sintática: na C28.1
o léxico e o parser ficaram ~1,9× mais rápidos; o resto é alocação dos nós (próximo passo: arena de nós).

Além do tempo, a porcentagem do test262 por área: 60% em N3a, 85% em N3b, 95% antes de N7.

### N2½ — Um DOM e um HTML só (C24: **entregue**, com dois restos)

- [x] Analisador HTML5 pela especificação (crate `html5`): tokenizador inteiro, construtor da árvore com todos os
      modos de inserção, adoção, *foster parenting*, SVG/MathML, `<template>`, fragmento, e a regra de 2025 do
      `<select>`. **1792/1792** na suíte `tree-construction` do html5lib, com piso de 100% no teste.
- [x] O DOM dos scripts e a árvore do desenho saem dele; os dois analisadores antigos saíram.
- [x] O motor de CSS desenha a árvore dos scripts direto, sem virar HTML e ser analisada de novo.
- [x] `requestAnimationFrame` uma vez por quadro do Compasso, com a hora em que o quadro aparece; a interface pede
      quadros enquanto a página pede e dorme quando ela para.
- [ ] O `Doc` antigo (links, campos e imagens para o toque e os formulários) ainda vem do HTML serializado.
- [ ] No navegador em processo próprio, o rAF segue a cadência do processo; a hora do Compasso ainda não atravessa o
      IPC.

**Régua:** html5lib `tree-construction` (feito); fatias do WPT `dom/` (falta).

### N4 — Mídia da web

1. **N4a, `<video>` de verdade:** `HTMLMediaElement` com eventos, `currentTime`, `buffered` e `play()`/`pause()`, tocando
   MP4 e WebM progressivos pela rede (N2 em fluxo), com decodificação pelo FerMedia (hardware) e o plano de vídeo do
   Compasso. É o degrau do 360p de reserva.
2. **N4b, MSE:** `MediaSource` e `SourceBuffer` para MP4 fragmentado e WebM, com evicção por teto, troca de qualidade e
   duas trilhas (áudio e vídeo separados) sincronizadas pelo relógio do som. Os leitores de contêiner já existem em
   `mp3core`.
3. **N4c, Web Audio mínimo** (`AudioContext`, `GainNode`), que muitos players usam.
4. Sem EME/DRM: o YouTube comum não precisa; serviços com DRM ficam de fora.

**Régua:** um player DASH de referência (dash.js com um vídeo de teste aberto) trocando de qualidade sem travar, com a
cadência regular do `vpace` acima de 95% no Surface Go.

### N5 — WebAssembly

Validador, interpretador (N5a) e compilador de base (N5b, junto com o JIT do N3d). Muitos sites e bibliotecas de mídia
usam.

**Régua:** a suíte de especificação do WebAssembly (testes `.wast`).

### N6 — Desempenho e isolamento

- Um processo por site (o *sandbox* já existe por processo).
- Desenho do layout em fatias com *display list* e dano por região, ligado ao planejador de dano do Compasso.
- Canvas 2D.
- WebGL fica para muito depois: a HD 615 precisa de um driver 3D, que é outro projeto do tamanho deste.

### N7 — YouTube

**Pré-requisitos:** N2, N2½, N3b, N4b e N5a.

**Critérios:**
1. A página `/watch` carrega e o player do próprio YouTube roda no `jscore`. Os desafios e a prova de origem são
   resolvidos pelo código da página, como em qualquer navegador. O Fer não imita outro navegador nem contorna nada.
2. O vídeo toca por MSE em VP9 perfil 0 ou H.264 até 1080p, com decodificação por hardware e áudio Opus sincronizado.
3. Busca, controles, tela cheia e troca de qualidade funcionam.

**Risco conhecido:** a prova de origem (BotGuard) mede o ambiente de JavaScript. Um motor incompleto pode ser tratado
como robô. Por isso o N3 é medido pelo test262 e não só pela velocidade.

## Como cada etapa entra

Cada etapa é uma ou mais C-versões, no formato das anteriores:
- `STATUS-Cxx.md`;
- testes no host primeiro;
- QEMU quando der;
- o aparelho por último, com o arquivo de diagnóstico.

Uma etapa só começa quando a régua da anterior está verde.
