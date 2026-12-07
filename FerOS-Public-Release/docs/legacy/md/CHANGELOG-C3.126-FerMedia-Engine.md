# C3.126 — FerMedia Engine: decodificação de vídeo fora da GUI e pela GPU (Intel HD 615)

Até a C3.125, a GUI abria o vídeo e decodificava tudo na CPU, dentro do próprio processo. Agora existe uma **camada
de mídia do sistema**, o FerMedia Engine, com a mesma ideia do VA-API/Media Foundation: quem quer vídeo pede quadros
e apresenta superfícies prontas. Player de vídeos, navegador e apps usam o mesmo mecanismo.

```text
Navegador / Player de Vídeos / Aplicativos        (só apresentam)
        │ IPC: abrir, relógio, pular, devolver superfície
FerMedia Engine — processo media-svc               (sobe no 1º vídeo)
  ├─ Hardware Decoder: Intel VDBox/MFX (anel do VCS, GGTT, comandos), H.264 primeiro
  ├─ Software Decoder: Rust (H.264, VP8, VP9, AV1) — reserva e AV1
  ├─ Gerenciador de superfícies: pools fixos NV12/I420, posse por geração, cercas da GPU
  └─ Video Processing: Tile-Y → NV12 linear, ordem de exibição
        │ memória compartilhada (syscall nova no kernel): nenhum quadro copiado entre processos
Video Presenter (GUI): plano no framebuffer (escala + BT.601 numa passada), relógio de áudio
```

## Codecs: o que vai para a GPU

| Codec | Antes | HD 615 | C3.126 |
|---|---|---|---|
| H.264 (Baseline/Main/High, 8 bits, progressivo) | CPU | VDBox/MFX | **GPU**, com volta automática para a CPU |
| VP8 | CPU | VDBox/MFX | CPU. A GPU suporta, mas o programa MFX do VP8 ainda não foi escrito |
| VP9 perfil 0 (8 bits) e perfil 2 (10 bits) | CPU | VDBox/HCP | CPU. O perfil é detectado e a rota já existe; falta o programa HCP do VP9 |
| HEVC Main/Main10 | não abria | VDBox/HCP | **reconhecido** (MP4 `hvc1`/`hev1`, Matroska), perfil lido e roteado. Ainda não toca: falta o programa HCP e não há HEVC por software. A mensagem na tela diz isso |
| AV1 | CPU | sem decodificação dedicada | CPU (software) |

Pelo passo 6, a prioridade foi o H.264. A tabela `fermedia::caps` separa o que o silício faz (`HwCaps`) do que o
FerMedia já sabe programar (`Backend`). Quando o VP8/VP9/HEVC ganharem o programa deles, basta ligar a chave
correspondente.

## H.264 pela GPU

### Lado de controle (`fermedia::h264`)

É o que um aplicativo VA-API faz antes de chamar o driver. Aqui, quem faz é o FerMedia:

- Lê SPS/PPS (incluindo listas de escala, com as regras de reserva A e B) e o cabeçalho de slice.
- Calcula a posição exata do 1º macrobloco (em bits, no domínio RBSP, contando o byte da NAL).
- Calcula o POC (tipos 0, 1 e 2) e trata lacunas de `frame_num`.
- Mantém o DPB com janela deslizante e as operações MMCO 1–6.
- Monta as listas de referência de P e B, aplica as modificações e faz o mapeamento para o "frame store" do MFX.
- **Validado contra o ffmpeg:**
  - Fluxos x264 de teste: Baseline com 2 slices; Main com B-pirâmide, 3 slices e pesos; High com 8×8, listas JVT, deblocking −2/1 e direto temporal; um sem deblocking.
  - Cada cabeçalho de slice bate campo a campo com o filtro `trace_headers`, inclusive a posição do 1º macrobloco.
  - A ordem de exibição tirada dos POCs é a mesma do decodificador do ffmpeg.
  - Os fluxos são gerados por `scripts/gen-fermedia-h264-fixtures.py`.
- Fluxos entrelaçados (PAFF/MBAFF), 4:2:2/4:4:4, mais de 8 bits e FMO saem do caminho de GPU e vão para o software.

### Hardware (`fermedia::gen9`)

- **Comandos MFX** (modo VLD, formato longo), conferidos com o driver VA-API da Intel (`gen8_mfd.c`, que o Gen9 usa
  para AVC). O comprimento de cada comando é testado.
- **Anel do VCS em modo legado** (sem execlists, sem GuC), como o i915 fazia no Skylake/Kaby Lake. A sequência:
  1. forcewake de mídia;
  2. anel parado;
  3. página de status;
  4. anel ligado;
  5. **autoteste**: uma cerca que precisa voltar em 100 ms.
- **Janela própria da GGTT**, na metade de cima da tabela. Antes de usar, todas as entradas são conferidas: se
  alguma aponta para memória de alguém, a GPU não é usada. Ao fechar o vídeo, os valores de antes voltam.
- **Cada imagem** vira um lote na GGTT seguido de uma cerca na página de status.
- **Travamento** (lote que não termina em 500 ms): o anel para e só o domínio de mídia é reiniciado
  (`RING_RESET_CTL` + `GDRST`). A tela não é tocada. O vídeo continua no software a partir do instante atual.
- **Autoverificação:** o primeiro quadro-chave que a GPU entrega é comparado com o do decodificador por software
  (H.264 é exato bit a bit). Se a diferença média passar de 1, a GPU é desligada pelo resto da sessão e tudo segue
  por software. Isso protege contra um erro de programação que só o aparelho revelaria.
