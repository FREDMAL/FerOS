# Isolamento e auto-recuperação do FerOS — comparação com o seL4 e o BeOS (C21, atualizado na C22)

Pergunta: o kernel do FerOS segue a lógica do seL4 (drivers e sistemas de arquivos em espaço de usuário, isolados;
um driver que trava ou estoura a memória é morto e recriado em frações de segundo, sem derrubar o resto) e a
multitarefa do BeOS (a interface nunca trava)?

Resposta curta: **em parte**. O kernel já roda em Ring 3 os drivers de disco, rede, vídeo (decodificação) e os apps,
mas até a C20 ele **não recriava quase nada** que caía, e a **interface (fer-gui) carregava vários drivers dentro
dela**: um travamento de USB, som, toque ou ACPI parava a tela. A C21 começa a corrigir isso (seção 4).

## 1. O que roda onde (C22)

| Onde | O que |
|---|---|
| **Kernel (Ring 0)** | escalonador, memória, IPC (mensagens, portas, semáforos e áreas no estilo BeOS), **VFS + NextFS + RamFs**, teclado/mouse PS/2, política de PCI e de ACPI (o que cada processo pode tocar), relógio, SMP |
| **Processos de serviço (Ring 3)** | `disk-svc` (ATA, NVMe, eMMC), `net-svc` (e1000, Wi-Fi QCA6174, TCP/IP, TLS), `media-svc` (vídeo), `acpi-svc` (C21: bateria, botões, diagnóstico ACPI), **`usb-svc` (C22: xHCI, hubs, pendrives, FAT/exFAT/NTFS/ISO9660)**, **`audio-svc` (C22: HD Audio, mixer, sons do sistema, thread de tempo real)**, **`input-svc` (C22: toque I2C-HID e sensor de rotação ISH)**, `wifi-diag`, `display-svc`, `root-manager` |
| **Apps (Ring 3)** | navegador, Arquivos, Imagens, Vídeos, apps `.fer` |
| **Dentro da interface (fer-gui)** | shell e compositor, **GPU** (brilho, modo de tela), decodificação de MP3 (só cálculo: o PCM vai para o `audio-svc`), Instalador e atualização (a gravação numa thread de prioridade baixa). Toque, USB e som saíram na C22 |

## 2. Comparação

| | seL4 | BeOS | FerOS (C22) |
|---|---|---|---|
| Tamanho/garantia do kernel | ~10 mil linhas, **verificado formalmente** | kernel monolítico com add-ons | kernel grande (VFS e sistemas de arquivos dentro), sem verificação |
| Drivers | todos em espaço de usuário | **no kernel** (add-ons de kernel) | disco, rede, vídeo, ACPI, **USB, som, toque e sensores** em processos próprios (C22); só a GPU ainda dentro da interface |
| Sistemas de arquivos | espaço de usuário | servidor + kernel | **no kernel** |
| Permissões | capabilities por objeto (cada página, cada endpoint) | usuário/grupo | **bits de capacidade** por processo (`CAP_PCI`, `CAP_DMA`...): mais grosso |
| DMA | isolado por IOMMU quando há | sem | **IOMMU ainda desligado**: a C22 lê o mapa da DMAR (unidades, dispositivos, RMRR); um driver com `CAP_DMA` ainda alcança a RAM toda pelo dispositivo |
| Recriar quem cai | o servidor que supervisiona recria | `media_server`/`input_server` reiniciáveis à mão | disco (pelo kernel), `acpi-svc`, `net-svc`, `media-svc` (C21), **`usb-svc`, `audio-svc`, `input-svc` (C22)** pela interface; a interface pelo kernel (3 vezes) |
| Multitarefa da interface | n/a | `app_server` separado, uma thread por janela | interface num processo; apps pesados e os drivers que podem travar (USB, som, toque) em processos próprios |

Ou seja: o FerOS é um **híbrido** — mais isolado que o BeOS (que tinha drivers no kernel), bem menos que o seL4. Dá
para chegar perto do modelo do seL4 nas partes que importam para "não travar nunca" (seção 5), mas a verificação
formal e as capabilities por objeto do seL4 são outro projeto.

