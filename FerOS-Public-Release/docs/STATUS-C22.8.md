# FerOS C22.8 — journal, lotes grandes (NVMe e eMMC), navegador em sandbox, IOMMU, compositor no boot, carregador UEFI próprio

Pedido: atacar os gargalos apontados na análise da árvore (camada gráfica, isolamento de DMA, caminho do disco,
sandbox do navegador e configurações, loader UEFI). Entregue em duas etapas: a primeira (seções 1 a 4) e, a pedido,
o que tinha ficado de fora (seções 5 a 7).

## 1. Configurações em /config

Todas as `.cfg` saíram de `/downloads` (que fica para os arquivos da pessoa e os relatórios de diagnóstico) e foram
para `/config`, junto do `wifi.cfg`. Um módulo único (`fer_rt::paths`) dá o caminho de cada uma para a interface, os
serviços e os apps. Na primeira partida depois da atualização, `paths::migrate()` move as antigas: copia, confere o
tamanho e só então apaga a de `/downloads` (uma queda no meio não perde nada; se as duas existirem, a de `/config`
vale e a antiga é sobra). O `make test-persist` agora grava uma configuração no formato antigo no disco instalado e
confere que ela volta de `/config` no boot seguinte.

## 2. Disco: journal, write-back e lotes grandes

**NVMe: um comando por lote.** O `disk-svc` mandava o NVMe ler um setor de 512 B por comando — e, com bloco de 4 KiB,
lia o bloco inteiro 8 vezes; gravar era ler + gravar por setor, e `OP_WRITE` mandava FLUSH a cada setor do lote.
Agora `read_run`/`write_run` levam o lote inteiro num comando (PRP1 + PRP2 ou lista de PRPs), respeitando o MDTS do
controlador, e o flush vai uma vez no fim. O lote do kernel subiu de 16 para 128 setores (64 KiB por ida ao driver,
no ATA também). Testado no simulador do NVMe com blocos de 512 B e 4 KiB, alinhado e desalinhado, e com MDTS pequeno.

**Journal + write-back no NextFS v3.** O cache do kernel era write-through de 32 setores: cada gravação de metadado ia
ao disco na hora, e cada `write_inode` custava dois FLUSH CACHE. Agora:
- cache de 1024 setores (512 KiB, 4 vias); bitmap, inodes, diretórios, extents indiretos e arquivos pequenos ficam
  sujos na memória por até 1 s;
- vão ao disco juntos, numa transação: dados → FLUSH → journal (cabeçalho com CRC, lista, setores) → FLUSH → lugares de
  verdade → FLUSH. Uma queda antes do commit deixa o estado anterior; depois, a montagem reaplica o journal;
- dados grandes vão direto ao lugar (sem gravar duas vezes); se a transação pendente libera blocos, ela vai antes, para
  um bloco liberado nunca receber dados novos enquanto o inode antigo ainda aponta para ele no disco;
- o journal (1 MiB) é reservado no fim do volume na primeira montagem e anotado no superbloco; um kernel antigo vê só
  1 MiB a menos; `fer.disk.journal=0` volta ao comportamento da C22.7;
- antes de desligar/reiniciar, o flush que a interface já pedia (`SYS_BLK_IO`) grava a transação primeiro.

Prova de consistência (`c228_nextfs_com_journal_aguenta_queda_em_qualquer_ponto`): uma sequência com arquivo de
600 KB, apagar, gravar 900 KB reaproveitando os blocos e 6 versões de um `.cfg`, cortada em **cada** FLUSH, com nada,
com tudo e com metade (duas metades) das gravações pendentes: monta sempre, e nenhum arquivo mostra lixo. Essa prova
achou um erro real durante o trabalho (o cabeçalho do journal sendo apagado antes de os lugares de verdade estarem no
disco), corrigido. No disco instalado do `make test-install` o journal é criado no 1º boot e reutilizado nos seguintes.

Números do teste host: 50 mudanças de metadado com barreiras = **3 FLUSH CACHE** (antes ~100).

