# C3.102 — navegador mais rápido, teclado automático, ícone de Wi-Fi e AAC

## Páginas demorando para abrir: corrigido
- **Causa principal:** o dispositivo de rede declarava `max_burst_size = Some(1)` ao smoltcp, que usa esse valor para
  limitar a **janela TCP anunciada**. A janela era de **um segmento (~1.460 bytes)**: o servidor mandava 1,4 KB e
  esperava a confirmação. Pelo Wi-Fi (50 a 100 ms de ida e volta) isso dá uns 15 a 30 KB/s. Uma página de 150 KB, mais o
  handshake HTTPS, levava de 5 a 10 segundos, e cada redirecionamento repetia tudo.
  - Agora a janela cabe no anel de recepção de cada placa: Wi-Fi até 40 segmentos (~58 KB; o HTT tem 128 buffers) e
    e1000 até 20 (~29 KB; 32 descritores).
  - O buffer de recepção de cada conexão passou para 64 KiB.
- **Cache de DNS (5 minutos):** a página, as imagens e os redirecionamentos do mesmo site não perguntam de novo ao DNS. O
  cache é limpo quando o Wi-Fi reconecta.
- **Corpo da página limitado a 96 KiB:** antes o serviço de rede baixava até 4 MiB de HTML (páginas modernas trazem
  centenas de KB de script) antes de avisar que terminou, mas o navegador só mostra os primeiros 96 KiB. Agora para ali
  e marca a página como cortada. Downloads de arquivo continuam até 4 MiB.
- **Teste de contrato:** `scripts/test-c3102-net-speed.py`, incluído no `make test-c3-contracts`, para a janela não
  voltar a 1 segmento.
- Sem QEMU neste ambiente, a melhora não foi medida na rede real. A conta acima é a do limite teórico; precisa de
  confirmação no Surface Go.

## Teclado na tela abre sozinho nas barras de pesquisa
- Tocar na barra de endereço do navegador, no campo de pesquisa da nova aba, num campo de texto de uma página ou na busca
  da tela inicial abre o teclado sozinho. Na tela inicial, ele digita na busca de apps.
- Continua valendo:
  - o Enter recolhe;
  - trocar de janela esconde;
  - tirar o foco da busca da tela inicial esconde.

## Ícone de Wi-Fi na barra de status
- Fica logo à esquerda da porcentagem da bateria e tem quatro estados:
  - leque de 3 arcos com ponto, aceso conforme o sinal (1 a 4 barras) quando conectado;
  - apagado enquanto procura ou conecta;
  - riscado com o rádio desligado;
  - sem chip, não aparece.

## AAC (MP4/M4A e .aac)
- **Decodificador AAC-LC (`userland/mp3core/src/aac.rs`), escrito do zero:**
  - AudioSpecificConfig e ADTS;
  - elementos de canal SCE/CPE/LFE/DSE/PCE/FIL;
  - todas as sequências de janela e o agrupamento das curtas;
  - seções, fatores de escala, pulsos, TNS, dados espectrais com os 11 codebooks e escape;
  - M/S, intensity stereo e PNS;
  - quantização inversa;
  - IMDCT 2048/256 com janelas seno e KBD, troca de forma e overlap-add.
- **Tabelas:** codebooks de Huffman e bandas copiados da crate `filmcraft-aac` (MIT/Apache-2.0, com atribuição em
  `aac_tables.rs`). Cada codebook é conferido como código de prefixo completo.
- **Leitor MP4/M4A (`mp4.rs`):**
  - `stsd`/`esds`, `stsz`/`stsc`/`stco`/`co64`;
  - lista de edição (`elst`): atraso do codificador e fim exato;
  - tags do iTunes (título, artista, álbum, faixa);
  - **MP4 fragmentado** (`moof`/`trun`), o formato do áudio do YouTube e de streaming.
- **`.aac` cru com ADTS:** inclusive com ID3 na frente.
- **Sem suporte:** HE-AAC (SBR/PS) toca só o núcleo, na metade da taxa e sem as altas frequências. Canais de acoplamento
  (CCE), Main/LTP e quadros de 960 amostras também ficam de fora.
- **Onde funciona:** `.m4a`/`.aac` tocam no app Música, abrem pelo Arquivos e abrem o player do navegador.
  `<audio>`/`<source>` com `audio/mp4` ou `audio/aac` conta como formato que toca. Vídeo (`.mp4`, `.webm`) continua só
  baixando.
- **Verificação contra o ffmpeg:**
  - arquivos testados: estéreo 128k com cliques que forçam janelas curtas, mono 22 kHz, ADTS, MP4 fragmentado e 48 kHz;
  - em todos, diferença máxima de **2 unidades** em 32768 e relação sinal/erro acima de **80 dB**;
  - 5.1 mixado acima de 30 dB;
  - seek exato (2 unidades);
  - PNS com a energia certa. O codificador do ffmpeg quase não usa PNS, então essa parte é menos exercitada.
  - O Fer corta o fim exato pela lista de edição; o ffmpeg 6.1 entrega o último quadro inteiro (até 1.024 amostras a
    mais).
- **Defeito achado na verificação:** o sinal dos coeficientes TNS estava invertido. Só os quadros com TNS divergiam; o
  erro foi achado comparando quadro a quadro e corrigido.
- **Velocidade:** cerca de 295× o tempo real nesta máquina de testes.

## Testes
- **Contagens:**

  | Pacote | Resultado |
  |---|---|
  | `mp3core` | 51 testes passam |
  | `netcore` | 38 passam |
  | `fer-core` | 244 passam; as 2 falhas antigas continuam as mesmas |
  | `athcore` | 78 passam |
  | `hdacore` | 27 passam |
  | Contratos C3, incluindo o novo de velocidade de rede | OK |

- **Testes novos:**
  - teclado automático: barra de endereço e busca da tela inicial;
  - ícone de Wi-Fi: desligado, procurando, fraco, forte, sem chip;
  - AAC: decodificação, PNS, 5.1, seek, arquivos estragados, fachada do player, navegador.
- **Imagens para revisão:** `tests/status_frames.rs` (ignorado por padrão) grava a barra de status.
- `fer-gui` e `net-svc` compilam para o alvo do Fer.
- Testado só no host, ainda não no Surface Go.
