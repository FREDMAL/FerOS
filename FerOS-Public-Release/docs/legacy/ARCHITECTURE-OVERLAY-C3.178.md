# C3.178 — Plano de vídeo NV12 por hardware (overlay)

Base: C3.177.

## Por que
No caminho por software, cada quadro 1080p em tela cheia é convertido de YUV para RGB, escalado e escrito pela CPU
(~7 MB por quadro); o Monitor mostrava ~5,6 ms por quadro. Só a memória do Surface Go leva ~0,5–1 ms para escrever
isso, então 0,1 ms só é possível se a CPU não tocar nos pixels. O plano de vídeo por hardware faz isso: o motor de exibição
lê a superfície NV12 do FerMedia direto da memória, converte e escala sozinho. Um quadro novo vira **uma escrita de
registrador** (`PLANE_SURF`), trocada pelo hardware no vblank.

## Como
- **media-svc**: com `overlay=1`, as superfícies de saída (NV12 com o UV em 4 KiB, `SurfDesc::nv12_scanout`) entram
  na janela da GGTT alinhadas a 256 KiB; cada `K_FRAME` leva o endereço gráfico; depois do detile a superfície é
  descarregada do cache (o motor de exibição não lê o cache da CPU).
- **gpucore::overlay** (puro, testado no simulador): divide a DDB do plano 1 (metade fica; do resto, 2/3 para o Y e
  1/3 para o UV), watermarks pelo método simplificado do driver, escalador livre do pipe A em modo NV12, plano 2 NV12
  linear; troca de quadro; mudança de retângulo; desligar em duas fases e voltar exatamente ao que era.
- **GUI**: liga na primeira vez que o vídeo cabe (duas fases, cada uma logo depois de um vblank), espera 3 quadros e
  confere o underrun do pipe; se houver, desfaz tudo e segue pelo software. Confere de novo a cada ~2 s de vídeo.
  Desliga quando o vídeo é coberto, fechado ou girado, quando o brilho é por software e antes de qualquer troca de
  resolução. O quadro substituído só volta ao motor depois do vblank seguinte (o plano ainda o varre até lá).
- **Marca de travada**: `/downloads/video-overlay.txt` diz "ligando..." durante a ligação. Se a partida travar ali,
  a próxima não tenta; o arquivo diz se ligou ou por que desligou.

## Como ligar
Uma linha `overlay=1` em `/downloads/video.cfg` (o mesmo arquivo de `brilho=1`/`vsync=1`). Apagar a linha volta ao
caminho por software.

## Limites
- O plano 2 fica **acima** da interface: por isso ele só é usado quando nada cobre o vídeo (a mesma regra do plano por
  software). Com menu, cortina ou janela por cima, o vídeo volta ao software na hora.
- Só vídeo decodificado pela GPU (NV12). Vídeo decodificado por software (I420) continua pela CPU.
- Watermarks pelo método simplificado: enquanto o plano está ligado, a memória não entra nos estados de economia mais
  fundos (gasta um pouco mais de bateria durante o vídeo).
- Cor: conversão BT.601 de faixa limitada do hardware, a mesma do caminho por software.

## Validação
- `cargo test -p gpucore` (51, com os testes do overlay: DDB sem sobreposição, watermarks válidos, volta exata, recusas).
- `cargo check` de fer-gui, media-svc, app-server, fer-demo; testes do fermedia.
- **Não validado no Surface Go**: os valores de DDB/watermark e os bits do escalador NV12 seguem o i915 para Gen9/KBL,
  mas só o aparelho confirma imagem correta sem underrun. Por isso vem desligado e com volta automática.