Achado no QEMU durante o trabalho: a gravação periódica da transação rodava no trabalhador de E/S de qualquer
processador. Num processador auxiliar ocioso (sem relógio armado), a espera pela interrupção do disco podia dormir
sem acordar — a interrupção chega no processador 0 — e prendia o trabalhador: a interface parava esperando um arquivo
(2 travadas em 4 rodadas do `test-install`/`test-persist`). Agora a gravação periódica só roda no processador 0;
4 rodadas seguidas sem travar depois disso.

## 3. Navegador em sandbox

O navegador em processo próprio tinha `CAP_FS`: alcançava qualquer arquivo, inclusive `/config/wifi.cfg` com a senha
do Wi-Fi. Capability nova `CAP_SANDBOX`: sem `CAP_FS`, os caminhos só valem dentro de `/cache/` (sem `.`/`..`), e os
objetos do Kernel Kit (portas, semáforos, áreas) só os do próprio processo — não acha nem escreve na porta de outro
(`gui-acorda`, App Server), não clona área de outro. A máscara de envio (só interface e `net-svc`) já existia. As
opções do navegador e o console do JS vão por `/cache`; o pânico também, e a interface traz para `/downloads` quando
o processo cai. O navegador agora roda só com IPC + superfície + sandbox. Testes no kernel: caminhos dentro/fora de
`/cache` e tentativas de sair (`/cache/../config`, `//`, `.`), e o filtro do Kit.

## 4. IOMMU (VT-d): um domínio de DMA por dispositivo

Antes o kernel só lia a DMAR. Agora, com `fer.iommu=1`:
- a tradução liga nas unidades que cobrem os dispositivos dos drivers (a do vídeo fica como está);
- todo dispositivo PCI começa em passagem direta; quando um driver em Ring 3 liga o bus-master, o dispositivo dele
  ganha um domínio que mapeia **só** as páginas de `dma_alloc` daquele driver (mesmo endereço: os drivers não mudam);
- driver que acaba: o domínio fica vazio (DMA bloqueado) antes de os frames voltarem ao kernel; o próximo driver ganha
  só as páginas dele. Falhas de DMA aparecem no serial (`[IOMMU] DMA BLOQUEADO`).
- Achado no caminho: quando o kernel encerrava o driver de disco (`drv_kill`) ele devolvia os frames **sem desligar o
  bus-master** do controlador. Corrigido (vale também sem IOMMU).

`make test-iommu-isolamento` (q35 + intel-iommu + NVMe + xHCI): tradução ligada, NVMe com domínio de 22 páginas (as do
disk-svc), xHCI com 256 (as do usb-svc), o NVMe identifica e lê, o teclado USB é achado pelo xHCI, nenhum DMA
bloqueado, 76/76 autotestes. **Fica desligado por padrão** até um boot no Surface Go: um erro aqui deixa o NVMe sem DMA
(sem disco). Para testar no aparelho: acrescentar `fer.iommu=1` à linha do kernel no GRUB (tecla `e`).

## 5. Composição no display-svc como caminho padrão

O display-svc (App Server) agora é um módulo de boot (`display`) que a interface inicia sozinha; ele fica dono da tela.
Para não custar nada no uso normal:
- **sem janela de aplicativo** ele marca o mapa compartilhado como **modo direto**: a interface escreve direto na
  tela (como antes, zero cópia extra) e o servidor não compõe nada — dorme até chegar um pedido (antes acordava a
  cada 8 ms);
- **com janela** ele volta a compor; a interface passa para a camada e manda **dano por retângulo**: o apresentador
  compara cada linha mudada com o que a camada já tem e escreve (e avisa) só o trecho diferente. No QEMU, com uma
  janela aberta, o dano médio foi de ~7 400 px por quadro numa tela de 786 432 px (antes eram linhas inteiras);
- ao abrir a janela o servidor espera a interface refazer a camada (até 300 ms) antes de compor; ao fechar, volta ao
  modo direto e a interface repinta a tela inteira.
