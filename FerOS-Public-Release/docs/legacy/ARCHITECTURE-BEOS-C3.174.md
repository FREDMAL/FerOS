# FerOS C3.174 — o motor do kernel no modelo BeOS (Kernel Kit + escalonador)

Base: C3.173. Esta etapa troca o "motor" do kernel: a política de escalonamento passa a seguir a escala de prioridades
do BeOS, com tempo real estrito, e os primitivos do Kernel Kit do BeOS (semáforos, portas, áreas) e o relógio de mídia
passam a existir de verdade, como syscalls, com a mesma semântica.

## Onde estávamos (C3.138–C3.173)

O kernel já tinha teams/threads (C3.139), filas por processador com roubo de trabalho e afinidade (C3.135/C3.140),
WaitQueues com despertar por evento (C3.142–C3.145) e preempção por quantum (C3.123). Mas:

* prioridades eram 4 níveis **estritos**: uma thread "High" sempre pronta deixava as "Normal" sem CPU para sempre;
* o quantum era fixo e ninguém media quanto cada thread usava;
* Ports, Semaphores e Areas eram só "contratos-alvo" (o módulo de sincronização da C3.141 tem spinlocks com espera
  ativa); não havia nenhuma syscall para um programa criar ou esperar um semáforo, uma porta ou mapear uma área.

## 1. Escalonador (`Ke/sched.rs`)

| Classe | Prioridades | Regra |
|---|---|---|
| Tempo real | 100–120 (`B_REAL_TIME_DISPLAY_PRIORITY` … `B_REAL_TIME_PRIORITY`) | precedência **estrita** pela prioridade; rodízio entre iguais; passa na frente de tudo, inclusive da interface |
| Interface com a vez (C3.131) | — | a GUI acordada por um evento (toque, mensagem) roda antes do tempo compartilhado |
| Tempo compartilhado | 1–99 (`B_LOW` 5, `B_NORMAL` 10, `B_DISPLAY` 15, `B_URGENT_DISPLAY` 20) | CPU **proporcional ao peso** (×1,25 por nível): roda a thread de menor tempo virtual |
| Fundo | 0 | só quando ninguém mais pode rodar |

* **Tempo virtual:** cada vez que uma thread sai do processador, o kernel mede quanto ela rodou (µs) e soma
  `tempo × 1024 / peso`. Prioridade 15 recebe ~3× a CPU da 10; a 20, ~9×; a 5, ~1/3. Ninguém passa fome — no BeOS
  uma thread de prioridade menor podia nunca rodar.
* **Quem acorda** volta perto do mínimo (`WAKE_CREDIT_US` = 3 ms de crédito): responde logo, sem acumular vantagem.
* **Herança de prioridade:** a prioridade efetiva é a maior entre a própria e a herdada (calculada pelo Kernel Kit).
* **Esperas com prazo:** `block_on_wait_queue_until` — a thread acorda pelo evento ou pelo prazo; o prazo também
  acorda um processador ocioso (`next_wake`).
* **Entre processadores:** cada CPU publica a prioridade do que roda (`RUN_PRIO`). Uma thread de tempo real (ou
  10+ níveis acima) que acorda pede a preempção do processador que roda a MENOR prioridade (`make_room_for_priority`),
  inclusive se ele roda a interface. A interface nunca preempta uma thread de tempo real.
* As filas por processador, a afinidade e o roubo de trabalho da C3.135/C3.140 continuam: a escolha olha primeiro a
  fila deste processador e só rouba de outro se aqui não há nada ou se lá há uma classe mais urgente.
* A API antiga (`Priority::{Idle, Normal, High, Realtime}`) continua e vira 0/10/20/100.

## 2. Kernel Kit (`Ke/kkit/`)

Puro, sem heap (tabelas fixas), testado no host. O kernel só copia memória do usuário, aplica os efeitos e bloqueia.

* **Semáforos** (`sem.rs`): `create_sem`, `acquire_sem_etc` (unidades, prazo relativo/absoluto, `B_WOULD_BLOCK`
  com prazo 0, `B_TIMED_OUT`), `release_sem_etc` (`B_DO_NOT_RESCHEDULE`), `delete_sem` (quem espera recebe
  `B_BAD_SEM_ID`), `get_sem_count` (negativo = há fila, como no BeOS). **FIFO estrito**: ninguém fura a fila, nem quem
  pede uma unidade passa na frente de quem pede várias. **Semáforo-mutex com herança de prioridade transitiva**
  (`0x1000`): o dono herda a maior prioridade de quem espera, inclusive em cadeia.
