# C3.127 — VP9 pela GPU (HCP) e a luz de fundo apagada de verdade com a tela bloqueada

## Tela bloqueada: luz de fundo apagada

**O problema:** até a C3.126, "tela apagada" (bloqueio pelo botão de energia ou por inatividade) era só preto por
software. O painel e o LED de fundo continuavam acesos, o que aparece no escuro e gasta bateria.

**A correção** (`gpucore/src/panel.rs`, testada no host): ao apagar, o Fer desliga a luz por **todos** os caminhos que
estiverem ligados, na ordem do i915, e guarda os valores para voltar:

1. `PP_CONTROL.EDP_BLC_ENABLE` (o sinal BKLT_EN que o PCH manda ao painel);
2. o PWM do PCH: ciclo 0 (ou cheio, com polaridade invertida) e PWM desligado;
3. a luz própria do painel pelo canal **AUX do eDP** (DPCD 0x720), quando o painel anuncia em DPCD 0x701 que liga a
   luz por AUX. O diagnóstico do vídeo já indicava luz "DPCD/EC" no Surface Go.

Ao acordar, a luz volta exatamente como estava (mesmo brilho), antes do primeiro quadro. Se a GUI terminar com a luz
apagada, ela é acesa de novo.

A **energia do painel e o enlace eDP continuam ligados**. Desligar o painel por completo exigiria treinar o enlace eDP
de novo ao acordar, e o Fer ainda não faz isso: a tela poderia não voltar. Com a luz apagada não se vê nada, e o grosso
do consumo da tela some.

- **Serial:** `[video] luz de fundo: ...`, uma linha por caminho, e `[fer] tela: apagada (luz de fundo apagada)`.
  Se nenhum caminho responder, aparece `só por software` e o motivo de cada um.
- **Desligar a correção:** `apagar_luz=0` em `/downloads/video.cfg`.

## FerMedia: VP9 pela GPU

| Codec | C3.126 | C3.127 |
|---|---|---|
| H.264 | GPU (MFX) | GPU (MFX) |
| **VP9 perfil 0** (8 bits, o do YouTube/WebM) | CPU | **GPU (HCP)**, com volta automática para a CPU |
| VP9 perfil 2 (10 bits) | CPU | CPU. A rota existe; faltam superfícies P010 |
| HEVC | reconhecido, não toca | igual. Veja abaixo |
| VP8 | CPU | CPU (próximo) |
| AV1 | CPU | CPU |

### Lado de controle (`fermedia::vp9`)

O que o aplicativo VA-API entrega ao driver:

- Separação de superquadros (o alt-ref escondido + o quadro mostrado num pacote só).
- O cabeçalho não comprimido inteiro. O HCP lê o comprimido sozinho.
- O estado entre quadros: 8 espaços de referência com o tamanho de cada um, deltas do filtro de laço e segmentação.
- Os parâmetros por segmento já calculados: quantizadores pelas tabelas do VP9 e níveis do filtro por referência e
  modo, como o libvpx/ffmpeg.
- **Validado:** os 99 quadros dos dois WebM VP9 do player (com superquadros e quadros escondidos) batem campo a campo
  com o `trace_headers` do ffmpeg, incluindo o tamanho dos dois cabeçalhos (`scripts/gen-fermedia-vp9-fixtures.py`).

### Hardware (`fermedia::gen9::hcp` e `hwvp9`)

- Comandos HCP conferidos com o `gen9_mfd.c` do driver da Intel. No Kaby Lake, o `HCP_PIPE_MODE_SELECT` tem 6 dwords
  e o VP9 liga o bit 6 do dword 4.
- Os **4 contextos de probabilidade** (2048 bytes cada, no layout que o HCP lê) ficam na CPU. Antes de cada quadro, o
  contexto escolhido vai para a GPU. Depois de um quadro com `refresh_frame_context`, o que a GPU adaptou volta para o
  contexto. As regras de reinício (chave, intra, resiliente, `reset_frame_context`) são as do driver.
- As tabelas padrão foram **lidas como texto** do `vp9_probs.c` do driver Intel (MIT) por um script próprio
  (`scripts/gen-fermedia-vp9-probs.py`). Nada de fora foi compilado ou executado.
- Ids de segmento zerados quando nada anterior vale. Vetores temporais em dois buffers que trocam de papel.
  Referências com reescala quando o tamanho muda.
- O **VDBox simulado** agora confere também os comandos HCP: ordem e **todos os endereços** (destino, linhas de
  deblocking/metadados, referências, vetores, probabilidades, ids de segmento, bitstream). Os dois WebM passam
  inteiros, com um quadro mostrado por pacote.
- O primeiro quadro-chave que a GPU entrega é comparado com o decodificador por software, como no H.264. Se não
  bater, a GPU fica desligada pelo resto da sessão e o vídeo segue pelo software.

### No serviço (`media-svc`)

O mesmo mecanismo serve H.264 e VP9:
- uma base comum liga a GPU: memória compartilhada, janela da GGTT, anel com autoteste;
- cada codec só acrescenta os buffers dele (`open_gpu_avc` / `open_gpu_vp9`);
- os pacotes do WebM vêm do índice do Matroska;
- o VP9 não tem janela de reordenação, porque já sai em ordem de exibição.

## HEVC: por que ainda não

O programa HCP do HEVC precisa do lado de controle do HEVC (VPS/SPS/PPS, conjuntos de imagens de referência, POC,
listas). Escrever isso sem um fluxo HEVC real para conferir seria programar a GPU no escuro. Este ambiente não tem
encoder HEVC. A biblioteca que tem um (PyAV, com libx265) não pôde ser instalada aqui, e compilar código de fora foi
bloqueado. Com um arquivo HEVC de amostra, ou essa permissão, o HEVC entra no próximo passo do mesmo jeito que o VP9:
conferido campo a campo contra o ffmpeg.

## Validação feita aqui

- `fermedia` 29: VP9 contra o ffmpeg, parâmetros de segmento, superquadros, HCP pelo VDBox simulado, regras do buffer
  de probabilidades, além de tudo da C3.126.
- `gpucore` 19, com a luz de fundo apagando e voltando por cada caminho, PWM invertido e painel sem AUX.
- `shm`/`sched`/`power` isolados, `mp3core` 70.
- As 37 telas de referência têm os mesmos hashes. Só os 3 testes antigos falham, como no zip original.
- `fer-gui` e `media-svc` compilam (a GUI sem aviso novo). `scripts/test-c3127-vp9-luz.py` (12 contratos) está
  ligado em `make test-c3-contracts`, e todos os anteriores passam.

## Para conferir no Surface Go

1. **Bloquear a tela (botão de energia):** o LED de fundo deve apagar. Na serial, as linhas `[video] luz de fundo: ...`
   mostram qual caminho funcionou. Ao tocar ou apertar o botão, a tela volta com o mesmo brilho.
2. **WebM VP9:** na serial devem aparecer `VDBox ligado...`, `1o quadro da GPU conferido ... 0.000` e, no fim,
   `fim: N quadros (M pela GPU)`.