`dono=gui` em `/config/tela.cfg` continua desligando o compositor. `make test-compositor` confere o ciclo inteiro.

## 6. Carregador UEFI próprio (sem GRUB no disco instalado)

`boot/uefi-loader` (32 KB, Rust sem dependências) vira o `\EFI\BOOT\BOOTX64.EFI` do disco instalado; o GRUB vai
para `\feros\<slot>\grubx64.efi`, de reserva. O carregador:
- lê o `grubenv` e escolhe o slot com as mesmas regras do `grub.cfg` (versão nova tenta uma vez; teste não confirmado
  vai para a quarentena);
- carrega o kernel e os módulos do `boot.cfg` do slot; o kernel (90 MiB a partir de 1 MiB, quase tudo BSS) é montado
  numa área temporária e copiado para o lugar por um trampolim depois de sair dos serviços de boot (a UEFI ainda usa
  parte dessa faixa até lá);
- escolhe o modo de vídeo da GOP antes do kernel (1800x1200 no Surface Go, se o firmware oferecer; senão o atual) e
  entrega o framebuffer, a RSDP da ACPI e o mapa de memória da UEFI;
- entra no kernel por uma entrada nova de 64 bits (`_start64`, anunciada pela marca `FER64ENT`), sem passar pelo modo
  de 32 bits do Multiboot2.

Segurança: qualquer falha antes de sair dos serviços de boot (arquivo faltando, kernel antigo sem a entrada de 64
bits, faixa de memória ocupada pelo firmware) passa ao GRUB. O carregador conta os próprios boots
(`fer_uefi_fail`; o FerOS apaga ao confirmar o boot): no 2º seguido sem confirmação, passa ao GRUB sozinho. Uma tecla
apertada no começo também abre o GRUB (com o menu de diagnóstico). A mídia (ISO/pendrive) continua subindo pelo GRUB.
`make test-uefi-loader` (OVMF) confere: subida direta sem GRUB, framebuffer, mapa EFI aceito, interface no ar e boot
confirmado; e as duas voltas ao GRUB (kernel do slot ausente; duas falhas seguidas).

## 7. eMMC em vários blocos por comando

O SDHCI agora leva o lote inteiro em CMD18/CMD25 com contagem de blocos e CMD12 automático (antes um setor por
comando). Se o controlador ou o cartão recusar, o driver volta para um bloco por comando e não tenta de novo.

## 8. Atualização pela rede: conexão cortada no meio (relato do `make atualizacao`)

Sintoma no PC: o servidor imprimia `ConnectionResetError` (o aparelho fechou a conexão no meio de um bloco) e, na
tentativa seguinte, o aparelho recomeçava do bloco 1.

Causas e correções:
- **Repositório incompleto (404 no meio da atualização).** `feros_update.py repo()` não publicava os blocos do
  arquivo de boot (o manifesto diz `BOOTX64.EFI`, o arquivo de origem é `efiboot.img`), e o `grubx64.efi` (slot,
  novo na C22.8) faltava na lista do `build-update.sh`. Agora os dois entram, e o `repo()` **recusa publicar** se
  algum pedaço do manifesto ficar sem bloco ("Repositorio NAO publicado").
- **Um bloco que falhava derrubava a atualização inteira.** O instalador (`NetState::get`) tenta de novo o mesmo
  bloco depois de 2, 5, 15, 30 e 60 s; só desiste depois de 6 falhas. O manifesto não tenta de novo ali: quem
  procura passa para o próximo servidor da lista.
