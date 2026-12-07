# Vídeo (C3.103, C3.104, C3.108)

Vídeo decodificado **sem a placa de vídeo** (só o processador), num player dentro do navegador.

## Formatos que tocam
| Contêiner | Vídeo | Som | Desde |
|---|---|---|---|
| MP4 (`.mp4`, `.m4v`, `.mov`, inclusive fragmentado) | H.264 (Baseline/Main/High), AV1 (`av01`) | AAC | C3.103 / C3.104 |
| WebM / Matroska (`.webm`, `.mkv`) | VP8, VP9 (perfil 0; 10 bits reduzido a 8), AV1 | Opus, Vorbis | C3.104 |

Um `.webm`/`.mkv` só com som toca pelo player de música (a tela do player diz "só áudio"). Ogg Theora (`.ogv`) não toca.

## Decodificadores
- **H.264:** crate `rusty_h264-decoder` 0.17.2 (BSD-2-Clause, sem `std`).
- **VP8:** `userland/vendor/vp8-decoder` — cópia sem `std` do `vp8-decoder` 0.1.1 ((MIT OR Apache-2.0) AND BSD-3-Clause; porte
  da seção 20 da RFC 6386, igual bit a bit aos vetores do projeto WebM).
- **VP9:** `userland/vendor/rusty-vp9` — cópia sem `std` do decodificador do `rusty_vp9` 0.2.1 (Apache-2.0; igual bit a bit
  aos 315 vetores de conformidade da libvpx). Superquadros (quadro escondido + mostrado) são separados.
- **AV1:** `userland/vendor/filmcraft-av1` — cópia sem `std` e num só fio do `filmcraft-av1` 0.9.0 (MIT OR Apache-2.0;
  feito da especificação AV1 1.0.0, igual bit a bit à libdav1d). O original usa fios (rayon, Mutex/Condvar); aqui roda o
  caminho de um fio que ele já tinha, com `Mutex`/`Condvar`/`OnceLock` de um fio só (`src/sync.rs`). Granulação de filme
  desligada (ruído sintético caro). Modo rápido automático: se o vídeo atrasa, os quadros que nenhum outro usa de
  referência pulam os filtros (o "draft" do decodificador).
- **Contêiner WebM/Matroska, áudio do WebM, leitor de MP4, reordenação, seek e conversão de cor:** do Fer, em
  `userland/mp3core/src/{mkv,mka,mp4,video}.rs`.

## Tamanho (C3.107: sem teto)
- **Resolução:** não há mais teto (antes 1080p, e 720p no AV1). 4K e 8K abrem e o quadro é reduzido para a tela. O
  único limite é a **memória** que o decodificador vai pedir (`mp3core::video::mem_estimate`). A GUI compara com o heap
  livre antes de abrir e, se não couber, diz quantos MB precisaria, em vez de travar. Medido no host: 4K H.264 e VP9 e
  8K H.264 decodificam certo.
- **Heap:** a GUI agora pede 512 MiB e o kernel dá o que couber deixando 96 MiB livres
  (`kernel::process::heap_pages_for`), nunca menos que os 96 MiB de antes. O alocador lê o tamanho real no começo do
  heap (`nxrt::rt::heap_size`).
- **Arquivo:** não há mais teto (antes 32 MiB):
  - **Pendrive:** o vídeo é lido **aos pedaços**, com um cache de 8 blocos de 1 MiB; um filme de vários GB nunca passa
    inteiro pela RAM.
  - **Disco do sistema:** é lido inteiro, porque o kernel só lê em sequência. Nesse caso o teto é a RAM; filmes
    grandes devem ficar no pendrive.
- **Download:** o navegador não corta mais em 24 MiB; a gravação só para no espaço livre do disco (`MAX_BODY`).
- **Velocidade no host:**
  - 4K H.264 (preset ultrafast): 50 quadros/s;
  - 4K VP9: 14 quadros/s;
  - 8K H.264: 9 quadros/s.

  No Surface Go (3 a 5 vezes mais lento) 4K deve rodar engasgando e 8K bem lento, porque não há GPU decodificando; o
  modo rápido liga sozinho acima de 1080p. 1080p continua sendo o que roda liso.