* **Portas** (`port.rs`): fila de mensagens (código i32 + até 1024 bytes), capacidade 1–64, escrita bloqueia cheia e
  leitura bloqueia vazia, ambas com prazo; `close_port` (esvazia e depois falha), `delete_port`, `find_port`,
  `port_count`, `port_buffer_size_etc`. **Entrega reservada**: a mensagem escrita enquanto alguém espera é desse
  leitor, e a vaga liberada é do primeiro escritor — ninguém rouba o que acordou outra thread.
* **Áreas** (`area.rs` + `ShmTable`): `create_area`, `clone_area` (id próprio, só leitura se pedido, só se a origem
  for `B_CLONEABLE_AREA`), `delete_area`, `area_for`. A memória fica no MESMO endereço em todos os teams; o último a
  sair devolve os frames. Até 8 teams por área.
* **Fontes de tempo** (`timesrc.rs`): o `BTimeSource` do Media Kit, no kernel. `perf = perf_anchor + (real −
  real_anchor) × drift`; quem toca o áudio publica âncora e drift; vídeo e áudio leem a mesma fonte e calculam quando
  cada quadro tem de aparecer. A fonte 0 é o relógio do sistema.
* **`system_time`** em µs (TSC, na mesma origem do relógio do kernel) e **`snooze_until`**.

### Como uma espera funciona

O FerOS bloqueia por **syscall reexecutada**: a syscall registra a espera, a thread sai do processador e, ao acordar,
executa a MESMA syscall de novo. O Kernel Kit guarda por thread o estado da espera — o prazo **absoluto** (um prazo
relativo não recomeça a cada despertar) e se as unidades do semáforo já foram entregues a ela (outra thread que chegue
antes não as leva). Thread que morre esperando devolve o que recebeu; team que morre apaga seus objetos e acorda quem
esperava neles.

## 3. Syscalls e runtime

Syscalls 62–81 (tabela em `docs/ABI.md`), executadas em `Ke/kernel.rs::kkit_syscall` com a trava global.
`nxrt::kernel_kit` oferece a API do BeOS com RAII: `Sem`, `Benaphore` (mutex que só entra no kernel com disputa),
`Port`, `Area`, `TimeSource`, `system_time`, `snooze`, `snooze_until`, `set_thread_priority`.

## Comparação

| Pilar BeOS | BeOS | FerOS C3.174 |
|---|---|---|
| Threads e prioridades | 1–120, tempo real ≥ 100, prioridade menor pode passar fome | mesma escala; tempo real estrito; tempo compartilhado proporcional sem inanição |
| SMP | preemptivo simétrico | filas por CPU + roubo + afinidade + preempção por prioridade entre CPUs |
| Semáforos | contadores, timeouts | idem + FIFO estrito + herança de prioridade transitiva |
| Portas | mensagens com código | idem + entrega reservada |
| Áreas | create/clone | idem, mesmo endereço em todos os teams, clone só leitura |
| Relógio de mídia | `BTimeSource` no servidor de mídia | no kernel: leitura por syscall, publicação atômica |

## Validação nesta sessão

* `cargo test -p fer-kernel`: 338 aprovados (22 novos: 15 do Kernel Kit, 6 da política do escalonador, 1 das áreas
  na `ShmTable`), 1 falha que já existia (`tree::tests::revoke_validates_the_mask`). Os 45 testes antigos do
  escalonador continuam passando com a política nova.
* **Checagem de tipos do kernel bare-metal inteiro** (inclusive `Ke/kernel.rs`, `Ke/smp_hw.rs` e as syscalls novas),
  pela primeira vez nesta série: `cargo check` com `--cfg target_os="none" -C panic=abort` no alvo do host, sem erros.
* `cargo check -p fer-gui` (com `nxrt::kernel_kit`): sem erros.
* `scripts/test-c3174-beos-kernel-kit.py` 26/26; dois contratos antigos (C3.131 e C3.140) que procuravam o texto do
  laço de níveis estritos foram atualizados para aceitar a política nova.
* Sem ISO, QEMU ou Surface Go neste ambiente.

## Próximas etapas (o que ainda falta para "igual e melhor que o BeOS")

1. **Media Kit no userland** sobre estes primitivos: nós (`BMediaNode`) como threads com porta própria, grupos de
   buffers em áreas, carimbos no relógio de mídia, latência por nó; migrar o `media-svc` (FerMedia) para esse grafo
   e pôr o áudio em `B_REAL_TIME_PRIORITY` e o apresentador de vídeo em `B_REAL_TIME_DISPLAY_PRIORITY`.
2. **App Server**: servidor de janelas em processo próprio, mensagens assíncronas por portas, desenho e recorte por
   janela, abas nas bordas; hoje a composição está no processo `fer-gui`.
3. Tirar a trava global do caminho das syscalls do Kit (trava por objeto) e trocar o despertar por IPI para tempo real.
4. Testes de Ring 3 no QEMU (`make test-qemu`) com um programa que usa semáforos, portas e áreas entre dois teams.