- **Recomeçava do zero.** `Updater` não apaga mais os arquivos do slot que continuam no manifesto novo e confere o
  SHA-256 de cada pedaço já gravado: o que bate é aproveitado ("N pedaço(s) aproveitados de uma tentativa
  anterior"); o que não bate é baixado de novo.
- **Resposta cortada era aceita como completa** (achado pelo teste no QEMU com o servidor cortando o 1º bloco): quando a
  conexão fechava antes do `Content-Length`, o net-svc entregava os 256 KiB recebidos sem erro, e o pedaço curto
  derrubava a atualização na verificação ("cópia não confere: tamanho 262144"). Agora o net-svc marca a resposta como
  incompleta (`E_TRUNCATED`; o navegador mostra o que chegou como página cortada), o instalador trata isso como erro,
  e o `NetFetch` confere tamanho e SHA-256 de cada bloco antes de aceitar: bloco curto ou errado é pedido de novo.
- **Sem registro no aparelho.** Cada linha do instalador vai para `/downloads/atualizacao.txt` (com o tempo desde o
  boot; guarda os últimos 64–128 KiB). É ali que fica o motivo de um corte.
- **Servidor do PC** (`tools/update/serve.py`, usado por `serve.sh`/`make atualizacao`): uma linha por bloco com
  tamanho e velocidade; um corte vira uma linha "CORTADO ... o aparelho tenta de novo esse bloco sozinho", sem
  traceback. `--cortar 3,9` corta de propósito esses pedidos (testes).

Testes: `c228_atualizacao_interrompida_continua_de_onde_parou` (fer-install),
`c228_bloco_cortado_ou_com_erro_e_pedido_de_novo_e_a_atualizacao_termina` (shell: bloco curto, cortado e tempo esgotado
no mesmo bloco; 4ª tentativa vem certa) e, no QEMU,
`FER_CORTAR=1 test-install.py --update` (o servidor corta o primeiro bloco; o aparelho tenta de novo e termina).

## Defeitos achados e corrigidos nesta etapa

Na primeira entrega da C22.8 o navegador **não abria**: a capability de sandbox não estava na máscara de capabilities
conhecidas do kernel (o `spawn` devolvia EINVAL) e a interface não recebia o bit para delegar (EPERM). Corrigido
(máscara, Root Manager e teste no kernel); o `make test-gui` pegou.

**Espera pela interrupção do disco num processador auxiliar.** A mesma causa da travada do journal (seção 2) aparecia
na varredura de discos do Instalador: qualquer espera do disco IDE/ATA que caísse num processador auxiliar ocioso
podia dormir sem acordar. Agora, fora do processador 0, a espera gira em vez de dormir (é de milissegundos).

**display-svc sem a tela.** Quando a interface não entregava a tela (tela girada ou com escala), o display-svc tentava
virar janela a cada volta do laço, enchendo o serial e gastando processador. Agora tenta uma vez e fica quieto
(acorda a cada 250 ms) até a interface entregar a tela. `fer.compositor=0` na linha do kernel desliga o compositor.

**Teste do som na auto-recuperação.** A segunda medida de 4 s podia começar antes da queda de teste e acabar logo
depois da volta do serviço (dependia do relógio da máquina; com o compositor no boot passou a falhar). Agora ela só
começa depois que o serviço recriado está pronto.

## Testes

- Host: `make test` (kernel 435, bibliotecas e modelos), `make contracts`, testes do carregador UEFI (6).
- QEMU, com a versão final: `test-gui`, `test-compositor`, `test-install` (o disco instalado sobe pelo carregador
  UEFI do FerOS, inclusive no teste de volta ao slot anterior), `test-uefi-loader`, `test-persist`,
  `test-install-nvme`, `test-persist-nvme`, `test-install-sd` (eMMC/SD em vários blocos), `test-toque`,
  `test-video-disco`, `test-iommu-isolamento`, `test-disk-batch`, `test-selfheal`, `test-qemu`: todos TUDO OK.
  Detalhes em `evidencias/C22.8/regressoes.txt`.
- Surface Go: **não testado aqui**. O que mais pede o aparelho: o carregador UEFI (firmware de verdade, modo
  1800x1200 da GOP), o compositor com o painel nativo, o eMMC em vários blocos (cai sozinho para um bloco se recusar)
  e o IOMMU (`fer.iommu=1`). Se o carregador falhar, o GRUB entra sozinho no 2º boot (ou segurando uma tecla).
