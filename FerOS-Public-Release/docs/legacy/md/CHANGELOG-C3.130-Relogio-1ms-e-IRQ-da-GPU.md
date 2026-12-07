# C3.130 — Relógio de 1 ms, despertar na hora certa e a GPU avisando por interrupção

## O que o Monitor do Surface mostrou (vídeo 1080p)

- Cada volta da GUI durava 31 a 47 ms, com picos de 140 a 160 ms: 21 a 32 quadros por segundo, com engasgos.
- **"Espera (sleep)" levava 16 ms.** Com o vídeo tocando, a GUI pedia `sleep_ms(1)`, mas o relógio do kernel era de
  100 Hz: só se acordava no tique de 10 ms. Na prática, 10 a 20 ms.
- **"Vídeo" levava ~1 ms.** A decodificação está no media-svc, que esperava a GPU girando `sleep_ms(0)` (cada volta
  passava pelo escalonador com a trava global) ou dormindo `sleep_ms(1)`, que também virava 10 a 20 ms.

## 1. Relógio de 1 ms

- **Kernel:** `TIMER_HZ` passou de 100 para **1000**. Agora:
  - `sleep_ms(n)` dorme n a n+1 ms;
  - `time_ms()` tem resolução de 1 ms, e o relógio do vídeo não anda mais em degraus de 10 ms;
  - o quantum continua de 20 ms (agora 20 tiques);
  - o watchdog continua em segundos (as constantes vêm de `TIMER_HZ`).
- **Timer da APIC dos APs:** calibrado contra ~30 ms de tiques, com divisor 1, para ter mais resolução.
- **Quanto a GUI dorme** (`fer-gui/src/main.rs`):
  - vídeo tocando: 3 ms, então o quadro da hora sai no máximo 3 ms atrasado;
  - parada com toque ativo: 8 ms, umas 100 leituras por segundo. Com 1 ms, a leitura I2C de ~1,7 ms comeria o
    processador;
  - o resto continua igual.

## 2. Acordar na hora certa, sem os ociosos martelarem a trava

Com o relógio a 1000 Hz, se os processadores ociosos consultassem a tabela de processos a cada tique, seriam 1000
disputas da trava global por segundo por processador. Por isso:

- **O tique do PIT compara o relógio com o primeiro dorminhoco** (`NEXT_WAKE_MS`, publicado sem trava a cada decisão
  do escalonador). Quando ele vence, o tique acorda **um** processador ocioso, ou o próprio BSP se ele estiver no
  `hlt`, com precisão de 1 ms.
- **O ocioso só pega a trava se for acordado de propósito:** mensagem, processo pronto, dorminhoco vencido,
  interrupção de dispositivo ou fim do grupo. O BSP ainda confere a cada 10 ms (drena o 8042).
- **Os APs desligam o timer da APIC enquanto estão ociosos** e religam ao rodar um processo, para o quantum e o
  watchdog.
- **Fim do grupo:** o BSP fica sabendo na hora.

## 4. A GPU avisa por interrupção (MSI)

- **`sleep_ms(0)` rápido:** sem ninguém esperando a vez, volta na hora, sem sair para o escalonador. Ceder a vez
  continua contando como ceder para o watchdog.
- **MSI no kernel** (`kernel/src/msi.rs`, puro e testado):
  - acha a capability, monta a mensagem para a APIC local, desliga o INTx;
  - vetor `0xE0` com stub próprio;
  - o tratador só mexe em atômicos, faz EOI e acorda quem espera;
  - a APIC local agora liga sempre, mesmo com `fer.smp=0`.
- **Syscalls novas:**
  - `irq_attach(bdf)` (52): liga a MSI. Só placa de vídeo Intel (classe 03) da lista, com CAP_PCI + CAP_DMA, um dono
    por vez, e só com bus-master ligado: a mensagem é uma escrita do dispositivo na memória. No QEMU, a MSI só passou
    depois de ligar o bus-master do `edu`.
  - `irq_wait(ms)` (53): dorme de verdade até a interrupção (devolve 1) ou até o prazo (devolve 0), com teto de 1 s.
  - Quando o dono morre, a MSI é desligada.
