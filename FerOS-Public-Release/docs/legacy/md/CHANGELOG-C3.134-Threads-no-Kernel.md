# C3.134 — threads no kernel

Segunda das três etapas pedidas (a C3.133 fez os tetos e o relógio sob demanda; falta a C3.135, com travas finas e
filas por CPU).

**Antes:** um processo era uma linha de execução só. A GUI, por mais processadores que houvesse, rodava num núcleo de
cada vez.

**Agora:** um processo pode ter várias threads. Elas dividem a memória, o heap, os descritores, as capabilities e o
endpoint de IPC, e cada uma tem os seus registradores e a sua pilha. O kernel escalona cada thread como um processo,
em qualquer processador, então o mesmo programa roda em vários núcleos ao mesmo tempo.

## Kernel

- **Tabela do escalonador:** 32 entradas (eram 8). O teto de **processos** por grupo continua 8; as outras entradas são
  para threads. As máscaras `u32` do escalonador cabem exato.
- **Três syscalls novas:**

  | syscall | número | o que faz |
  |---|---|---|
  | `thread_spawn(rip, rsp, arg)` | 54 | Devolve o tid. A pilha é do chamador, alinhada em 16 e dentro da janela do usuário. Tabela cheia devolve `-EAGAIN`. |
  | `thread_exit(código)` | 55 | Termina só a thread. Na thread principal, é o mesmo que `exit`. |
  | `thread_join(tid)` | 56 | Devolve o código da thread. Se ela ainda roda, `-EAGAIN`; se o tid não existe ou já foi recolhido, `-ESRCH`. |

- **Quem é dono do quê:** na syscall, o contexto, o sono e o watchdog são da thread que chamou. Arquivos, memória,
  DMA, memória compartilhada, MSI e capabilities são do processo (a thread principal). Isso vale também para as
  syscalls de arquivo, feitas fora da pilha, e para as rápidas, que rodam sem a trava.
- **Morte, como no Unix:** uma falta ou um `exit` em qualquer thread derruba o processo inteiro.
  - As threads que rodam em outro processador recebem o pedido de parada (`KILL_REQ`).
  - As paradas são liberadas na hora.
  - O espaço de endereços só volta ao sistema **depois que a última thread parou**: nenhum processador fica rodando
    numa memória já devolvida.
- **Filhos órfãos** agora morrem como processos, levando as threads deles.
- **Deadlock:** todos os envolvidos são marcados primeiro. Assim, um pai em deadlock não leva junto, como "órfão", um
  filho que também estava em deadlock.

## Userland (`nxrt`)

- **Trava no alocador global:** duas threads podem alocar ao mesmo tempo. Sem disputa, custa uma troca atômica. Quem
  espera gira um pouco e depois cede a vez, porque o dono da trava pode ter sido preemptado.
- **`nxrt::thread::spawn(|| …)` e `JoinHandle::join()`:** a pilha vem do heap (64 KiB por padrão) e a entrada é feita em
  assembly, com a pilha alinhada como a ABI pede. Um `panic!` em uma thread termina o processo.
- **`nxrt::par::Pool`:** trabalho dividido entre as threads sem nenhuma syscall no caminho quente.
  - `run(n, f)` executa `f(0..n)`, cada índice uma vez só.
  - Quem chama também trabalha, pegando pedaços do mesmo contador atômico.
  - Se as auxiliares estiverem dormindo, quem chama faz tudo sozinho, sem esperar ninguém.
  - Auxiliares ociosas giram por microssegundos, depois dormem 1 ms e, paradas há mais de 100 ms, 8 ms. Isso quase não
    gasta bateria.

## GUI

- **Plano de vídeo em faixas:** o plano (escala, BT.601, brilho e ordem de cor, direto no framebuffer) agora é cortado
  em faixas de linhas. Cada faixa tem a sua memória de trabalho e a sua parte do framebuffer, e as threads escrevem
  faixas diferentes ao mesmo tempo. É o trabalho mais pesado de cada quadro de um vídeo 1080p.
- **Duas auxiliares por padrão:** com a thread da interface, são 3 linhas de execução nos 4 threads do Pentium 4415Y,
  e sobra um para rede e mídia. A serial confirma:
  ```
  [fer] nucleos: 2 auxiliar(es) de quadro pedidas, 2 criadas (threads do kernel)
  ```
- **Ajuste e saída de emergência:** `/downloads/nucleos.cfg` com `auxiliares=N` (0 a 7). Com `auxiliares=0`, tudo
  volta para a thread da interface, como antes.

## Testes (QEMU, kernel e userland compilados de verdade)

- **Autotestes novos em Ring 3** (todos passam com 1, 2, 4 e 16 processadores, por BIOS e UEFI, e com o relógio sob
  demanda):
  - a thread roda **junto** com a principal, escreve na memória comum e sai com 7×7; `thread_join` devolve 49, e um
    segundo join dá `-ESRCH`;
  - uma falta numa thread derruba o processo (`#PF`);
  - a principal sai com uma thread girando sem syscalls: o processo termina com o código da principal;
  - criar threads até a tabela encher: 31 além da principal, depois `-EAGAIN`, e todas param na saída;
  - nenhum frame vazou.

  Com 16 processadores, a principal e a thread rodaram ao mesmo tempo nas CPUs 0 e 15.
- **Kernel no host:** 254 de 254 (novo: validação das syscalls de thread).
- **`make test-qemu`:** os 4 boots passam (76/77/77/77 autotestes).
- **Userland no host:** 875 passam (4 novos: protocolo do pool com threads reais e faixas iguais à passada única). As
  4 falhas antigas continuam as mesmas.
- **GUI no QEMU** (1 e 4 processadores): as mesmas 7 falhas de antes, sem pânico, e as 2 auxiliares sobem.
- **Contratos:** `scripts/test-c3134-threads.py` (21 contratos) e todos os anteriores. `test-c3121`, `test-c3126`,
  `test-c3129` e `test-c3130` foram atualizados para a forma nova; o comportamento é o mesmo.

## O que não deu para testar aqui

- **O ganho real no Surface** com vídeo 1080p: o QEMU sem KVM não mede isso. No Monitor, o tempo do plano por quadro
  deve cair.
- **Ainda há uma trava global:** syscalls de threads diferentes ainda passam uma de cada vez pela trava. O trabalho em
  Ring 3 (como as faixas do vídeo) já é paralelo. Tirar a trava do caminho é a C3.135.
- **Pilha das threads sem página de guarda:** uma recursão funda dentro de uma thread estragaria o heap. As closures do
  pool são rasas.
