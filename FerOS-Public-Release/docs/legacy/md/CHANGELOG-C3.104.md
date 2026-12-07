# C3.104 — páginas sem corte, vídeo WebM (VP8 e VP9) e AV1

## Navegador: páginas grandes não são mais cortadas
- **Antes:** o `net-svc` parava de baixar a página em 96 KiB e o navegador mostrava "Conteúdo cortado (página grande
  demais)". Sites modernos mandam centenas de KB (às vezes MB) de JavaScript e SVG dentro do HTML, então quase tudo
  passava do limite.
- **Agora a página vem inteira.** O `net-svc` passa o HTML pelo **enxugador** `netcore::slim` enquanto baixa, pedaço a
  pedaço, e grava só o que o motor usa:
  - saem `<script>`, `<noscript>`, `<template>`, `<svg>`, `<iframe>`, `<object>`, `<canvas>` e comentários;
  - CSS só acima de 512 KiB no total.
  - Os testes conferem que a página enxugada desenha **igual** à original, com o corpo cortado em qualquer ponto.
- **Parser (`netcore::html`):**
  - lê bytes em vez de um `Vec<char>` (4× menos memória);
  - regras CSS indexadas por id, classe e tag (cada elemento só testa as regras que podem casar);
  - tetos contra páginas hostis bem mais altos: 60.000 blocos (eram 2.000), 30.000 links (eram 1.024), 8.000 regras CSS
    (eram 600) e 40.000 letras por bloco (eram 4.000).
  - Um artigo de 2,2 MB com 12.000 links é lido em 86 ms no host.
- **Navegador:** uma página de 1,4 MB com 20.000 linhas abre, quebra as linhas e desenha em 80 ms. Rolar até o fim
  redesenha em menos de 1 ms.
- **O que ainda corta:** o teto de download (24 MiB) ou o espaço livre do disco, com o aviso "Página cortada: não coube
  inteira no espaço livre do disco".

## Vídeo WebM e AV1 (a última parte de "vídeo sem a placa de vídeo")
- **Contêiner WebM/Matroska, do Fer (`mp3core/src/mkv.rs`):**
  - EBML, `Info`, `Tracks`, `Cluster` com `SimpleBlock` e `BlockGroup` (`ReferenceBlock`, `DiscardPadding`);
  - lacing Xiph, EBML e fixo;
  - cluster e segmento de tamanho desconhecido;
  - leitura com janela de 64 KiB (o índice lê milhares de cabeçalhos pequenos).
- **VP8:** `vendor/vp8-decoder` (porte da RFC 6386, sem `std`).
- **VP9:** `vendor/rusty-vp9` (sem `std`). Os superquadros da libvpx em tempo real (quadro escondido + quadro mostrado no
  mesmo pacote) perdiam 1 quadro em cada 10; agora o decodificador é esvaziado até o fim.
- **AV1:** `vendor/filmcraft-av1` + `vendor/filmcraft-bitstream`, adaptados para rodar **sem `std` e num só fio**:
  - `rayon` e os fios de quadro saíram (fica o caminho de um fio que o original já tinha);
  - `Mutex`/`Condvar`/`OnceLock` de um fio só (`src/sync.rs`) e `thiserror` trocado por `Display`;
  - o reaproveitamento de planos guarda no máximo 24 MB (o original guardava 192 MB);
  - o caminho de um fio também foi testado no host, quadro a quadro;
  - AV1 em WebM (`V_AV1`) e em MP4 (`av01` + `av1C`).
- **Som do WebM (`mp3core/src/mka.rs`):** Opus e Vorbis alimentados pelos quadros do Matroska.
  - Posição exata de cada pacote, somando as durações. O tempo do bloco é arredondado ao milissegundo e erraria o seek.
  - Começo exato pelo pre-skip e fim exato pelo `DiscardPadding`; seek com pré-rolagem.
  - `open_audio` reconhece WebM: o app Música toca `.weba`/`.mka`, e o player de vídeo usa isso para o som.
- **Player:**
  - o navegador e o Arquivos abrem `.webm`/`.mkv` no player;
  - `<video>`/`<source>` com WebM vira "assistir";
  - a linha de informação mostra o codec ("320×240 · VP9");
  - um WebM só com som toca e o player avisa "só áudio";
  - Ogg Theora (`.ogv`) continua sem tocar, com aviso.
- **Memória:** o player de vídeo e o som do mesmo arquivo agora **compartilham os bytes** na RAM (`fer-gui/src/shared.rs`).
  Antes eram duas cópias, e o heap (blocos em potência de 2) reservava 2 × 32 MiB para um vídeo de 20 MiB.
- **Limites:** 1920×1080 para H.264/VP8/VP9 e 1280×720 para AV1, recusados com o motivo na tela. Se o AV1 atrasa,
  liga sozinho o modo rápido: os quadros que não são referência pulam os filtros.
- **Seek:** cai no quadro que está na tela no instante pedido, o último com tempo ≤ alvo. Antes caía no primeiro depois
  do alvo, e um `f32` de 1,2 s pulava o quadro de 1,2 s.

## Verificação
- **Vetores (`tools/video-vectors.sh`):**
  - VP8 + Vorbis;
  - VP9 em tempo real com superquadros + Opus;
  - VP9 em 350×198 (tamanho ímpar);
  - AV1 da libaom em WebM + Opus;
  - AV1 do SVT-AV1 em MP4.
- **Quadros:** todos os 9 vídeos (os 4 H.264 de antes + 5 novos) saem **iguais bit a bit** ao ffmpeg (o AV1 à libdav1d),
  quadro a quadro. O seek foi conferido em 5 deles, além de arquivos estragados e cortados.
- **Som:** WebM Opus e Vorbis contra o ffmpeg dão 105–106 dB de SNR, com o mesmo número de amostras.
- **Ponta a ponta (`video_e2e`):** navegador → player → decodificação → tela para H.264, VP8, VP9 e AV1, com o som pelo
  `open_audio`.
- **Velocidade no host** (720p, um fio, com a conversão para RGB):
  - VP8 209 quadros/s;
  - H.264 180;
  - VP9 161;
  - AV1 66 (480p: 120).
  - No Surface Go, espere 3–4× menos: AV1 em 720p não chega a 30 quadros/s; em 480p chega.
- **Testes:** userland com 758 testes passando. Só falham os 2 antigos (`music::…background_music…` e
  `win::…window_management_api…`), que já falhavam antes. Contratos `make test-c3-contracts` ok; build bare-metal da GUI e
  do `net-svc` ok.
- **Não testado no Surface Go.**

## Arquivos
- Novos:
  - `netcore/src/slim.rs`;
  - `mp3core/src/{mkv,mka}.rs`;
  - `fer-gui/src/shared.rs`;
  - `vendor/{vp8-decoder,rusty-vp9,filmcraft-av1,filmcraft-bitstream}`;
  - vetores `vid_vp8.webm`, `vid_vp9.webm`, `vid_vp9odd.webm`, `vid_av1.webm`, `vid_av1svt.mp4` com `.crc` e `.s16`.
- Alterados:
  - `netcore/src/{html.rs,lib.rs}`, `net-svc/src/main.rs`;
  - `mp3core/src/{video,mp4,lib,opus,vorbis}.rs`;
  - `fer-core/src/shell/{browser,video,music}.rs`;
  - `fer-gui/src/{main,video,media}.rs`;
  - `docs/VIDEO.md`, `docs/REDE.md`, `docs/SOM.md`;
  - `scripts/test-c3102-net-speed.py`.
