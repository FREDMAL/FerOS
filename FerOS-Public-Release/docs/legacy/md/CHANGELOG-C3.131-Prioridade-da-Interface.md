# C3.131 — Prioridade para a interface e syscalls rápidas sem a trava global

Itens 3 e 5 da análise do Monitor (vídeo 1080p travando no Surface). A C3.130 fez os itens 1, 2 e 4.

## 3. A interface toma o processador na hora

**Antes:** o escalonador era um rodízio simples. Quando a GUI ficava pronta (acordou do sono, chegou um quadro ou uma
mensagem) e todos os processadores estavam ocupados com processos de fundo (media-svc, net-svc), ela esperava o
quantum de 20 ms de um deles acabar.

**Agora:**
- **Classe interativa:** quem desenha na tela (CAP_FB: a GUI e o Root Manager) é interativo.
- **"Passe" por evento:** o interativo ganha o passe quando volta por um evento (dormiu de verdade, esperou mensagem).
  Com o passe, ele **fura a fila**: é escolhido antes dos processos de fundo, sem mexer no rodízio entre eles.
- **Sem abuso:** o passe some se a GUI foi preemptada pelo quantum ou só cedeu a vez (`sleep_ms(0)`). Uma interface
  que gira sem dormir (animando) divide o processador como os outros e não deixa ninguém sem vez.
- **Abrir espaço** (`make_room_for_interactive`, só atômicos, chamável da IRQ). Quando a interface fica pronta:
  - se há processador ocioso, ele a pega;
  - senão, um processador rodando processo de fundo é preemptado **agora**: por IPI se for outro; pelo próprio tique
    se for o mesmo; ou na volta da syscall, se foi o processo de fundo que mandou a mensagem que a acordou (ele cede a
    vez com o valor de retorno guardado);
  - a interface nunca é alvo.
- **Quem dispara:**
  - o tique do PIT, quando a interface acorda (`NEXT_WAKE_IA_MS`, com precisão de 1 ms);
  - toda mensagem entregue;
  - toda decisão do escalonador.
- `fer.preempt=0` desliga a prioridade junto com a preempção.

## 5. Syscalls rápidas sem a trava global

A cada volta, a GUI faz várias syscalls que não mexem em nada compartilhado. Agora elas saem **antes** de pegar a
trava:
- `time_ms`: relógio atômico;
- `getpid`, `caps`: o próprio processo, que está rodando naquele processador;
- `recv` sem esperar com a fila vazia: o caso comum, porque a GUI esvazia a fila a cada volta e termina sempre numa
  leitura vazia. O IPC tem trava própria. O ponteiro é validado como no caminho completo, então o resultado é
  idêntico.

Qualquer outro caso vai pelo caminho completo:
- mensagem esperando;
- `recv` que bloqueia;
- driver de disco;
- pedido de morte pendente;
- RCX fora da janela do usuário.

## Diagnóstico

A cada 30 s, e no fim de cada grupo, a serial mostra:

```
[SMP] ate aqui: entradas em Ring 3 por processador [...]; esperas pela trava global N; acordes N; preempcoes N (pela interface N); syscalls sem trava N
```

"pela interface" conta as vezes em que a GUI tomou o processador de um processo de fundo.

## Testes

- **Kernel no host:** 253 de 253. Teste novo do escalonador:
  - mensagem para a GUI → ela passa na frente da mídia;
  - preemptada → divide como os outros;
  - dormiu → o relógio sabe quando ela acorda e ela passa na frente de novo.
- **Autoteste novo no boot** (roda no Surface também): uma "interface" (CAP_FB) dorme 5 ms vinte vezes enquanto um
  processo de fundo gira sem parar. Ela mede o pior sono:

  | QEMU, 1 processador | pior sono pedido de 5 ms |
  |---|---|
  | **com a prioridade** | **6 ms** (passa: limite 12 ms) |
  | prioridade desligada (teste A/B) | 21 ms: esperou o quantum do processo de fundo |

  Com 4 processadores também dá 6 ms.
- **`make test-qemu`:** os 4 boots passam (71 a 72 autotestes por boot, incluindo o novo).
- **`test-gui.py`** com 1 e com 4 processadores: as mesmas 7 falhas antigas do ambiente (iguais às do kernel da
  C3.127), sem pânico. Na sessão da GUI, **13 milhões de syscalls saíram sem a trava global**: são as `time_ms` e os
  `recv` vazios do laço da GUI, que antes disputavam a trava com todo mundo.
- **Contratos:** `scripts/test-c3131-prioridade.py` (21 contratos, ligado ao `make test-c3-contracts`) e todos os
  anteriores.

## O que conferir no Surface Go

1. **Monitor com vídeo 1080p:** além da "Espera" menor (C3.130), a "Atualização" não deve mais ter os saltos de ~20 ms
   (era a GUI esperando o quantum de outro processo).
2. **Serial:** a linha de 30 s com "pela interface" > 0 durante o vídeo e "syscalls sem trava" crescendo.
3. **Diagnóstico:** se algo piorar, a entrada do GRUB "sem preempção (fer.preempt=0)" desliga a prioridade junto.
