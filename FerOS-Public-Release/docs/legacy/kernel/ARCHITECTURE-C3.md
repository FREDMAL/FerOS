# FerOS — arquitetura modular C3.138

## Direção

O FerOS adota o modelo conceitual BeOS/Haiku como referência: Team + Thread,
Ports, Semaphores e Areas, com escalonamento SMP e um pipeline multimídia
orientado a buffers. A implementação continua própria e em Rust.

## Regra de migração

`kernel/src/architecture/` é a nova árvore de namespaces. `main.rs` registra
`architecture` e mantém os módulos históricos na raiz para preservar caminhos
`crate::...` usados por código Rust e Assembly. `subsystems.rs` passa a ser
somente uma fachada de compatibilidade. Não existem cópias dos schedulers,
IPCs ou gerenciadores de memória.

A movimentação física dos arquivos-fonte fica para uma etapa posterior, após
migrar os consumidores e validar cada conjunto de dependências. Mover tudo
nesta etapa quebraria referências como `crate::paging`, `crate::process`,
`crate::sched` e contratos compartilhados com `trap.S`.

## Namespaces

| Namespace | Fonte canônica atual | Limite |
|---|---|---|
| `platform` | `HAL/*.rs` | CPU, boot, ACPI, PCI e energia |
| `scheduler` | `Ke/sched.rs`, `Ke/smp.rs`, `Ke/smp_hw.rs` | política e topologia SMP; um único scheduler |
| `team` | `Ps/process.rs`, `Ps/image.rs`, `Ps/tree.rs` | processo e threads existentes; Team independente ainda não extraído |
| `ipc` | `Ke/ipc.rs`, `Ke/shm.rs` | mensagens e memória compartilhada existente |
| `memory` | `Mm/*.rs` | frames, paging, uaccess e MM |
| `io` | `Io/*.rs` | input, storage e dispositivos |
| `filesystem` | `Fs/nextfs.rs`, `Fs/vfs/` | VFS e NextFS |
| `drivers` | `Ke/ring0/`, `Io/drivers_ring3/` | adaptadores e fronteira Ring 0/Ring 3 |
| `diagnostics` | `Ex/*.rs` | testes e benchmarks |
| `media` | `userland/fermedia`, `userland/media-svc` | contrato multimídia; não decodificar codecs no kernel |
| `object` | `Ob/README.md` | Object Manager ainda não implementado |

## Contratos BeOS-inspired

- **Team:** dono do espaço de endereçamento, handles e recursos compartilhados.
- **Thread:** unidade de escalonamento; cada thread possui contexto, stack,
  estado e política de prioridade.
- **Port:** fila de mensagens tipadas com controle de capacidade e permissões.
- **Semaphore/WaitQueue:** bloqueio e despertar sem polling ocupado.
- **Area:** região mapeada em um ou mais Teams, com direitos explícitos.
- **Media graph:** nós de fonte, demux, decoder, áudio, sincronizador e presenter
  conectados por buffers; clock e timestamps são parte do contrato.

Esses são contratos-alvo. A fachada C3.138 não declara que Ports, Semaphores,
WaitQueues, Areas ou sincronização A/V já estejam completos.

**C3.174:** Semaphores, Ports, Areas, fontes de tempo (relógio de mídia), `system_time`/`snooze_until` e a escala
de prioridades do BeOS estão implementados (`Ke/kkit/`, `Ke/sched.rs`, syscalls 62–81). Ver
`docs/ARCHITECTURE-BEOS-C3.174.md`.

## Prioridades técnicas posteriores

1. Extrair o objeto Thread e o ciclo de vida Team sem alterar o layout `UserCtx`
   nem offsets consumidos por `trap.S`.
2. Evoluir scheduler por CPU com filas locais, prioridades, afinidade,
   balanceamento e preempção segura; manter IRQ sem locks bloqueantes.
3. Completar IPC bloqueante: Ports, Semaphores e wait queues com wakeup correto.
4. Implementar Areas com ownership, permissões, pinning e lifetime explícitos.
5. Criar I/O assíncrono e pools de buffers; manter DMA e invalidação de cache
   dependentes da arquitetura.
6. Integrar FerMedia a clock mestre A/V, timestamps, áudio de baixa latência,
   política de underrun e apresentação sincronizada.