- **FerMedia (GPU):**
  - depois de cada cerca do anel, `MI_USER_INTERRUPT`;
  - `user_irq_enable` / `user_irq_ack` / `user_irq_disable` nos registradores do GT (banco GT1, VCS1, chave geral),
    como o i915 faz;
  - `Vcs::wait` dorme na interrupção (no máximo 2 ms) em vez de girar.
- **media-svc:**
  - liga a MSI ao ligar o VDBox e reconhece a interrupção ao acordar;
  - com imagens na GPU e nada a fazer, dorme até ela avisar;
  - na serial: `espera da GPU: interrupcao (MSI)` ou `consulta`.
- **Proteções:**
  - se a interrupção não vier, o prazo de 2 ms segura (fica como uma consulta a cada 2 ms);
  - se ela "chegar" sem parar (algo pendente que ninguém reconhece), o media-svc a desliga sozinho e volta a consultar
    a cerca a cada 1 ms;
  - `irq=0` em `/downloads/fermedia.txt` desliga a interrupção.

## Testes

- **Kernel no host:** 252 de 252. Inclui MSI de 32 e de 64 bits, lista circular e alvos inválidos, `next_wake`,
  `all_finished`, `wake_now`, o quantum de 20 tiques e as syscalls de IRQ (capabilities, lista e prazo).
- **FerMedia:** teste novo no VDBox simulado. Cada imagem pede a interrupção; mascarada, nada fica pendente; ligada, o
  IIR do GT1 acende; o ack apaga e religa a chave geral; desligada, fica apagada.
- **Userland:** 870 passam; as mesmas 4 falhas antigas de sempre.
- **QEMU** (kernel e userland compilados de verdade):
  - `make test-qemu`: os 4 boots passam. O boot4 (4 processadores e o dispositivo `edu`) confere o PIT a 1000 Hz e a
    MSI de ponta a ponta: `[MSI] autoteste (QEMU edu): interrupcao recebida em 1 ms: OK`.
  - **UEFI com 1 e com 4 processadores:** 68 de 68 autotestes; a MSI também funciona com 1 processador.
  - `test-gui.py` com 4 processadores: as mesmas 7 falhas antigas do ambiente, sem pânico.
- **Contratos:** `scripts/test-c3130-relogio-irq.py` (30 contratos, ligado ao `make test-c3-contracts`) e todos os
  anteriores. O `test-c3123` foi atualizado: o quantum continua 20 ms, agora em 20 tiques.

## O que não deu para testar aqui

**A interrupção da GPU de verdade.** O QEMU não tem a HD 615. O caminho do kernel (MSI → APIC → vetor → EOI) foi
provado com o `edu`. O lado da GPU (registradores do GT, `MI_USER_INTERRUPT`) foi provado no VDBox simulado e segue o
que o i915 faz no Gen9. Se no Surface ela não chegar, o media-svc continua funcionando com consulta a cada 2 ms (ou
1 ms com `irq=0`), já bem melhor que antes.

## O que conferir no Surface Go

1. **Monitor com vídeo 1080p:** "Espera" deve cair de ~16 ms para ~3 ms, e a volta deve ficar abaixo de 33 ms.
2. **Serial:**
   - `[TIMER] ... PIT a 1000 Hz`;
   - `[MSI] 00:02.0 -> vetor 0xe0 na CPU 0 para 'media-svc' ...`;
   - `[fermedia] VDBox ligado ... espera da GPU: interrupcao (MSI)`;
   - de tempos em tempos, `[fermedia] espera da GPU: N acordadas pela interrupcao, M pelo prazo de 2 ms`. Se M for
     muito maior que N, a interrupção não está chegando: me mande essa linha.
3. **Se algo ficar pior:** `irq=0` em `/downloads/fermedia.txt` desliga só a interrupção da GPU.

## Ainda falta

- **Prioridade para a GUI** (item 3 da análise): ela ainda espera atrás do quantum de 20 ms de quem está rodando
  quando todos os processadores estão ocupados.
- **Syscalls sem a trava global** (item 5).