## 3. De onde vinham as pausas de 200–300 ms

Medido pelo próprio detector de travadas da interface (`[fer] travada:` no log serial, `/downloads/travadas.txt` no
aparelho), em todas as rodadas de teste da C20 no QEMU:

| Etapa do laço da interface | Pior | Quantas | Causa |
|---|---|---|---|
| `instalador` | **1658 ms** | 367 | gravava 256 KiB por volta do laço |
| `shell.render (inicio/bloqueio)` | 239 ms | 5 | primeiros quadros |
| `botoes.auto (ACPI/AML)` | **224 ms** | 4 | interpretar o AML do firmware dentro da interface |
| `bateria.start` | **203 ms** | 3 | idem |

No aparelho entram também as etapas que o QEMU não exercita (USB, som, toque). O arquivo `/downloads/latencias.txt`
(C18) e o `/downloads/travadas.txt` mostram, no Surface, quais etapas passam de 25 ms.

## 4. O que a C21 mudou

1. **Driver de disco se recupera sozinho** (kernel): se o `disk-svc` cair (exceção, vigia de tempo, IRQ que não
   veio), o kernel o recria da mesma imagem, ele acha os mesmos discos e o pedido que falhou é repetido. Quem lia ou
   gravava não fica sabendo. Teto: 3 recriações por minuto, 20 desde o boot. No teste: recriado em ~3 ms.
2. **Bateria, botões e diagnóstico ACPI saíram da interface** para o processo `acpi-svc`. O motor AML (que parava a
   tela 200+ ms) roda lá; a interface só recebe mensagens prontas. Se o AML travar ou o processo cair, a tela continua.
3. **Supervisor de serviços** na interface (`fer_core::supervisor`): `acpi-svc`, `net-svc` e `media-svc` são vigiados
   (o kernel ganhou `SYS_PROC_STATUS`, "este filho ainda vive?"). Quem cai é recriado em 100 ms; se cair de novo, em
   1 s e 3 s; mais de 3 quedas num minuto, espera 2 minutos; 12 desde o boot, desiste e avisa.
4. **Instalador numa thread de trabalho de prioridade baixa** (o jeito do BeOS): a gravação do disco e a varredura
   dos discos (ler GPT, FAT e manifestos) rodam numa thread própria do processo, em `B_LOW_PRIORITY` (5), abaixo da
   interface (`B_DISPLAY`, 15); a interface só lê o passo e a porcentagem. No `make test-install`: antes **367 travadas
   de até 3,1 s** durante a instalação; agora **nenhuma**. Duas tentativas no caminho, registradas porque explicam o
   kernel: fatiar por tempo não bastava (um pedaço de 32 KiB na FAT leva 0,5–0,7 s no QEMU), e a thread na mesma
   prioridade da interface só trocou o nome da travada (237 travadas de ~130–295 ms em outras etapas, porque a
   interface esperava a vez dela). Pendrive USB (que é da interface) ainda grava fatiado no laço, até o USB virar
   serviço.
5. **Teste de auto-recuperação** (`make test-selfheal`): derruba o driver de disco, o `acpi-svc` e o `net-svc` de
   propósito e confere que a interface responde a todos os pulsos e que os três voltam.

## 5. O que a C22 fez (as etapas da lista)

1. **Disco em lote (etapa "disco sem a trava").** Olhando de perto, o kernel já soltava a trava global (BKL) enquanto
   o `disk-svc` trabalha e enquanto espera a IRQ (C3.150); o custo real era **uma ida e volta ao driver por setor de
   512 bytes**. Agora um pedido leva até 16 setores (8 KiB): o ATA usa um comando de vários setores, o NVMe e o eMMC
   fazem o lote dentro do driver, o NextFS lê e grava blocos inteiros direto no buffer, e a chamada de E/S de blocos
   (Instalador) vai de 8 em 8 setores. `make test-disk-batch` (dois boots, mesmo build): **26.657 idas → 3.617
   (7,4 setores por ida)** e o arquivo de 6 MiB do autoteste **5,5 s → 4,2 s**. O que sobra é a própria transferência
   PIO emulada pelo QEMU.
