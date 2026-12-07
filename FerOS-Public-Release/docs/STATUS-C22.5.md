# FerOS C22.5 — o vídeo volta a começar na hora

Pedido: ao tocar para iniciar um vídeo, ele demora para começar; antes era instantâneo.

## O que estava errado

1. **O arquivo inteiro era lido antes do primeiro quadro.** Ao abrir um vídeo do disco do sistema, a interface lia o
   arquivo TODO para a memória e só depois começava. Isso vinha do tempo em que a raiz do sistema era a memória: ler
   "do disco" era copiar de RAM para RAM, instantâneo. Com o FerOS instalado, `/downloads` e `/videos` estão no NextFS
   do eMMC/SSD, e um vídeo de 100 MB passava por inteiro pelo disco antes do primeiro quadro — com a tela parada.
2. **O som do vídeo lia o arquivo inteiro de novo**, 8 KiB por vez. Antes ele reaproveitava a cópia do vídeo; o vídeo
   espera o som começar (o relógio do vídeo é o do som).
3. **O diagnóstico de MP3 rodava em qualquer arquivo de som**, inclusive no som de um `.mp4`: procurava quadros MP3 em
   até 4 MiB e tentava abrir como MP3. Com o arquivo na memória isso não aparecia; lendo do disco, eram 8 MB lidos antes
   do primeiro som.
4. **A biblioteca do app Vídeos lia cada vídeo inteiro duas vezes** (duração/resolução e a capa) — e um toque numa capa
   esperava a leitura que estivesse em andamento terminar.

## O que mudou

- Arquivos do disco do sistema são lidos **aos pedaços**, só o que o demuxer/decodificador pede, quando pede
  (`apps/shell/src/kfile.rs`: blocos de 64 KiB, cache de 2 MiB) — o mesmo jeito que o pendrive já usava. O NextFS lê
  de qualquer posição (`lseek`). Vale para o vídeo (pelo FerMedia ou decodificado na interface), o som do vídeo, as
  músicas e a biblioteca do app Vídeos.
- Blocos pequenos de propósito: o som de um MP4 vem em pedaços de poucos KB espalhados entre os quadros do vídeo; com
  blocos grandes o som sozinho leria ~1,5 MB do disco por segundo.
- O diagnóstico de MP3 só roda em `.mp3`.
- O serial mostra `[fer] video: primeiro quadro na tela N ms depois do clique; K leituras de 64 KiB do disco`.

## Medido (QEMU, sistema instalado, vídeo H.264 1280×720 + AAC de 30 MB em /downloads)

| disco do QEMU | antes: só ler o arquivo inteiro | agora: do toque ao primeiro quadro (decodificação inclusa) |
|---|---|---|
| NVMe (o SSD do Surface Go de 128 GB) | 9,1 a 10,3 s | 1,5 a 1,9 s (4 leituras de 64 KiB) |
| IDE emulado (~0,4 MB/s no QEMU) | 71 s | 8,1 s |

O QEMU não tem a GPU Intel: o H.264 é decodificado por software, e o media-svc sobe no primeiro vídeo — a maior parte
desse 1,5 s. No Surface (decodificação pela GPU, disco de verdade) deve ser bem menos. O disco IDE do QEMU lê ~0,6 MB/s,
então lá tudo fica mais lento.

## Teste novo: `make test-video-disco`

Usa o disco instalado pelo `make test-install-nvme`, grava um vídeo de 30 MB (gerado pelo ffmpeg) em `/downloads` no
NextFS da imagem (pelo próprio código do NextFS do kernel, rodando no host: `c225_grava_arquivo_na_imagem`), liga
`fer.test.video=1` e toca o vídeo pelo app Vídeos depois de desbloquear. Compara o tempo até o primeiro quadro com o
tempo de ler o arquivo inteiro (o atraso de antes).

## No Surface Go (não testado aqui)

Toque num vídeo guardado em Downloads ou Vídeos: deve começar praticamente na hora. Abrir o app Vídeos também deve ficar
mais leve (as capas não leem mais os vídeos inteiros).
