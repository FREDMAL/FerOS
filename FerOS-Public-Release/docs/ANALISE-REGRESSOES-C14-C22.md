# Por que, depois da estrutura própria (C14), apareceram problemas que antes não havia

Pedido: analisar por que, desde a mudança para a árvore/estrutura própria, o sistema passou a ter problemas que antes
não tinha (toque travando, aquecimento, configurações e papel de parede zerando, vídeo demorando, Wi-Fi desligado a
cada boot).

## Resposta curta

A mudança de árvore em si (C14) **não** é a causa: ela moveu o código de lugar com as mesmas funções, e os contratos
e testes da C3.201 continuaram passando (inclusive ela corrigiu falhas antigas na C15). Os problemas vieram de duas
mudanças grandes **no jeito de o sistema rodar**, feitas depois, em cima de código escrito para o jeito antigo:

1. **O FerOS passou a rodar instalado no disco interno do Surface (C17 instalador, C19 driver NVMe/eMMC).** Até a
   C18, no Surface, a raiz do sistema era SEMPRE a memória (não havia driver do disco interno). Muito código foi
   escrito sabendo disso: ler um arquivo era copiar de RAM para RAM (instantâneo) e nada precisava ser gravado, porque
   nada sobreviveria ao reinício de qualquer jeito. Instalado, esse mesmo código passou a ler do eMMC/SSD por um driver
   em processo separado — e o que nunca tinha sido gravado continuou sem ser gravado.
2. **Os drivers saíram de dentro da interface para processos próprios (C21–C22: toque, som, USB, ACPI).** Isso deixa o
   sistema mais robusto (um driver que trava é recriado sem derrubar a tela), mas trocou chamadas de função diretas por
   mensagens entre processos, e criou processos novos que acordam sozinhos. Cada lugar onde esse caminho novo era mais
   lento ou acordava demais apareceu como um problema.

Além disso, **tudo é testado no QEMU, que não tem o painel de toque, o chip Wi-Fi, a GPU nem o eMMC do Surface**.
Problemas que só aparecem com o hardware de verdade passaram pelos testes e chegaram até você.

## Problema por problema

| O que você notou | Causa de verdade | Veio de | Situação |
|---|---|---|---|
| Configurações e papel de parede zeravam ao reiniciar | A foto do papel de parede nunca era gravada (o código dizia "não é salva: o disco do sistema é RAM"); brilho e volume nunca eram gravados; o disco não era descarregado antes de desligar | Código da era "raiz na memória", exposto pela instalação (C17/C19) | Corrigido na C22.4 |
| Wi-Fi começava desligado e esquecia a rede | A rede escolhida ficava "só na memória" do `net-svc` desde a C3.105, e ligado/desligado não era gravado em lugar nenhum. Nunca persistiu — sem disco, não havia como | Mesmo motivo | Corrigido agora (C22.6) |
| Vídeo demorava para começar | Abrir um vídeo lia o arquivo inteiro para a RAM antes do primeiro quadro (de quando "ler" era RAM→RAM); o som lia de novo; a biblioteca lia cada vídeo inteiro duas vezes | Código da era "raiz na memória" + disco instalado | Corrigido na C22.5 |
| Toque travando / arrasto preso para desbloquear | O toque saiu da interface para o `input-svc` (C22): relatórios iam um por mensagem e a interface lia um por volta; o "soltou" era decidido longe do painel; o serviço tinha prioridade menor que a interface; a interface gravava log no disco no meio do arrasto | Drivers em processo próprio (C22) | Corrigido na C22.1 e C22.2 |
| Tablet esquentando | Processos novos da C22 acordando à toa (`input-svc` a cada 2 ms lendo o sensor 500×/s, `usb-svc`, `audio-svc`, `acpi-svc`) | Drivers em processo próprio (C22) | Corrigido na C22.1 |
| Tela muda por segundos quando o toque cai (e teclado perdido no teste) | A interface esperava parada a procura do painel pelo `input-svc` (até 15 s; 5,5–7,5 s sem painel) | Drivers em processo próprio (C22) | Corrigido na C22.6 |
| "ms por quadro" e "espera" subiram | O número do Monitor passou a somar o sono da interface; não era trabalho a mais | Medida enganosa | Corrigido na C22.3 |

## O que muda daqui para a frente

- **Tudo o que a pessoa escolhe é gravado**, com cópia de segurança (C22.4) — agora inclusive o Wi-Fi.
- **Nada lê arquivo inteiro do disco no caminho da tela** (C22.5): só aos pedaços, como o pendrive.
- **Processo novo só dorme ou espera evento** — o teste `make test-gui` conta quantas vezes cada processo acorda.
- **Teste novo para cada uma dessas regressões**: `make test-persist` (configurações em 3 boots), `make test-toque`,
  `make test-video-disco` e os testes de unidade do Wi-Fi guardado (`wifi_auto`, com o mesmo caminho de estados).
- **O que o QEMU não cobre continua dependendo do seu teste no Surface**: toque I2C, Wi-Fi QCA6174, GPU, eMMC,
  bateria. Para o Wi-Fi não há como testar aqui: o simulador do chip só roda nos testes de unidade do host.

## Achado durante esta análise (corrigido na C22.6)

O "teclado que às vezes não chega" do teste do Instalador (C22.3–C22.5) tinha a mesma raiz: quando o toque some, a
interface procura o painel de novo pelo `input-svc` — e **esperava a resposta parada**, até 15 s. Sem painel (QEMU), cada
tentativa deixava a interface muda por até 5,5–7,5 s, e o que se digitava nesse meio se perdia. No Surface isso
acontece toda vez que o toque cai e o sistema tenta recuperá-lo: a tela congela durante cada tentativa. Agora a procura
vai sem parar a interface (o pedido sai, a resposta é pega quando vier). Medido: o teste que falhava 2 em 5 (C22.3) e 4
em 9 (C22.5) passou 8 em 8. Ainda há picos de ~0,6 s na resposta da tela durante uma procura (o serviço segura a trava
do kernel lendo o PCI); é menos, mas não zero.