- **Coerência de cache:** o FerMedia não mexe na tabela de cache da GPU (PPAT/MOCS). A CPU faz `clflush` do anel,
  dos lotes e do bitstream antes de a GPU ler, e da superfície antes de ler o resultado.
- **Testes sem GPU:** um VDBox simulado executa os anéis e lotes de verdade. Ele confere o modo legado com forcewake,
  a ordem dos comandos e se **todo endereço gráfico cai em página mapeada**. Os 4 fluxos x264 e os 4 MP4 do player
  passam inteiros. Também testam travamento + reinício, janela da GGTT ocupada e anel que não liga.

## O serviço (`media-svc`) e a GUI

- **Sobe sob demanda:** o serviço só é lançado na primeira vez que um vídeo é aberto (como pedia o passo 1, Fast
  Boot). Sem o módulo `media` no GRUB, ou se ele não responder, a GUI decodifica sozinha, como antes.
- **A GUI não decodifica:**
  - Ela manda o caminho e serve os blocos do arquivo (1 MiB) numa janela compartilhada. O driver USB vive na GUI, e
    o arquivo do sistema já está na RAM dela por causa do som.
  - Depois, só apresenta as superfícies que o motor avisa: plano direto no framebuffer, ou RGB quando a interface
    cobre o vídeo.
  - O relógio continua sendo o do áudio (C3.125). A GUI manda o relógio ao motor a cada 100 ms, e o motor pula o
    que já passou.
- **Superfícies:** são pools fixos, alocados uma vez por vídeo.
  - A posse anda por mensagem, com geração: uma devolução atrasada de antes de um pulo não libera nada.
  - Pool de decodificação: NV12 Tile-Y (referências + 3).
  - Pool de saída: NV12/I420 linear (8; 7 acima de 1080p).
  - Memória compartilhada é reaproveitada de vídeo em vídeo.
- **Se o motor recusar o arquivo:** a GUI tenta decodificar sozinha. Isso cobre formatos que só ela conhece e
  arquivos só de áudio. No HEVC, a tela mostra o motivo do motor.

## Kernel

- **Memória compartilhada** (`kernel/src/shm.rs`, testado no host): a syscall `SYS_SHM_ALLOC` (51, exige `CAP_DMA`)
  entrega páginas contíguas.
  - Elas ficam mapeadas no processo e no pai, **no mesmo endereço** (janela de 1 GiB depois do heap).
  - O endereço físico volta para quem alocou, para ir à GGTT.
  - As páginas só voltam ao sistema quando o **último** dono termina, porque a GPU pode estar lendo.
- **Catálogo:** `PROG_MEDIA = 18`, com o módulo opcional `media` no GRUB.
- **Build:** `scripts/build-userland.sh` gera `build/media.nximg` (heap de 256 MiB para o software).
  `build-iso.sh` copia o arquivo, se existir.
- O media-svc recebe só FS, IPC, PCI (BAR0 da GPU) e DMA. Sem framebuffer, sem entrada. **Ele não liga nem desliga
  o bus-master da GPU:** se o firmware o deixou desligado, tudo fica na CPU.

## Chave de segurança

Para desligar a GPU de vídeo sem recompilar, crie `/downloads/fermedia.txt` com a linha `gpu=0`. Tudo vai para o
software, ainda fora da GUI.

## Validação feita aqui

- `fermedia`: 24 testes. Cobrem:
  - cabeçalhos iguais ao ffmpeg, ordem de exibição, MMCO e modificações;
  - listas de escala;
  - Tile-Y;
  - pools e gerações;
  - protocolo;
  - rotas;
  - VDBox simulado de ponta a ponta;
  - MP4 do player pelo caminho exato do serviço.
- `shm.rs` isolado: 11 testes, com paging, mapeamento duplo, vida pelo último dono e buracos. `sched` 25, `power` 3.
- `mp3core` 70: o MP4 agora reconhece HEVC e o Matroska dá a mensagem de HEVC.
- `fer-gui` e `media-svc` compilam (a GUI sem aviso novo). As 37 telas de referência têm os mesmos hashes de
  antes.
- Só falham os mesmos 3 testes antigos (música/janelas/snapshot `02_lock_dragging`), que já falhavam no zip original
  C3.119.2.
- `scripts/test-c3126-fermedia.py` (18 contratos) está ligado em `make test-c3-contracts`, e todos os anteriores
  passam.

## O que só o Surface Go confirma

Nada aqui rodou numa GPU de verdade: o kernel bare-metal e o media-svc não compilam para o alvo final neste
ambiente. Rode `make userland c3-build` e confira na serial:

1. `[fermedia] GPU 8086:591e HD Graphics 615 ...` e `GPU: Cold`.
2. Ao abrir um MP4 H.264:
   - `VDBox ligado: anel do VCS respondeu ao autoteste` e `1o quadro da GPU conferido ... diferenca media 0.000`;
   - na GUI, `FerMedia: H.264 ... pela GPU (VDBox)`.
3. Se aparecer `GPU desligada nesta sessao: ...`, o motivo vem escrito: anel, GGTT, travamento ou imagem diferente.
   O vídeo continua tocando pelo software. Mande a serial.
4. No fim, a linha `fim: N quadros (M pela GPU)` mostra quanto foi pela GPU.

## Próximos passos

O programa HCP para **VP9** e **HEVC**, depois o MFX para **VP8**. As rotas, superfícies, anel e verificação já
estão prontos para eles. Também falta usar o escalador/plano de hardware no lugar do plano por software.
