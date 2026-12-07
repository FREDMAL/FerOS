# C3.99 — FLAC no app Música e leitor Ogg (primeira etapa de "áudio e vídeo")

Primeira etapa do pedido de levar as tecnologias de mídia do Chrome ao Fer. A ordem combinada foi: áudio primeiro
(FLAC, depois Vorbis, Opus e AAC) e, por fim, vídeo decodificado em software (VP8, VP9, AV1 e H.264).

## O que entrou
- **Decodificador FLAC próprio** (`userland/mp3core/src/flac.rs`, segundo a RFC 9639). Implementa STREAMINFO, SEEKTABLE,
  comentário Vorbis (título, artista e álbum), subquadros CONSTANT/VERBATIM/FIXED/LPC, resíduo Rice (partições, escape),
  decorrelação estéreo (esquerda/lateral, lateral/direita, meio/lateral), CRC-8 do cabeçalho e CRC-16 do quadro.
  - Profundidades de 4 a 32 bits, convertidas para 16. Qualquer taxa de amostragem, inclusive 88,2 e 96 kHz (o player
    já reamostra).
  - **Multicanal (3 a 8 canais)**: mixado para estéreo com os mesmos pesos do ffmpeg (central e surrounds a -3 dB, LFE
    fora, normalizado). Antes de entrar aqui, pegar só os canais frontais perderia a voz, que fica no canal central.
  - **Seek**: pela SEEKTABLE ou pela proporção do arquivo, depois decodifica e descarta até a amostra exata.
  - **Quadros corrompidos**: pula para a próxima sincronia válida sem parar a música.
  - **Forma de onda**: o mesmo esquema de picos do MP3/WAV.
- **Leitor de contêiner Ogg** (`userland/mp3core/src/ogg.rs`): páginas com CRC-32 e remontagem de pacotes. Os
  decodificadores Vorbis e Opus das próximas etapas vão usá-lo.
- **App Música e Arquivos**: aceitam `.flac` (na lista do pendrive e no "abrir com"). O conteúdo decide o decodificador
  (`mp3core::open_audio`: RIFF/WAVE, depois `fLaC`, depois MP3), então um arquivo com extensão errada também toca. O
  diagnóstico `/downloads/mp3-diagnostico.txt` passa a identificar faixas FLAC.

## Como foi verificado
- `tools/audio-vectors.sh` gera arquivos de teste com o ffmpeg 6.1, junto com o PCM que o próprio ffmpeg decodifica:
  - estéreo 16 bits nos níveis 0, 5 e 12 (este com LPC Cholesky);
  - mono;
  - 24 bits;
  - 96 kHz/24 bits;
  - 5.1;
  - Ogg Vorbis e Ogg Opus.
- Resultados contra a referência do ffmpeg:
  - 16 bits: **bit a bit idêntico**.
  - 24 bits e 96 kHz: no máximo 1 LSB de diferença (só o arredondamento na conversão para 16 bits).
  - 5.1 mixado: diferença máxima de 8 em 32768, também só arredondamento.
- Também testados:
  - seek que cai na amostra certa, inclusive pela fachada que a Música usa;
  - CRCs de referência;
  - arquivos truncados ou com quadros estragados;
  - busca de sincronia perto do fim do arquivo.
- `cargo test -p mp3core`: 29 testes passam.
- `cargo test -p fer-core`: 235 passam. As 2 falhas (`music::background_music_survives_minimize…` e
  `win::window_management_api…`) já existiam antes desta etapa.
- `fer-gui` e `net-svc` compilam para o alvo do Fer.

## Bug encontrado durante os testes
Ao procurar a próxima sincronia perto do fim do arquivo, a busca podia ficar parada para sempre quando sobravam
exatamente 16 bytes. Isso acontecia ao desenhar a forma de onda, ou seja, toda vez que uma faixa FLAC era aberta.
Corrigido, com teste próprio. O último ponto da forma de onda agora usa o quadro anterior.

## Limites honestos
- Testado só no host, ainda não no Surface Go.
- A música toca do pendrive (como MP3/WAV). (Correção na C3.100: o limite de 2 KiB é só do `/tmp`; o `/downloads`
  fica no NextFS, que aceita até 4 MiB por arquivo. A C3.100 liga o áudio ao navegador.)
- Vorbis, Opus e AAC ainda não decodificam: só o contêiner Ogg é lido. Essas são as próximas etapas.
