# FerOS C22.3 — resolução nativa e qualidade Alta por padrão; o Monitor mede o trabalho, não o sono

Pedido: qualidade Alta e resolução nativa da tela por padrão; "desempenho por quadro" (15,8 ms) e "espera (sleep)"
(4,9 → 6,7 ms) no mínimo possível.

## Padrões da tela

- **Resolução: nativa.** "Automática" agora é a resolução da própria tela (no Surface Go, 1800 × 1200). Antes era
  ~1 megapixel, escalonado até a tela a cada quadro (escala por software, quadro inteiro, com a interpolação da
  qualidade). Na nativa o desenho sai 1:1 e a cópia para a tela leva só as linhas que mudaram. Só se não couber na
  memória volta para ~1 Mpx.
- **Qualidade: Alta.**
- Escolhas gravadas antes (sem a marca `v=3` em `/downloads/display.cfg`) são deixadas para trás uma vez; o que
  você escolher daqui em diante é respeitado.

## "15,8 ms por volta" e "Espera"

O número grande do Monitor ("ms por volta") **somava o sono**: com a interface parada ela dorme até o próximo evento
(16 ms com toque presente), e o Monitor mostrava isso como se fosse o tempo de trabalho. Agora o cartão mostra **ms
de trabalho por volta** (sem o sono): no QEMU, 3–6 ms. A "Espera (sleep)" virou **Descanso (processador livre)**: é o
tempo em que o processador fica parado (frio); quanto mais, melhor quando não há nada para fazer.

O que importa para ficar "perfeito" é a interface responder na hora, e isso agora não depende do sono:
- (tentado e retirado) acordar a interface por uma porta a cada relatório do toque: dormir numa porta com prazo
  fazia a interface às vezes dormir além do prazo e perder teclado e mouse no teste do Instalador; o sono simples
  de antes ficou (com o dedo na tela a interface não dorme);
- **o toque e o som trabalham num processador só deles**: com 2 ou mais processadores, o `input-svc` e o
  `audio-svc` (que rodam em prioridade de tempo real) ficam presos no último processador, então a leitura do painel
  (I2C, feita esperando o barramento) não se espalha por todos. A interface fica livre (prendê-la fora desse
  processador fez o teclado e o mouse se perderem com 4 processadores no QEMU; a causa ainda não foi isolada). O
  kernel ganhou a escolha de processadores por thread (`set_thread_affinity`, pela mesma chamada da prioridade) e
  `fer.afinidade=0` na linha do GRUB desliga tudo isso.
- **o kernel parou de escrever no serial a cada "ainda vive?"**: as vigias dos drivers perguntavam a cada quadro
  se o serviço ainda vivia, e o kernel escrevia uma linha no serial a cada pergunta (11 mil linhas num teste de
  2 minutos; cada linha a 115200 baud segura o kernel uns 5 ms). Agora essas perguntas não vão para o serial e as
  vigias perguntam no máximo a cada 100 ms. O sono com prazo da interface também deixou de aparecer como "[LAT]".

## Medida (QEMU, `make test-toque`, 2 processadores)

| | maior intervalo entre movimentos num arrasto (mediana) | trabalho por volta (máx) |
|---|---|---|
| C22.2 | 28–30 ms | — (o Monitor somava o sono) |
| C22.3 | 19–20 ms | 6–8 ms |

Com 4 processadores não deu para medir direito aqui: o computador do teste tem só 2 núcleos, e 4 processadores
emulados disputam esses 2. O Surface Go tem 4 de verdade. Nada disto rodou no Surface Go.
