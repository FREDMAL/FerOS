# FerOS C22.2 — arrastar para desbloquear sem travar

Pedido: o toque ainda travava ao arrastar para desbloquear (antes de o toque sair da interface funcionava perfeito).

## O que estava errado (três coisas, medidas no QEMU com um painel sintético)

1. **O toque ficava atrás da interface na fila do processador.** O `input-svc` rodava na prioridade normal (10) e a
   interface na 15. Arrastando, a interface desenha sem parar e o serviço que lê o painel esperava a vez: os
   relatórios atrasavam. Agora o `input-svc` roda na 100 (como as threads de entrada do `input_server` do BeOS); ele
   dorme quase o tempo todo, então não tira tempo de ninguém.
2. **O "soltou por tempo" era decidido na interface.** O painel do Surface não manda "soltou": 120 ms sem relatório
   com o dedo na tela = soltou. Com a interface atrasada por qualquer motivo, ela achava que o dedo tinha sumido e
   soltava no meio do arrasto. Agora quem decide é o `input-svc`, ao lado do painel; a interface só tem uma rede de
   segurança de 600 ms (e só se não houver relatório esperando por ela).
3. **A interface gravava o registro do toque no disco NO MEIO do arrasto** (`/downloads/toque-eventos.txt`, a cada
   40 relatórios). No QEMU essa gravação parava o laço por 100–270 ms bem no arrasto. Agora o registro é gravado
   0,8 s depois de soltar, com o dedo fora da tela.

## Medida (`make test-toque`: gestos de meio segundo, 60 relatórios, metade sem "soltou")

| | maior intervalo entre movimentos entregues num arrasto (mediana) |
|---|---|
| C22.1, 2 processadores | 137 ms (a interface chegou a soltar o dedo no meio) |
| C22.2, 2 processadores | 28 ms |
| C22.1, 1 processador | 53 ms |
| C22.2, 1 processador | 14 ms |

Nada disto rodou no Surface Go. Se ainda travar, os arquivos `/downloads/toque-eventos.txt` (relatório por
relatório) e `/downloads/touch-diagnostico.txt` mostram onde.