2. **USB em processo próprio (`usb-svc`).** O mesmo driver (xHCI, hubs, armazenamento em massa, FAT/exFAT/NTFS/ISO9660)
   saiu da interface. A interface fala com ele pelo `svc_protocol` (novo, em `fer-rt`): pedidos pequenos pelo IPC do
   kernel e os dados (até 256 KiB por pedido) numa área compartilhada que a interface cria. Prazo de 25 s por pedido:
   travado, a cópia recebe erro em vez de esperar para sempre. No teste: pendrive FAT32 achado, listado e lido pela
   interface; o serviço derrubado de propósito volta em ~0,4 s e monta o pendrive de novo.
3. **Som em processo próprio (`audio-svc`).** Driver HD Audio, mixer, sons do sistema e a thread de tempo real (120)
   saíram da interface. A interface manda comandos e o PCM da música por um anel de um produtor e um consumidor
   numa segunda área compartilhada; volta a posição e o relógio do áudio (o vídeo e o app Música seguem esse
   relógio). Caiu: volta em ~0,1 s e a música continua de onde estava. Travou (3 comandos sem resposta): a interface o
   encerra e ele é recriado.
4. **Toque e sensor de rotação em processo próprio (`input-svc`).** Painel ELAN (I2C-HID) e acelerômetro (ISH) saíram
   da interface; ela recebe eventos prontos (dedo/posição, rotação). Caiu: a recuperação do toque que já existia o
   recria; enquanto isso mouse e teclado continuam.
5. **IOMMU (VT-d), primeiro passo.** O kernel agora entende a tabela DMAR inteira (unidades de remapeamento, quais
   dispositivos cada uma cobre, regiões RMRR que precisam ficar 1:1) e relata no boot (`make test-iommu`, numa q35 com
   `intel-iommu`). A tradução **continua desligada**: ligar mexe com o DMA de todos os dispositivos (até o vídeo) e só
   pode ser validado no Surface Go de verdade.
6. **Sistema de arquivos fora do kernel: não feito nesta rodada.** É a mudança mais funda (o VFS e o NextFS estão no
   kernel e todos os processos dependem deles). Plano na seção 6.

Dois defeitos reais apareceram pelos testes novos e foram corrigidos: o `fatcore` lia um FAT32 pequeno (como grava
o `mkfs.fat -F 32` num pendrive pequeno) como FAT16, com rótulo e raiz errados; e o `hdacore` deixava o HD Audio do
QEMU mudo (contagem de respostas do RIRB = 1: o controlador parava depois de cada resposta).

## 6. O que ainda falta (próximas etapas)

1. **Ligar o IOMMU** (opcional no começo: `fer.iommu=1`): tabela de contexto por dispositivo, páginas de DMA de cada
   driver mapeadas só para o dispositivo dele, RMRR 1:1, e a GPU com o mapa do firmware. Testar no QEMU (q35 +
   `intel-iommu`) e depois no Surface Go.
2. **Sistema de arquivos fora do kernel** (`storage-svc` com o NextFS): o kernel passa a repassar `open/read/write`
   para o serviço (como já faz com o disco), com o mesmo esquema de área compartilhada; se o serviço cair, os arquivos
   abertos recebem erro e o supervisor o recria (o NextFS já é à prova de queda no meio da gravação).
3. **GPU fora da interface**: o modo de tela e o brilho ainda são programados de dentro dela.
4. **Pedido de disco assíncrono**: hoje quem pede espera o driver (sem a trava global, mas espera); com uma fila de
   pedidos, o kernel pode juntar pedidos de processos diferentes.
5. **Capabilities por objeto** (um endpoint, uma região, um dispositivo) no lugar dos bits por processo.

Com os itens da C22, a interface já é a "área que nada derruba" para USB, som, toque e sensores: o processo dela
desenha e distribui eventos, e esses drivers estão em processos que o supervisor recria.
