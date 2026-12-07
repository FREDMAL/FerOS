# C3.100 — Ogg Vorbis e áudio no navegador

Segunda etapa de "áudio e vídeo": um decodificador Vorbis próprio e o áudio ligado ao navegador.

## Decodificador Vorbis I (`userland/mp3core/src/vorbis.rs`)
- Escrito do zero pela especificação Vorbis I da Xiph.org.
- **Cabeçalhos:** identificação, comentários (título, artista e álbum) e setup.
- **Codebooks:** Huffman canônico, com atalho de tabela para códigos de até 10 bits, e quantização vetorial (lookup 1 e 2).
- **Floor e residue:** floor 1 e residue 0, 1 e 2.
- **Acoplamento:** quadrado-polar entre canais.
- **IMDCT rápida:** DCT-IV por FFT complexa de N/4. Foi conferida contra a definição direta, tanto em Python quanto num teste.
- **Janelas e overlap-add:** janelas Vorbis com troca de bloco curto/longo e overlap-add.
- **Duração e corte final:** a duração vem do último granule, que também corta o fim exato do arquivo.
- **Seek:** busca binária pelas páginas. A posição exata é calculada pelos tamanhos de bloco dos pacotes da página, sem
  aquecer além do ponto pedido.
- **Arquivos danificados:** uma página estragada é pulada e um arquivo cortado toca até onde houver.
- **Multicanal:** 3 a 8 canais são mixados para estéreo (central e surrounds a -3 dB, LFE fora).
- **Floor 0 não é suportado:** só codificadores anteriores ao libvorbis 1.0 o usavam.

## Player (Música e Arquivos)
- `.ogg`/`.oga` tocam no app Música (pendrive) e abrem pelo Arquivos.
- Funcionam forma de onda, seek, duração e tags.
- `mp3core::open_audio` reconhece pelo conteúdo, na ordem WAV, FLAC, Ogg Vorbis e MP3.

## Navegador
- **Abrir um arquivo de áudio** (link ou endereço `.ogg`, `.flac`, `.mp3` ou `.wav`) baixa para `/downloads` e transforma a
  aba num **player**. O player mostra título e artista (das tags), formato, site, um botão tocar/pausar, a forma de onda
  real tingida até a posição (tocar nela pula) e o tempo.
  - **Começa a tocar sozinho** e não abre o app Música.
  - Minimizar o navegador mantém tocando. Voltar, ir para outra página, fechar a aba ou fechar o navegador para o som,
    como um `<audio>` que some com a página.
- **`<audio>` e `<video>` nas páginas:** viram uma linha "[Áudio: nome — tocar]" com link para o player, e o texto de
  reserva ("seu navegador não suporta…") some.
  - Com vários `<source>`, ganha o primeiro formato que o Fer toca. Opus, AAC, MP4 e WebM ficam para depois; se só
    houver esses, o link baixa o arquivo.
  - Vídeo aparece como "[Vídeo: nome — baixar]".
- **Nome do arquivo baixado:** áudio servido sem extensão no endereço (`/stream?id=3`) ganha a extensão do
  `Content-Type` (`audio/ogg` → `.ogg`, `audio/mpeg` → `.mp3` etc.).
- **Formatos que ainda não tocam** (Opus, AAC, vídeo) mostram o download normal, com um aviso.

## Como foi verificado
- **Vetores de teste** (`tools/audio-vectors.sh`), gerados pelo libvorbis do ffmpeg 6.1:
  - q6 estéreo com tags;
  - q3 mono;
  - q0 a 48 kHz;
  - 5.1;
  - o `tone.ogg` da etapa anterior.
- **Referência:** o decodificador Vorbis nativo do ffmpeg.
- **Resultado:** em todos os arquivos, diferença máxima de **2 unidades** em 32768 e relação sinal/erro acima de **80 dB**
  (só arredondamento de ponto flutuante). O 5.1 mixado fica acima de 50 dB.
  - O ffmpeg entrega 128 quadros a menos nesse 5.1; o arquivo declara 48000, que é o que o Fer toca.
- **Seek:** cai na amostra certa em 0, 0,5, 1,37, 2,9 e 1,0 s, com no máximo 2 unidades de diferença.
- **Velocidade:** cerca de 386× o tempo real nesta máquina de testes (Xeon de 2,1 GHz). No Surface Go deve ficar bem
  acima de 100×.
- **Testes novos do navegador:**
  - abrir um `.ogg`: toca sozinho, pausa, pula, continua tocando ao minimizar, para ao sair da página, e Opus não é
    tocado;
  - página com `<audio>`/`<source>`: o link aponta para o `.ogg` resolvido e o player abre.
- **Testes visuais e de parser:** quadro novo `21b_navegador_player_audio` no teste visual, além de testes do parser
  HTML e de nomes de download.
- **Contagens:**

  | Pacote | Resultado |
  |---|---|
  | `mp3core` | 37 testes passam |
  | `netcore` | 38 passam |
  | `fer-core` | 237 passam; as 2 falhas antigas continuam as mesmas |
  | `athcore` | 78 passam |
  | `hdacore` | 27 passam |
  | Contratos C3 | OK |

- `fer-gui` e `net-svc` compilam para o alvo do Fer.

## Limites honestos
- Testado só no host, ainda não no Surface Go.
- Arquivos de áudio de mais de 4 MiB baixados pelo navegador ficam cortados (limite de arquivo do NextFS); toca o começo
  e a página avisa.
- O áudio é baixado inteiro antes de tocar (não é streaming).
- Ainda não tocam: Opus, AAC e vídeo (próximas etapas).