## Compatibilidade

- Preservados `crate::sched`, `crate::process`, `crate::paging`, `crate::ipc`,
  `crate::nextfs` e demais nomes existentes.
- Preservados os diretórios-fonte canônicos e os módulos Assembly.
- Nenhuma mudança de ABI de syscall, `UserCtx`, `SyscallFrame`, NXIMG ou protocolo
  IPC é feita nesta etapa.


### C3.143 — IPC WaitQueue integration

`recv` bloqueante associa o slot à fila do endpoint IPC. A chegada de mensagem é revalidada pelo scheduler antes da seleção; o slot retorna a `Ready` e o syscall é reexecutado. Filas de eventos externos continuam exigindo wake explícito. `thread_join` e os caminhos de I/O de driver ainda não foram migrados para bloqueio por fila nesta etapa.

### C3.144 — Thread join e notificação de I/O

`thread_join` agora bloqueia em fila nomeada pelo TID quando a thread-alvo ainda está ativa. A saída publica o código no processo dono, acorda os joiners e eles reexecutam a syscall para recolher o resultado. A fila reservada de I/O do driver recebe notificações ao concluir transações ATA. O driver ATA continua síncrono/polling: a inscrição de consumidores e a conversão para IRQ/DMA ficam para a etapa seguinte.


## C3.146 — ATA IRQ14/IRQ15 e PIO state machine

O PIC legado agora instala vetores 0x2E/0x2F e habilita IRQ14 do canal ATA primario (com IRQ2 cascade); IRQ15 permanece mascarada, mas seu vetor tem tratamento/EOI defensivo. O handler IRQ14 apenas avanca `AtaPioState`, publica a conclusao no mailbox atomico e solicita despertar diferido. Nao toca em buffers nem no scheduler. A validacao BSY/DRQ/ERR e a transferencia PIO continuam no servico Ring 3; a rota polling segue como fallback e ainda e o caminho efetivo de transferencia. Esta etapa prepara a conclusao por IRQ, mas nao afirma I/O totalmente bloqueante/assíncrono: falta uma syscall/evento que suspenda o driver Ring 3 ate a IRQ e retome a transacao sem polling.


## C3.147 — ATA request queue com tickets

Foi adicionada uma fila ATA fixa de 16 entradas, sem heap, com tickets monotônicos,
retirada FIFO, conclusão única, consulta não bloqueante e cancelamento apenas antes
da emissão. `drv_call` agora submete cada operação à fila e usa o ticket como identidade
da máquina ATA/IRQ; a conclusão acorda a fila reservada de I/O.

Limite explícito: o consumidor atual ainda retira e executa cada pedido de forma serial,
e o `disk-svc` continua usando polling BSY/DRQ. Não há ainda syscall pública submit/poll,
contexto Ring 3 suspenso/retomável nem caller que durma até IRQ14. Portanto a etapa entrega
a fila e o contrato de pedidos não bloqueantes, mas não declara concluído o I/O ATA
realmente assíncrono ou bloqueante por interrupção.


## C3.148 — ATA PIO orientado a IRQ e contexto Ring 3 retomável

O `disk-svc` agora usa `SYS_DRV_IRQ_WAIT` (57) depois de emitir READ/WRITE/FLUSH.
A syscall e exclusiva do slot do driver Ring 3: salva `UserCtx` depois da instrução
`syscall` e retorna ao chamador de kernel com `RAW_DRV_IRQ_WAIT`. O chamador espera
com `sti; hlt` até a IRQ14 publicar o ticket ativo; não consulta STATUS/BSY/DRQ
durante essa espera. Em seguida reconhece o evento, grava o retorno da syscall no
contexto salvo e reentra no mesmo `UserCtx`, retomando a instrução seguinte à syscall.

A máquina `AtaPioState` agora distingue IRQ recebida e reconhecida, permite rearmar
a mesma requisição para fases subsequentes (WRITE data completion e FLUSH), rejeita
tickets divergentes e suporta abort por timeout. O driver habilita IRQ do dispositivo
(nIEN=0) após IDENTIFY, que continua mascarado/polling durante a inicialização.
READ aguarda IRQ antes de `insw`; WRITE aguarda DRQ por IRQ, envia `outsw`, aguarda
conclusão por IRQ e também espera a IRQ do FLUSH. O handler continua limitado a
operações atômicas e publicação do mailbox; cópia de dados e validação de status
permanecem em Ring 3.

