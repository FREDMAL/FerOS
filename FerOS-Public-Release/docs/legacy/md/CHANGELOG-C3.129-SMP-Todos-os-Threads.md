# C3.129 — O kernel nos 4 threads (SMP)

## O problema

Até a C3.128, só o processador de boot (BSP) trabalhava. Os outros três threads do Pentium 4415Y (2 núcleos com
Hyper-Threading) ficavam parados desde o firmware. A GUI, a rede (TLS) e a FerMedia revezavam um único thread, mesmo
quando cada um tinha trabalho para fazer ao mesmo tempo.

## O desenho

É o caminho que o Linux 2.0 e o FreeBSD 5 usaram para sair do single-core: uma **trava global do kernel**.

- **Código do kernel roda com a trava; Ring 3 roda sem ela.** Os processos rodam **em paralelo** nos 4 threads, por
  exemplo:
  - a GUI desenhando;
  - o net-svc fazendo TLS;
  - a FerMedia decodificando;
  - o Root Manager respondendo.

  Dentro do kernel continua valendo a lógica de um processador só, então nenhuma tabela global ganhou corrida nova.
- **Um processo nunca roda em dois processadores ao mesmo tempo.** O escalonador marca quem está rodando
  (`Sched::start`/`stop`). Se ninguém está pronto mas alguém roda em outro processador, o resultado é espera, não
  deadlock.
- **Cada processador tem o seu estado:**
  - pilha, GDT, TSS e IST1 (com página de guarda);
  - bloco `PerCpu` apontado por `GS`;
  - timer, quantum e prazo do watchdog.

  O stub de SYSCALL acha a pilha do kernel por `%gs` com `SWAPGS`. Antes ele usava variáveis globais.

## O que foi feito

### Descoberta e partida dos processadores (`smp.rs`, `smp_hw.rs`, `ap_boot.S`)

- **MADT** (tabela "APIC" do ACPI):
  - só processadores habilitados, sem repetição, até 8;
  - entradas xAPIC e x2APIC, e o endereço de 64 bits da APIC;
  - soma de verificação conferida.
- **APIC local:** fica no modo que o firmware deixou, xAPIC (MMIO, mapeado sem cache) ou x2APIC (MSR). Se estava
  desligada, o kernel a liga em "virtual wire": o PIT continua chegando pelo PIC no BSP.
- **Calibração:** o timer da APIC e o TSC são medidos contra 3 ticks do PIT (30 ms).
- **Trampolim:**
  - uma página de RAM livre abaixo de 1 MiB, fora da MBI, dos módulos e do EFI Runtime (normalmente `0x8000`);
  - o caminho é modo real → protegido → longo, com o mapa provisório do `boot.S`;
  - depois, o CR3 definitivo do kernel e `ap_rust_main`.
- **INIT-SIPI-SIPI:** os APs ligam um de cada vez. Um AP que não responde interrompe a partida, porque um AP atrasado
  acordaria com a pilha do seguinte. Ele é devolvido ao INIT e o kernel continua com os que já ligaram.
- **O que cada AP copia ou configura:**
  - CR0, CR4, EFER e PAT copiados do BSP: mesmas proteções (NX, SMEP), SSE e write-combining;
  - SYSCALL configurado;
  - timer da APIC a 100 Hz.

### Trava global e escalonador em todos os processadores (`kernel.rs`, `arch.rs`, `trap.S`, `sched.rs`)

- **A trava (`BigLock`):** é recursiva e tem fila por senha (ticket), para nenhum processador esperar para sempre. O
  teste no host põe 4 threads de verdade a 80 mil incrementos.
- **Onde a trava é pega:**
  - o BSP a pega no boot;
  - a syscall pega na entrada e solta na volta ao Ring 3;
  - uma falta vinda do Ring 3 pega antes de matar o processo.
- **O timer só preempta ou mata se conseguir a trava na hora** (`try_acquire`). Senão, fica para o próximo tick, em
  vez de girar com as interrupções desligadas.
- **O driver de disco roda em Ring 3 com a trava.** Ele está dentro de uma syscall de arquivo, com o VFS no meio do
  caminho. Na volta, a profundidade da trava é acertada.
- **O laço do escalonador virou `group_step`:** cada processador, com a trava, escolhe um processo pronto que ninguém
  está rodando, roda, volta e decide. O BSP e os APs rodam o mesmo código.
- **Ocioso:** o processador solta a trava e dorme no `hlt`. Quem cria trabalho que ninguém está fazendo (mensagem
  entregue, processo de volta à fila, filho novo, sono vencido) acorda **um** processador ocioso por IPI. Acordar
  todos a cada troca fazia os processadores disputarem a trava à toa: no QEMU, um boot com 4 processadores caiu de mais
  de 200 s para 18 s depois dessa mudança.
- **Morte adiada:** quando o pai morre (ou o grupo entra em livelock) e o filho está rodando em OUTRO processador, o
  filho é marcado (`KILL_REQ`). O processador dono o encerra no próximo tick ou na próxima syscall.
