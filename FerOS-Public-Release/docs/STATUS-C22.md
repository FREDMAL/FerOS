# FerOS C22 — drivers em processo próprio, disco em lote, mapa do IOMMU

Pedido: fazer o máximo da lista de próximas etapas da C21 (`docs/ISOLAMENTO.md`): disco sem a trava única, USB, som,
toque e sensores em processos próprios, sistema de arquivos fora do kernel e IOMMU. Tudo foi testado no QEMU;
**nada rodou no Surface Go** (bateria, botões, toque, USB, som e IOMMU de verdade ficam para o seu teste).

## O que ficou pronto

| Etapa | Resultado |
|---|---|
| 1. Disco sem a trava única | O kernel já soltava a trava global enquanto o driver trabalha (C3.150); o custo era **um setor por ida ao driver**. Agora até 16 setores (8 KiB) por ida: comando ATA de vários setores, lote no NVMe/eMMC, NextFS lendo e gravando blocos inteiros, E/S de blocos do Instalador de 8 em 8. **26.657 idas → 3.617 (7,4 setores por ida); arquivo de 6 MiB 5,2–5,7 s → 3,7–4,0 s (~30% menos)** |
| 2. USB em processo próprio | `usb-svc` (xHCI, hubs, pendrives, FAT/exFAT/NTFS/ISO9660). A interface usa a mesma API de antes, agora por pedidos e área compartilhada. No teste: pendrive achado, listado, lido e **gravado (300 KiB, conferidos)**; derrubado de propósito, volta em ~0,4 s e monta o pendrive de novo |
| 3. Som em processo próprio | `audio-svc` (HD Audio, mixer, sons do sistema, thread de tempo real 120). Música vai como PCM por um anel compartilhado; volta posição e relógio do áudio. Derrubado: volta em ~0,1 s e a música continua de onde estava |
| 4. Toque e sensores | `input-svc` (painel ELAN por I2C-HID e acelerômetro do Intel ISH). A interface recebe eventos prontos; derrubado, a recuperação do toque o recria (mouse e teclado continuam) |
| 5. Sistema de arquivos fora do kernel | **Não feito nesta rodada** (a mudança mais funda); plano em `docs/ISOLAMENTO.md` seção 6 |
| 6. IOMMU (VT-d) | **Primeiro passo**: o kernel entende a DMAR inteira (unidades, dispositivos, RMRR) e relata no boot. A tradução continua **desligada**: ligar mexe com o DMA de todos os dispositivos e só pode ser validado no aparelho |

## Peças novas

- `fer_rt::svc_protocol` e `fer_rt::svc`: protocolo comum dos drivers em processo próprio. Controle pelo IPC do kernel
  (remetente carimbado pelo kernel), dados numa área compartilhada criada pela interface, prazo por pedido, detecção
  de queda (`proc_alive`) e de travamento (prazo vencido).
- Catálogo do kernel: programas 25 (`usb-svc`), 26 (`audio-svc`), 27 (`input-svc`); módulos GRUB `usb`, `audio`, `input`.
- `kernel/src/platform/dmar.rs`: mapa do VT-d (testado no host).
- `fer.disk.batch=1`: volta ao um-setor-por-ida (só para comparar).

## Defeitos achados pelos testes novos (corrigidos)

- `fatcore`: um FAT32 pequeno (o que o `mkfs.fat -F 32` grava num pendrive pequeno) era lido como FAT16, com rótulo e
  raiz errados (o pendrive aparecia vazio).
- `hdacore`: o HD Audio do QEMU ficava mudo: com a contagem de respostas do RIRB em 1, o controlador parava depois de
  cada resposta do codec até o software limpar o aviso.

## Testes (QEMU)

| Teste | Resultado |
|---|---|
| `make iso` | ok, 0 avisos |
| `make test` | 1570 testes, 0 falhas, 0 avisos |
| contratos (`make contracts`) | ok (contratos antigos apontados para os arquivos que foram para os serviços) |
| `make validate`, `make test-qemu` | ok |
| `make test-selfheal` | disco (kernel), `acpi-svc`, `net-svc`, **`usb-svc`, `audio-svc`, `input-svc`** derrubados de propósito e recriados; pendrive lido e gravado antes e depois da queda; música tocou pelo `audio-svc` antes e depois; **0 travadas da interface** |
| `make test-disk-batch` | lote 7,4 setores por ida; ~30% mais rápido |
| `make test-iommu` | DMAR lida numa q35 com `intel-iommu` |
| `make test-gui`, `make test-freeze`, `make test-install` | ok |

Saídas em `evidencias/C22/regressoes.txt`.

## Para testar no Surface Go

- Toque e rotação agora vêm do `input-svc`: se o toque não responder, `/downloads/touch-diagnostico.txt` e o log
  `[toque]` continuam dizendo onde parou.
- Som: `/downloads/som.txt` agora é gravado pelo `audio-svc`.
- USB: `/downloads/usb.txt` agora é gravado pelo `usb-svc`. Copiar arquivos para um pendrive e o Instalador num
  pendrive passam pelo serviço (o Instalador num pendrive não foi testado no QEMU).
- O boot mostra `[IOMMU] DMAR: ...` com o mapa do VT-d do aparelho: esse texto é o que vai orientar a próxima etapa.