Limites: a chamada VFS que iniciou `drv_call` continua síncrona e mantém o BKL durante
a espera; portanto esta etapa suspende/retoma o contexto do driver e elimina polling
ATA durante as fases comandadas por IRQ, mas ainda não transforma a chamada de arquivo
do processo cliente em uma operação concorrente escalonável. A rota de boot IDENTIFY
continua usando polling. Se a IRQ não chegar em 3 s, o pedido falha e o `disk-svc` é
encerrado para impedir que uma IRQ atrasada seja confundida com o ticket seguinte.

Validação estática não substitui compilação, ISO ou teste em hardware/QEMU.


## C3.149 — VFS async requests e correção do boot em 85%

O travamento observado após o teste `thr_many`, na sequência do ping-pong `pong`/`ping`,
foi localizado no detector de livelock: `Sched::woke` era verdadeiro tanto para um
despertar temporal quanto para uma mensagem IPC. Como cada mensagem acordava o outro
processo, `run_slot` zerava `Group::switches` em toda alternância e o limite de 10.000
trocas nunca era alcançado. Agora o scheduler mantém `progress_epoch`: sono vencido e
conclusões de WaitQueue externa avançam a geração; despertar por IPC não. O orçamento
do teste ping-pong volta a ser finito sem confundir tráfego IPC com progresso externo.

Foi adicionada `vfs::async_io::VfsIoQueue`, uma fila fixa de 16 pedidos com ticket,
cliente, operação, LBA e setor kernel-owned. `submit`, `try_take`, `complete`, `poll`
e `cancel` são não bloqueantes; cancelamento só é permitido antes da emissão, cada
cliente recolhe somente seu ticket e dados de leitura só são publicados em conclusão
bem-sucedida. O caminho `RemoteDisk`/`drv_call` já cria e consome esses tickets, e
acorda a fila `VFS_IO_WAIT_QUEUE_ID` ao concluir.

Limite histórico desta etapa, superado parcialmente pela C3.150: o backend físico
ATA primário continua serial (uma transação ativa por canal), mas agora há múltiplos
clientes VFS bloqueados e enfileirados simultaneamente.

## C3.150 — VFS worker, BKL release e I/O concorrente entre clientes

`VfsWorkQueue<MAX_PROCS>` recebe o número da syscall, argumentos e slot do cliente;
não armazena ponteiros Ring 3. A syscall `RAW_FS` é convertida em `WaitQueue`, e o
cliente só é acordado quando o worker publica seu RAX. A fila é FIFO, limitada e
retorna `EAGAIN` se saturada.

O worker roda em contexto do scheduler, um pedido por passagem. `VFS_WORKER_ACTIVE`
serializa o acesso a `NextFS`; o scheduler pausa temporariamente os slots do mesmo
processo sem alterar Ready/Sleep/WaitQueue, evitando aliases de `Process` enquanto
o worker mantém referências mutáveis. Pedidos de término do processo durante essa
janela são registrados atomicamente e aplicados depois que o worker libera o borrow.

Durante a execução do driver Ring 3 e durante `drv_wait_for_irq`, a BKL é liberada.
Outros processos continuam executando e podem enfileirar operações; o worker VFS
permanece único para preservar o estado global do filesystem. `run_syscall` move
temporariamente o `FdTable` para um valor local e restaura-o após o dispatch, de modo
que nenhuma referência mutável a `Process` atravesse a janela sem BKL. `SysCtx` usa
um ponteiro VFS nulo para syscalls que não são de arquivo, evitando criar uma segunda
referência mutável ao VFS global em outro CPU durante a espera do worker. O canal ATA
primário continua serial: há concorrência de clientes e sobreposição de CPU com I/O,
não duas transferências físicas simultâneas no mesmo canal.

A bateria estática verifica a fila, bloqueio/retomada, pause mask, release/restore da
BKL e término adiado. A validação estática não substitui `cargo test`, `make iso` ou
boot em QEMU/Surface Go.