- **Watchdog:** o tempo esperando a trava (por exemplo, enquanto outro processador fala com o disco) não conta como CPU
  do processo.
- **Pânico:** um processador em pânico para os outros (IPI "pare").
- **Console:** a saída de cada processo sai na serial em linhas inteiras. Com dois processos escrevendo ao mesmo
  tempo, os pedaços de linhas se misturavam.

### Diagnóstico e saída de emergência

- **Serial no boot:**
  ```
  [SMP] MADT: 4 processador(es) habilitado(s) [0, 2, 1, 3], ...   (os IDs variam com o firmware)
  [SMP] APIC local em modo xAPIC (BSP id 0); timer: ... por 10 ms; TSC: ... kHz
  [SMP] 4 de 4 processador(es) trabalhando (trampolim em 0x8000)
  [SMP] CPU 1 (APIC id 2) trabalhando
  ...
  ```
- **Entradas de processo:** cada uma mostra o processador, por exemplo `entrando Ring 3: pid 15 'shell' (CPU 2)`.
- **No fim de cada grupo:** entradas em Ring 3 por processador, esperas pela trava, acordes e preempções.
- **`fer.smp=0`** volta ao processador de boot sozinho, como até a C3.128. `fer.smp=2` limita a 2 processadores.
- **Nova entrada no GRUB:** "interface gráfica com 1 processador (diagnóstico, fer.smp=0)".

## Testes

- **Kernel no host:** 248 de 248. Inclui MADT do Surface Go (4 threads e slots vazios), x2APIC, override, soma errada,
  teto, página do trampolim, calibração do timer, a trava com 4 threads, recursão e `restore`, e o escalonador com
  "rodando".
- **Desta vez o kernel bare-metal e o userland inteiro foram compilados e bootados no QEMU.** Antes este ambiente não
  conseguia; agora tem o código-fonte da biblioteca do Rust 1.97, QEMU, GRUB e OVMF.
  - `make test-qemu`: 4 boots OK. O boot novo, **boot4**, usa 4 processadores: os 4 ligam, processos rodam nos APs e
    passam 71 de 71 autotestes, com persistência do disco entre os boots.
  - **UEFI (OVMF) com 6 GiB e 4 processadores:** pool de 6.023 MiB (o C3.128 conferido de verdade) e 68 de 68
    autotestes, com processos espalhados nos 4 processadores.
  - **UEFI com 3 processadores:** número ímpar, para conferir a contagem; passou também.
  - **`test-gui.py`** com 1 e com 4 processadores: as mesmas 7 falhas que o kernel da C3.127 tem neste ambiente
    (expectativas antigas do teste, como caps 0x1bf e cartões de rede), sem pânico.
  - **`test-net.py`:** com 1, 2 e 4 processadores, exatamente as mesmas 24 falhas: os pedidos HTTP ao servidor local
    não saem neste ambiente, igual com 1 processador. O primeiro quadro da GUI e o resto passam igual.
- **Contratos:** `scripts/test-c3129-smp.py` (36 contratos, ligado ao `make test-c3-contracts`) e todos os anteriores
  passam. O `test-c3123` foi atualizado: `ticks()` e `g.entries` são os mesmos contratos no código novo.

## O que conferir no Surface Go

1. A serial deve mostrar `[SMP] 4 de 4 processador(es) trabalhando` e três linhas `CPU n (APIC id m) trabalhando`.
2. No fim dos autotestes, a linha `[SMP] ate aqui: entradas em Ring 3 por processador [...]` deve ter números nos 4.
3. Se travar no boot depois de `[SMP] APIC local ...`, ou algo ficar estranho só com SMP, use a entrada do GRUB
   **"com 1 processador (fer.smp=0)"** e mande a serial.

## Limites

- **A trava global serializa o kernel.** O ganho vem de processos rodando em paralelo em Ring 3, onde está o grosso do
  trabalho: desenho, TLS, decodificação, layout. Syscalls pesadas ainda esperam umas pelas outras, e disco também.
  Trocar a trava global por travas finas (VFS, IPC, memória) é o passo seguinte, se o perfil mostrar disputa
  (`esperas pela trava global` na serial).
- **Um processo continua tendo uma linha de execução só.** Para a GUI ou o navegador usarem mais de um processador
  sozinhos, o userland precisa de threads, ou de dividir o trabalho em processos, como já faz com rede e mídia.
- **O PIT só chega no BSP.** A IO-APIC não é usada, e interrupções de dispositivo continuam por polling, como antes.
- **O caminho x2APIC não foi exercitado no QEMU:** o OVMF deixa a APIC em xAPIC. Ele só é usado se o firmware já
  tiver ligado o x2APIC.
- **Neste ambiente o QEMU não mede o ganho de desempenho:** são 4 processadores simulados em 2 núcleos, com emulação
  por software. O ganho real só aparece no aparelho.
