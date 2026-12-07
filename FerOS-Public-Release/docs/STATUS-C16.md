# FerOS C16 — Modelos C3–C7 ligados ao mecanismo + Configurações reorganizadas

Base: C15 (falhas herdadas corrigidas, ABI única, runtime dividido).

## 1. Modelos C3–C7 ligados ao que roda

Até a C15 os tipos das etapas C3–C7 só existiam em testes; o kernel em execução
usava os seus próprios (`sched::engine`, `proc::task`, `mem::frames`,
`mem::paging`). Agora o mecanismo fala o vocabulário dos modelos, e o modelo
confere o mecanismo em execução.

### Escalonador (C3 `sched::policy`/`thread`, C7 `timer`/`ready_queue`/`preemption`)
- `QuantumBudget` de cada processo **é** um `sched::timer::SchedulerClock` por
  dentro (só acrescenta "vencido até `reset`"). `SchedulerClock::checked` é
  `const`: parâmetro inválido falha na compilação.
- `engine::ENGINE_CLOCK` (1000 Hz, 20 ticks), `ENGINE_POLICY`
  (`SchedulerPolicy::Priority`) e `ENGINE_TIME_SLICE` (`TimeSliceNs`, 20 ms,
  conferida contra a faixa do modelo na compilação). `runtime::TIMER_HZ` tem um
  `assert` em tempo de compilação contra o relógio do modelo.
- A IRQ do relógio devolve `PreemptionRequest` (`SchedulerIrqState::tick_request`).
- `Sched::thread_state`/`thread_info` dão cada entrada como `ThreadState`/
  `ThreadInfo` do modelo (prioridade efetiva com herança, afinidade);
  `Sched::ready_queue(cpu)` dá a fila de prontos como `ReadyQueue` na ordem do
  rodízio. Teste: o primeiro da fila do modelo é exatamente quem `pick_on` escolhe.

### Processos (C6 `proc::lifecycle`/`process`/`table`/`thread`)
- **Toda** troca de estado do processo passa por `Process::set_state`, que
  confere `ProcessState::can_transition_to`. O mecanismo continua mandando (a
  troca acontece); uma recusa é contada e aparece no relatório.
- Ligar o modelo achou uma transição que ele não aceita: quem bloqueava em
  `recv` e era acordado pelo `Sched` (mensagem, prazo, `wake_waiter`) ia direto
  de `Blocked` a `Running`. O despacho agora registra o acordar
  (`Blocked → Ready → Running`).
- `Process::model()` / `model_thread()` e `proc::task::model_table()` (monta a
  `ProcessTable` do modelo com as threads principais vivas; pid repetido ou
  tabela cheia voltam como erro).

### Memória (C5 `mem::vmm`/`vma`/`fault`, mais `pmm`/`zones`/`dma`)
- `mem::vmm::PageTableBackend` implementado sobre as tabelas reais
  (`paging::ModelPageTables`); `Perm` ↔ `MapFlags`.
- `paging::map_checked`: valida alinhamento e **W^X pelo modelo** antes de
  escrever a folha. Os carregadores de imagem de usuário
  (`build_address_space`, `build_image_space*`) usam esse caminho.
- Falta de página de Ring 3: o relatório traz a decisão de
  `mem::fault::classify_fault`, com a VMA tirada das tabelas do processo
  (`[FAULT] … modelo: ProtectionViolation` / `SegmentationViolation`).
- `mem::frames` usa `pmm::PAGE_SIZE` e os limites de `mem::zones`; os blocos
  contíguos (DMA) são conferidos por `mem::dma::DmaConstraints` antes de sair.
  `ZoneSummary::from_ranges_up_to` e `MemoryZoneKind::Normal` descrevem o pool
  real (toda a RAM, não só o 1 GiB do boot); o boot imprime
  `[MM] zonas (modelo C13): …`.