## Velocidade medida (host, Xeon 2,3 GHz, um fio, incluindo a conversão para RGB 640×480)
| 720p 30 q/s | quadros/s no host | estimativa no Surface Go (3–4× mais lento) |
|---|---|---|
| VP8 | 209 | ~55–70 |
| H.264 | 180 | ~45–60 |
| VP9 | 161 | ~40–55 |
| AV1 | 66 (480p: 120) | ~17–22 (480p: ~30–40) |

AV1 em 720p fica abaixo de 30 quadros/s no aparelho: o modo rápido ajuda, mas o vídeo pode atrasar em relação ao som.
480p acompanha.

## Quando o processador não acompanha (C3.108)
Medido no Surface Go: 1080p H.264 levava ~45 ms por volta do laço. O que mudou:
- **Quadros que ninguém usa de referência** (H.264 com `nal_ref_idc = 0`, em geral dois terços dos B-frames) e cujo
  tempo o relógio já passou não são decodificados (`VideoStream::set_late`). Nenhum outro quadro depende deles, então
  a imagem dos seguintes fica igual (teste `late_frames_nobody_references_are_skipped_without_damaging_the_rest`).
  Também valem para o seek: os descartáveis antes do alvo são pulados.
- **Mais de 1 s atrás** por 4 voltas: salta para o último quadro-chave que já devia estar na tela
  (`VideoStream::catch_up`); o som segue sem parar.
- **Cores com SSE2** (8 pixels por vez, os mesmos inteiros da fórmula): 1080p→1800×1012 em 4,4 ms no host
  (antes 10,7 ms). O quadro é convertido nos pixels do anterior, que o shell devolve (`Shell::video_buffer`): antes
  eram três passadas extras de 7 MB por quadro (apagar, `clone`, `Canvas::new`).
- O laço mede o vídeo à parte: linha **"Vídeo (decodificar + cores)"** no Monitor. O vídeo usa de propósito o tempo
  livre de cada volta, então não conta para "o sistema está pesado: feche um app".

Host (Xeon 2,1 GHz), 1080p H.264 High com B-frames: decodificar 9,2 ms por quadro; atrasado, 5,5 ms (87 de 180 pulados).
`VIDBENCH=video.mp4 cargo test --release -p mp3core speed_1080p -- --ignored --nocapture`.

## Player
Fica no navegador (link para o arquivo ou `<video>`/`<source>`); o Arquivos abre vídeos nele. O shell guarda só o estado
(`fer-core/src/shell/video.rs`); a GUI decodifica (`fer-gui/src/video.rs`, no máximo ~30 ms por volta). O som
do mesmo arquivo toca pelo player de música, e o relógio do vídeo segue o dele.

## Testes
- `tools/video-vectors.sh` gera os vídeos (libx264, libvpx, libvpx-vp9 em tempo real com superquadros, libaom, SVT-AV1),
  o CRC-32 de cada quadro decodificado pelo ffmpeg (AV1 pela libdav1d) e o PCM de referência do som dos WebM.
- `cargo test --ignore-rust-version -p mp3core` confere **cada quadro** dos 9 vídeos contra o ffmpeg (iguais bit a bit),
  o seek em 5 deles, arquivos estragados/cortados, e o som dos WebM (Opus e Vorbis: >100 dB de SNR, começo e fim exatos).
- `-p fer-core --test video_e2e` roda o caminho inteiro (navegador → player → decodificação → tela) para H.264, VP8,
  VP9 e AV1, com o som aberto pelo `open_audio`.
- Velocidade: `VIDBENCH=arquivo cargo test --release -p mp3core video::bench -- --ignored --nocapture`.

## Não feito
- Streaming (o arquivo é baixado inteiro antes de tocar), players com JavaScript (YouTube, MSE), HEVC, Theora, VP9
  perfis 1–3 com cor RGB, legendas, faixas múltiplas de som.
- Ampliação da imagem por vizinho mais próximo (bordas serrilhadas em vídeos pequenos ampliados).