### Relatório `[MODELO]`
No fim de cada grupo e a cada 30 s no grupo da interface:
`[MODELO] escalonador Priority fatia 20 ms (relogio 1000 Hz): threads prontas … ;
fila de prontos da CPU 0: … ; ciclo de vida: N transicoes, 0 fora do modelo;
tabela de processos: K processo(s), pids unicos`.
No QEMU, com a interface aberta: mais de 229 mil transições, **0 fora do modelo**.

### O que continua só como modelo
`sched::scheduler::Scheduler`/`dispatch` (o mecanismo decide com prioridade +
tempo virtual + filas por CPU, mais rico que o round-robin do modelo),
`proc::address_space` (o modelo supõe kernel na metade alta; o Fer usa o kernel
na identidade baixa e o usuário em PML4[1]), `proc::context::ContextSwitchBackend`
(o Fer sempre volta por `UserCtx`, sem pilha de kernel suspensa), `mem::tlb` e o
`BuddyAllocator` (C13, fora de C3–C7).

## 2. Configurações

- **Cartões ocultos removidos de vez:** "Brilho e vsync por hardware", "Tela
  cheia 3:2 (escalador do hardware)" e "Apagar e bloquear a tela"/"Abrir
  Privacidade e segurança", com as ações, os testes e o encanamento na GUI
  (`take_video_change`, `set_native`, `take_native_request`, a troca nativa da
  etapa 3 com os 10 s de confirmação, `Hw::enable`/`native_*`). O brilho por
  hardware continua valendo pelo `video.cfg` (`brilho=1`); a resolução vem da
  lista de modos do driver (C3.173), que já tem o modo nativo.
- **Menu reorganizado por assunto (8 páginas):** Rede e Internet · Tela ·
  Papel de parede · Som · Notificações · Privacidade e segurança ·
  **Dispositivos** (Bluetooth, disco, tela de toque e o diagnóstico dela) ·
  **Sobre o Fer** (versão, tela, atualizações). "Armazenamento" tinha um cartão
  falso ("o gerenciador de arquivos ainda não foi portado" — o Arquivos existe)
  e "Atualização" só mostrava a versão.
- Ícones corrigidos: a tabela estava deslocada (Som com o sino, Privacidade com a
  seta de atualização). Agora `PAGE_ICONS` tem um ícone por página, sem repetir,
  e "Sobre o Fer" ganhou o "i". Índices das páginas viraram constantes
  (`SCREEN_PAGE`, `SOUND_PAGE`, `DEVICES_PAGE`, `ABOUT_PAGE`, …).
- Quadros dourados: os de Configurações regravados depois de conferidos, e dois
  novos (`14c_settings_dispositivos`, `14d_settings_sobre`).

## Verificação (QEMU 8.2, TCG, `-machine pc -smp 4`, disco IDE de 16 MiB, e1000)
- `cargo test --release`: **1479 passam, 0 falham** (24 ignorados de propósito).
  Kernel 396 (13 novos da ligação), `fer-core` 333 (1 novo; os 2 dos cartões
  removidos saíram).
- Contratos: **119/119**; `make contracts` termina sem erro. Atualizados com o
  motivo: `c3151` e `c3167` (menu/`Live`), `c3178` (contagem de
  `overlay_hide` sem os caminhos da troca nativa).
- `make iso` + `make test-qemu`: 77/77 no disco novo e 78/78 nos boots
  seguintes, `[MODELO]` com 0 transições fora do modelo, faltas de página com a
  decisão do modelo. Tela inicial depois de desbloquear.

## Ainda pendente
- `tools/qemu/test-gui.py` está desatualizado desde a C3.201 (espera mensagens
  que nenhum código imprime mais, como "[BOOTFX] animacao de boot do kernel
  iniciada", e a capability 0x1bf da v0.15.0). Precisa ser reescrito para a
  interface atual.
- O driver ATA em Ring 3 às vezes perde a IRQ14 no QEMU com `-cpu max` (prazo
  de 3 s, o driver é encerrado e a raiz cai para RamFs naquele boot). Visto uma
  vez em quatro execuções do `test-qemu` (16 boots); nada da C16 toca esse caminho.
- Hardware real (Surface Go) não testado nesta etapa.
