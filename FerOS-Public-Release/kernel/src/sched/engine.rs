//! Escalonador round-robin e estado atomico observavel pela IRQ0.
//!
//! **C3.129 — SMP.** A tabela e uma so para todos os processadores (com a trava global do kernel). `start`/`stop`
//! marcam quem esta rodando: nenhum processo roda em dois processadores ao mesmo tempo, e "ninguem pronto" com alguem
//! rodando em outro processador e espera (Idle), nao deadlock. O estado de IRQ (quantum) e um por processador.
//!
//! **C3.123 — preempcao por timer na fronteira de Ring 3.** Alem das saidas voluntarias (terminar, morrer, bloquear em
//! `recv`, dormir), um processo que gasta o quantum inteiro em Ring 3 e interrompido pelo PIT: a IRQ so guarda o quadro
//! no banco por slot e devolve o controle ao laco do escalonador (o mesmo caminho do watchdog). O laco converte o quadro
//! em `UserCtx`, marca o processo como pronto e escolhe o proximo (round-robin). Nenhum estado de Ring 0 e suspenso nem
//! retomado: a volta e sempre um `RunFresh` a partir do `UserCtx`. Assim um processo pesado (TLS, decodificacao, layout)
//! nao segura a CPU e os outros (a GUI com o toque) voltam a rodar em no maximo um quantum.
//!
//! Sem preempcao (`fer.preempt=0`), um processo so deixa a CPU quando termina, morre, ou bloqueia em `recv` com a fila
//! vazia. Um processo bloqueado volta a ser elegivel assim que seu endpoint tem mensagem
//! pendente (nao ha fila de espera explicita: o estado e reavaliado a cada decisao).
//! Se ninguem pode rodar e ha processos esperando, e DEADLOCK: o kernel os encerra em vez
//! de travar. Um teto de trocas de contexto protege contra ping-pong infinito (livelock).
use crate::ipc::messages::TaskId;
use crate::sched::policy::{SchedulerPolicy, TimeSliceNs};
use crate::sched::preemption::PreemptionRequest;
use crate::sched::ready_queue::ReadyQueue;
use crate::sched::thread::{ThreadId as ModelThreadId, ThreadInfo, ThreadState};
use crate::sched::timer::SchedulerClock;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};

/// Entradas da tabela do escalonador (processos + threads). C3.134: 32 (era 8, um por processo).
pub const MAX_PROCS: usize = 32;
/// C3.134: teto de PROCESSOS por grupo (o resto das entradas e para threads).
/// C3.191: 16 (era 8). Com os apps separados, o grupo tem o Root Manager, a interface, o net-svc, o FerMedia, o
/// navegador, o Arquivos, o Imagens, o Videos, o diagnostico do Wi-Fi e os apps instalados: 8 enchia, e o FerMedia que
/// nao conseguia nascer mandava o video para dentro da interface (decodificado no laco que desenha a tela).
pub const MAX_PROCESSES: usize = 16;
/// Quantum da preempcao, em ticks do relogio. C3.130: o relogio passou a 1000 Hz, entao 20 ticks = 20 ms (antes: 2 ticks
/// de 10 ms, com o primeiro caindo em qualquer ponto: 10..20 ms).
/// C3.123: era 5 (50 ms) quando so era contado; para a interface, 20 ms e o teto de espera atras de um processo pesado.
pub const DEFAULT_QUANTUM_TICKS: u8 = 20;

/// C3.140: prioridades por thread (API antiga de 4 niveis). Desde a C3.174 e um atalho para a escala do BeOS:
/// Idle = 0 (fundo), Normal = 10, High = 20 (`B_URGENT_DISPLAY_PRIORITY`), Realtime = 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Priority { Idle = 0, Normal = 1, High = 2, Realtime = 3 }

impl Priority {
    pub const fn from_raw(value: u8) -> Self {
        match value { 0 => Self::Idle, 2 => Self::High, 3..=u8::MAX => Self::Realtime, _ => Self::Normal }
    }
    /// Prioridade equivalente na escala do BeOS (0..=120).
    pub const fn be(self) -> u8 {
        match self { Self::Idle => B_IDLE_PRIORITY, Self::Normal => B_NORMAL_PRIORITY, Self::High => B_URGENT_DISPLAY_PRIORITY, Self::Realtime => B_REAL_TIME_DISPLAY_PRIORITY }
    }
    /// Faixa da escala do BeOS em que uma prioridade cai.
    pub const fn from_be(p: u8) -> Self {
        match p { 0 => Self::Idle, 1..=14 => Self::Normal, 15..=99 => Self::High, _ => Self::Realtime }
    }
}

// ───── C3.174: escala de prioridades do BeOS (mesmos valores de `OS.h`) ─────
/// Classe "fundo": so roda quando nenhuma outra thread pode (melhoria: no BeOS 0 era so a thread ociosa).
pub const B_IDLE_PRIORITY: u8 = 0;
pub const B_LOWEST_ACTIVE_PRIORITY: u8 = 1;
pub const B_LOW_PRIORITY: u8 = 5;
pub const B_NORMAL_PRIORITY: u8 = 10;
pub const B_DISPLAY_PRIORITY: u8 = 15;
pub const B_URGENT_DISPLAY_PRIORITY: u8 = 20;
/// A partir daqui: tempo real (precedencia estrita, sem fatia proporcional).
pub const B_REAL_TIME_DISPLAY_PRIORITY: u8 = 100;
pub const B_URGENT_PRIORITY: u8 = 110;
pub const B_REAL_TIME_PRIORITY: u8 = 120;
pub const B_FIRST_REAL_TIME_PRIORITY: u8 = B_REAL_TIME_DISPLAY_PRIORITY;
pub const B_MAX_PRIORITY: u8 = B_REAL_TIME_PRIORITY;

/// Peso de CPU de uma prioridade de tempo compartilhado (1..=99): 1024 em `B_NORMAL_PRIORITY`, x1,25 por nivel acima e
/// /1,25 abaixo. Cada thread recebe CPU proporcional ao peso — prioridade maior roda mais, mas NINGUEM passa fome
/// (no BeOS uma thread de prioridade menor podia nunca rodar enquanto houvesse uma maior pronta).
pub const fn weight(p: u8) -> u64 {
    let mut w: u64 = 1024 * 1024;
    let mut k = B_NORMAL_PRIORITY;
    while k < p && k < 99 { w = w * 5 / 4; k += 1; }
    while k > p && k > 1 { w = w * 4 / 5; k -= 1; }
    let w = w / 1024;
    if w == 0 { 1 } else { w }
}

/// Credito maximo de quem acorda (us de CPU "normal"): uma thread que dormiu volta logo, mas nao acumula vantagem.
pub const WAKE_CREDIT_US: u64 = 3_000;

/// Todas as CPUs suportadas (MAX_CPUS = 32).
pub const ALL_CPUS_MASK: u32 = u32::MAX;
pub const fn cpu_mask(cpu: usize) -> Option<u32> {
    if cpu < crate::sched::smp::MAX_CPUS { Some(1u32 << cpu) } else { None }
}

/// Preempcao por timer ligada? (`fer.preempt=0` na linha do kernel desliga; o kernel volta a ser so cooperativo.)
pub static PREEMPT_ENABLED: AtomicBool = AtomicBool::new(true);

/// C3.123: decisao da IRQ0, pura e testavel. So preempta um processo do grupo (nunca o driver de disco, que roda
/// dentro de uma syscall de outro processo), so vindo de Ring 3 e so quando o quantum venceu.
pub const fn should_preempt(enabled: bool, from_user: bool, group_task_running: bool, quantum_expired: bool) -> bool {
    enabled && from_user && group_task_running && quantum_expired
}

/// C3.123: o watchdog mede CPU SEM CEDER A VEZ, e isso sobrevive a preempcao: o processo preemptado leva o que
/// sobrou do prazo e, ao voltar, continua dali. Ceder a vez (dormir, bloquear, terminar) devolve o prazo inteiro.
/// `left` = ticks que sobraram na ultima preempcao (0 = prazo inteiro).
pub const fn watchdog_deadline(now: u64, full: u64, left: u64) -> u64 { now.saturating_add(if left > 0 { left } else { full }) }
/// Ticks que sobram do prazo no instante da preempcao (nunca 0: o watchdog e quem mata, na proxima entrada).
pub const fn watchdog_left(deadline: u64, now: u64) -> u64 { let l = deadline.saturating_sub(now); if l == 0 { 1 } else { l } }

/// C16: frequencia do relogio do escalonador (1 tick = 1 ms; o `runtime::TIMER_HZ` confere com ela).
pub const ENGINE_CLOCK_HZ: u64 = 1000;
/// C16: relogio do modelo C7 (`sched::timer::SchedulerClock`) com o quantum real do mecanismo. Parametro invalido falha
/// na compilacao.
pub const ENGINE_CLOCK: SchedulerClock = SchedulerClock::checked(ENGINE_CLOCK_HZ, DEFAULT_QUANTUM_TICKS as u64);
/// C16: politica do modelo C3 que o mecanismo implementa: prioridade (escala do BeOS) com tempo compartilhado ponderado.
pub const ENGINE_POLICY: SchedulerPolicy = SchedulerPolicy::Priority;
/// C16: fatia de tempo do mecanismo na unidade do modelo C3 (20 ms).
pub const ENGINE_TIME_SLICE: TimeSliceNs = TimeSliceNs(ENGINE_CLOCK.quantum_ns());
const _: () = assert!(ENGINE_TIME_SLICE.is_valid(), "o quantum do mecanismo saiu da faixa do modelo C3");

/// Contador de quantum isolado da politica de elegibilidade. A IRQ pode consumir
/// ticks sem acessar a tabela de processos; o estado IRQ-safe abaixo consome
/// o quantum e marca pedido de reagendamento, mas ainda nao troca contexto.
///
/// C16: e o `SchedulerClock` do modelo C7 por dentro; so acrescenta "vencido ate `reset`".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuantumBudget { clock: SchedulerClock, expired: bool }

impl QuantumBudget {
    pub const fn new() -> Self { Self { clock: ENGINE_CLOCK, expired: false } }
    pub const fn remaining(&self) -> u8 { if self.expired { 0 } else { self.clock.remaining_ticks() as u8 } }
    pub fn reset(&mut self) { self.clock.restart(); self.expired = false; }
    /// Retorna true exatamente quando o quantum expira; ticks extras nao underflowam.
    pub fn tick(&mut self) -> bool {
        if !self.expired && self.clock.on_tick() { self.expired = true; }
        self.expired
    }
    /// O relogio do modelo por tras deste orcamento.
    pub const fn clock(&self) -> &SchedulerClock { &self.clock }
}

impl Default for QuantumBudget { fn default() -> Self { Self::new() } }


/// Snapshot IRQ-safe do escalonador. A IRQ do timer NAO acessa `Sched`, `PROCS`
/// nem referencias Rust mutaveis: atualiza apenas atomicos lock-free.
/// `current_slot == NO_TASK` significa que nenhum processo de usuario esta ativo.
pub const NO_TASK: usize = usize::MAX;

pub struct SchedulerIrqState {
    current_slot: AtomicUsize,
    ticks: AtomicU64,
    quantum_left: AtomicU8,
    reschedule_pending: AtomicBool,
    /// C3.123: quantas preempcoes por timer aconteceram (diagnostico).
    preemptions: AtomicU64,
}

impl SchedulerIrqState {
    pub const fn new() -> Self {
        Self {
            current_slot: AtomicUsize::new(NO_TASK),
            ticks: AtomicU64::new(0),
            quantum_left: AtomicU8::new(0),
            reschedule_pending: AtomicBool::new(false),
            preemptions: AtomicU64::new(0),
        }
    }

    /// Publica a tarefa que esta prestes a entrar em Ring 3.
    pub fn publish_running(&self, slot: usize) {
        self.quantum_left.store(DEFAULT_QUANTUM_TICKS, Ordering::Release);
        self.reschedule_pending.store(false, Ordering::Release);
        self.current_slot.store(slot, Ordering::Release);
    }

    /// Marca que a CPU voltou ao kernel cooperativo/idle.
    pub fn clear_running(&self) {
        self.current_slot.store(NO_TASK, Ordering::Release);
        self.quantum_left.store(0, Ordering::Release);
        self.reschedule_pending.store(false, Ordering::Release);
    }

    /// Chamado pela IRQ0. Retorna true quando o quantum expirou.
    /// Nao decide nem executa uma troca de contexto nesta etapa.
    pub fn on_timer_tick(&self) -> bool {
        self.ticks.fetch_add(1, Ordering::Relaxed);
        if self.current_slot.load(Ordering::Acquire) == NO_TASK {
            return false;
        }
        let mut old = self.quantum_left.load(Ordering::Relaxed);
        loop {
            if old == 0 {
                self.reschedule_pending.store(true, Ordering::Release);
                return true;
            }
            match self.quantum_left.compare_exchange_weak(
                old, old - 1, Ordering::AcqRel, Ordering::Relaxed
            ) {
                Ok(_) => {
                    if old == 1 {
                        self.reschedule_pending.store(true, Ordering::Release);
                        return true;
                    }
                    return false;
                }
                Err(now) => old = now,
            }
        }
    }

    /// C16: o mesmo tick, na forma do modelo C7 (`sched::preemption::PreemptionRequest`).
    pub fn tick_request(&self) -> PreemptionRequest {
        PreemptionRequest::from_expired(self.on_timer_tick())
    }

    pub fn current_slot(&self) -> Option<usize> {
        let slot = self.current_slot.load(Ordering::Acquire);
        if slot == NO_TASK { None } else { Some(slot) }
    }
    pub fn ticks(&self) -> u64 { self.ticks.load(Ordering::Relaxed) }
    pub fn quantum_left(&self) -> u8 { self.quantum_left.load(Ordering::Acquire) }
    pub fn reschedule_pending(&self) -> bool {
        self.reschedule_pending.load(Ordering::Acquire)
    }

    /// Consome o pedido de reagendamento apenas quando o fluxo cooperativo
    /// já voltou ao kernel por uma fronteira de syscall/saída/bloqueio.
    /// Isto NÃO interrompe uma tarefa em execução nem autoriza troca dentro da IRQ.
    pub fn take_reschedule_pending(&self) -> bool {
        self.reschedule_pending.swap(false, Ordering::AcqRel)
    }
    /// C3.123: a IRQ preemptou a tarefa atual (so contadores atomicos).
    pub fn note_preemption(&self) { self.preemptions.fetch_add(1, Ordering::Relaxed); }
    pub fn preemptions(&self) -> u64 { self.preemptions.load(Ordering::Relaxed) }
}

/// C3.129: um estado de IRQ por processador (cada um tem o seu timer e o seu quantum).
pub static IRQ_STATES: [SchedulerIrqState; crate::sched::smp::MAX_CPUS] = [const { SchedulerIrqState::new() }; crate::sched::smp::MAX_CPUS];
/// Preempcoes somadas de todos os processadores (diagnostico).
pub fn total_preemptions() -> u64 { IRQ_STATES.iter().map(|s| s.preemptions()).sum() }

/// C3.191: primeiro endereco de IPC livre para um filho, em rodizio a partir de `start` dentro de `3..32` (1 e 2 sao do
/// Root Manager e da interface). `claim` tenta reservar e devolve se conseguiu.
pub fn next_free_endpoint(start: u32, mut claim: impl FnMut(u32) -> bool) -> Option<u32> {
    const FIRST: u32 = 3;
    const END: u32 = 32;
    let span = END - FIRST;
    let s = if (FIRST..END).contains(&start) { start - FIRST } else { 0 };
    (0..span).map(|k| FIRST + (s + k) % span).find(|&id| claim(id))
}

/// Teto de trocas de contexto por grupo de processos.
pub const MAX_SWITCHES: u32 = 10_000;
/// "Vetores" sinteticos usados em `RunResult::Faulted` para mortes decididas pelo kernel.
pub const DEADLOCK_VECTOR: u8 = 0xFE;
pub const LIVELOCK_VECTOR: u8 = 0xFD;
/// Processo encerrado porque o PAI terminou (a arvore e dona dos filhos).
pub const ORPHAN_VECTOR: u8 = 0xFC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Free,
    Ready,
    /// Bloqueado em `recv` no endpoint do processo.
    WaitRecv,
    /// Dormindo ate `wake_at` (em ms do relogio do kernel).
    Sleep,
    /// Bloqueado em uma WaitQueue explícita; só volta por wake_waiter().
    WaitQueue,
    Done,
}

/// C16: `TaskState` do mecanismo -> `ThreadState` do modelo C3. `Free` nao e thread (`None`); as duas esperas (`recv` e
/// WaitQueue) sao `Blocked`; o sono com prazo e `Sleeping`.
pub const fn model_thread_state(s: TaskState) -> Option<ThreadState> {
    match s {
        TaskState::Free => None,
        TaskState::Ready => Some(ThreadState::Ready),
        TaskState::WaitRecv | TaskState::WaitQueue => Some(ThreadState::Blocked),
        TaskState::Sleep => Some(ThreadState::Sleeping),
        TaskState::Done => Some(ThreadState::Terminated),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Run(usize),
    /// Ninguem pode rodar, mas ha processos bloqueados que nunca serao acordados.
    Deadlock,
    /// Todos terminaram.
    AllDone,
    /// Ninguem pronto, mas ha quem durma (ou espere mensagem de quem durma): o kernel
    /// deve esperar a proxima interrupcao do relogio e decidir de novo.
    Idle,
}


/// Resultado da selecao quando o escalonador conhece a disponibilidade de um
/// quadro Ring 3 persistido. `RunFresh` indica que a tarefa ainda precisa iniciar
/// por `UserCtx`; `RunSaved` indica que ja possui TrapFrame completo restauravel.
/// Isto nao executa a troca de contexto: apenas torna a decisao explicita e testavel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextPick {
    RunFresh(usize),
    RunSaved(usize),
    Deadlock,
    AllDone,
    Idle,
}

/// C3.135: entrada sem processador dono (qualquer um a trata como da propria fila).
const NO_HOME: u8 = u8::MAX;
use crate::sched::smp::MAX_CPUS;

pub struct Sched {
    state: [TaskState; MAX_PROCS],
    ipc_id: [TaskId; MAX_PROCS],
    wake_at: [u64; MAX_PROCS],
    /// Identificador da fila associada a cada thread em WaitQueue.
    wait_queue_id: [u32; MAX_PROCS],
    /// C3.135: ponto do rodizio de cada processador (cada um gira a sua fila).
    last: [usize; MAX_CPUS],
    /// C3.135: processador "dono" de cada entrada (a fila em que ela esta); `NO_HOME` = ainda sem dono (vale para todos).
    home: [u8; MAX_PROCS],
    /// C3.135: quantas vezes um processador sem nada na propria fila pegou trabalho da fila de outro (migracoes).
    pub steals: u64,
    /// `true` se o ultimo `pick` acordou alguma tarefa (inclui mensagens IPC).
    pub woke: bool,
    /// Avanca apenas em progresso externo/temporal; acordar por IPC nao avanca,
    /// para que um ping-pong infinito nao zere o detector de livelock.
    progress_epoch: u64,
    /// C3.129: bit i = o processo i esta rodando em algum processador agora (nenhum outro pode escolhe-lo).
    running: u32,
    /// C3.150: slots de um processo temporariamente congelados enquanto o worker VFS
    /// mantém referências mutáveis ao estado compartilhado do processo.
    paused: u32,
    /// C3.131: bit i = processo interativo (a interface: quem desenha na tela).
    interactive: u32,
    /// C3.131: bit i = o interativo ganhou a vez por um evento (acordou de um sono, chegou mensagem) e passa na frente.
    /// Perde ao ser preemptado ou ao so ceder a vez: uma interface que gira sem dormir divide o processador como os outros.
    boost: u32,
    /// C3.140: prioridade e afinidade por thread. C3.174: `priority` e a base na escala do BeOS (0..=120).
    priority: [u8; MAX_PROCS],
    affinity: [u32; MAX_PROCS],
    /// C3.174: prioridade herdada (semaforos-mutex com heranca); a efetiva e o maior das duas.
    inherited: [u8; MAX_PROCS],
    /// C3.174: tempo virtual de CPU (us ponderados pelo peso) das threads de tempo compartilhado; roda a de menor.
    vruntime: [u64; MAX_PROCS],
    /// Menor tempo virtual escolhido ate agora (monotono): base de quem chega ou acorda.
    min_vr: u64,
    /// C3.174: prazo (ms) de quem espera numa WaitQueue com tempo limite (0 = sem prazo).
    wq_deadline: [u64; MAX_PROCS],
    /// Diagnosticos de balanceamento por CPU e migracoes.
    dispatches: [u64; MAX_CPUS],
    migrations: u64,
}

impl Sched {
    pub const fn new() -> Self {
        Self {
            state: [TaskState::Free; MAX_PROCS], ipc_id: [0; MAX_PROCS], wake_at: [0; MAX_PROCS],
            wait_queue_id: [0; MAX_PROCS],
            last: [MAX_PROCS - 1; MAX_CPUS], home: [NO_HOME; MAX_PROCS], steals: 0,
            woke: false, progress_epoch: 0, running: 0, paused: 0, interactive: 0, boost: 0,
            priority: [B_NORMAL_PRIORITY; MAX_PROCS], affinity: [ALL_CPUS_MASK; MAX_PROCS],
            inherited: [0; MAX_PROCS], vruntime: [0; MAX_PROCS], min_vr: 0, wq_deadline: [0; MAX_PROCS],
            dispatches: [0; MAX_CPUS], migrations: 0,
        }
    }

    /// Registra um processo pronto; `ipc_id` e o endpoint que ele escuta (0 = nenhum).
    pub fn add(&mut self, ipc_id: TaskId) -> Option<usize> {
        let i = self.state.iter().position(|s| *s == TaskState::Free)?;
        self.state[i] = TaskState::Ready;
        self.ipc_id[i] = ipc_id;
        self.wait_queue_id[i] = 0;
        self.home[i] = NO_HOME;
        self.priority[i] = B_NORMAL_PRIORITY;
        self.affinity[i] = ALL_CPUS_MASK;
        self.inherited[i] = 0;
        self.vruntime[i] = self.min_vr;
        self.wq_deadline[i] = 0;
        self.interactive &= !(1 << i);
        self.boost |= 1 << i;
        Some(i)
    }

    pub fn has_free(&self) -> bool { self.state.iter().any(|s| *s == TaskState::Free) }

    /// C3.140: prioridade por thread. Round-robin permanece justo no mesmo nivel.
    pub fn set_priority(&mut self, i: usize, priority: Priority) -> bool { self.set_be_priority(i, priority.be()) }
    pub fn priority(&self, i: usize) -> Option<Priority> {
        if i >= MAX_PROCS || self.state[i] == TaskState::Free { None }
        else { Some(Priority::from_be(self.priority[i])) }
    }

    /// C3.174: `set_thread_priority` na escala do BeOS (0..=120; acima disso e cortado em 120).
    pub fn set_be_priority(&mut self, i: usize, p: u8) -> bool {
        if i >= MAX_PROCS || self.state[i] == TaskState::Free { return false; }
        let old_ts = (1..B_FIRST_REAL_TIME_PRIORITY).contains(&self.effective(i));
        self.priority[i] = p.min(B_MAX_PRIORITY);
        // entrando no tempo compartilhado: comeca do minimo atual (nem atras nem na frente de todos)
        if !old_ts && (1..B_FIRST_REAL_TIME_PRIORITY).contains(&self.effective(i)) { self.vruntime[i] = self.vruntime[i].max(self.min_vr); }
        true
    }
    pub fn be_priority(&self, i: usize) -> Option<u8> { (i < MAX_PROCS && self.state[i] != TaskState::Free).then(|| self.priority[i]) }
    /// Prioridade efetiva (base ou herdada, a maior).
    pub fn effective(&self, i: usize) -> u8 { if i < MAX_PROCS { self.priority[i].max(self.inherited[i]) } else { 0 } }
    /// C3.174: prioridade herdada (0 = nenhuma), calculada pelo Kernel Kit.
    pub fn set_inherited(&mut self, i: usize, p: u8) { if i < MAX_PROCS { self.inherited[i] = p.min(B_MAX_PRIORITY); } }
    pub fn base_priorities(&self) -> [u8; MAX_PROCS] { self.priority }
    pub fn vruntime(&self, i: usize) -> u64 { self.vruntime.get(i).copied().unwrap_or(0) }

    /// C3.174: a thread `i` rodou `ran_us` microssegundos: avanca o tempo virtual dela na razao inversa do peso.
    pub fn account(&mut self, i: usize, ran_us: u64) {
        if i >= MAX_PROCS { return; }
        let p = self.effective(i);
        if (1..B_FIRST_REAL_TIME_PRIORITY).contains(&p) {
            self.vruntime[i] = self.vruntime[i].saturating_add(ran_us.saturating_mul(1024) / weight(p));
        }
    }

    /// Quem acorda volta perto do minimo: logo, mas sem a vantagem acumulada do tempo que dormiu.
    fn place(&mut self, i: usize) {
        let floor = self.min_vr.saturating_sub(WAKE_CREDIT_US);
        if self.vruntime[i] < floor { self.vruntime[i] = floor; }
    }

    /// Chave de escolha: classe (3 tempo real, 2 interface com a vez, 1 tempo compartilhado, 0 fundo) e, dentro da
    /// classe, quem tem precedencia (maior e melhor). Empates ficam com o primeiro na ordem do rodizio.
    fn key(&self, i: usize) -> (u8, i128) {
        let p = self.effective(i);
        if p >= B_FIRST_REAL_TIME_PRIORITY { (3, p as i128) }
        else if self.boosted(i) { (2, 0) }
        else if p >= 1 { (1, -(self.vruntime[i] as i128) * 256 + p as i128) }
        else { (0, 0) }
    }

    /// C3.140: mascara de CPUs permitidos. Zero e invalido.
    pub fn set_affinity(&mut self, i: usize, mask: u32) -> bool {
        if i >= MAX_PROCS || self.state[i] == TaskState::Free || mask == 0 { return false; }
        self.affinity[i] = mask;
        if self.home[i] != NO_HOME && mask & (1u32 << self.home[i]) == 0 { self.home[i] = NO_HOME; }
        true
    }
    pub fn affinity(&self, i: usize) -> Option<u32> {
        if i >= MAX_PROCS || self.state[i] == TaskState::Free { None } else { Some(self.affinity[i]) }
    }
    pub fn migrations(&self) -> u64 { self.migrations }
    pub fn dispatches(&self, cpu: usize) -> Option<u64> { self.dispatches.get(cpu).copied() }
    fn eligible_on(&self, i: usize, cpu: usize) -> bool { self.affinity[i] & (1u32 << cpu) != 0 }

    /// C3.131: marca o processo como interativo (a interface).
    pub fn set_interactive(&mut self, i: usize, on: bool) { if on { self.interactive |= 1 << i } else { self.interactive &= !(1 << i) } }
    pub fn is_interactive(&self, i: usize) -> bool { self.interactive & (1 << i) != 0 }
    /// C3.135: endpoints de IPC das entradas interativas (bit = endpoint): quem manda mensagem sem a trava global sabe se
    /// acordou a interface.
    pub fn interactive_endpoints(&self) -> u32 {
        (0..MAX_PROCS).filter(|&i| self.is_interactive(i) && !matches!(self.state[i], TaskState::Free | TaskState::Done) && self.ipc_id[i] < 32)
            .fold(0, |m, i| m | (1u32 << self.ipc_id[i]))
    }
    /// C3.131: o processo voltou por um evento (sono de verdade, espera de mensagem) = passa na frente; preemptado ou
    /// so cedendo a vez = entra na fila normal.
    pub fn set_boost(&mut self, i: usize, on: bool) { if on { self.boost |= 1 << i } else { self.boost &= !(1 << i) } }
    fn boosted(&self, i: usize) -> bool { (self.interactive & self.boost) & (1 << i) != 0 }

    /// C3.131: um interativo com a vez ganha, pronto, que ninguem esta rodando (vale tomar o processador de alguem).
    pub fn interactive_runnable(&self, now: u64, pending: impl Fn(TaskId) -> usize) -> bool {
        (0..MAX_PROCS).any(|i| self.boosted(i) && !self.is_running(i) && !self.is_paused(i) && match self.state[i] {
            TaskState::Ready => true,
            TaskState::Sleep => now >= self.wake_at[i],
            TaskState::WaitRecv | TaskState::WaitQueue => self.ipc_ready(i, &pending),
            _ => false,
        })
    }
    /// C3.131: quando o primeiro interativo dormindo acorda (o tick do relogio compara sem trava).
    pub fn next_wake_interactive(&self) -> u64 {
        (0..MAX_PROCS).filter(|&i| self.boosted(i) && self.state[i] == TaskState::Sleep && !self.is_running(i) && !self.is_paused(i)).map(|i| self.wake_at[i]).min().unwrap_or(u64::MAX)
    }

    /// C3.129: o processo `i` comecou a rodar em um processador (sai da escolha dos outros ate `stop`).
    pub fn start(&mut self, i: usize) { self.running |= 1 << i; }
    pub fn stop(&mut self, i: usize) { self.running &= !(1 << i); }
    pub fn is_running(&self, i: usize) -> bool { self.running & (1 << i) != 0 }
    /// Congela temporariamente slots sem alterar seu estado (Ready/Sleep/WaitQueue).
    /// O worker VFS usa isso para impedir aliases de `Process` enquanto solta a BKL no I/O.
    pub fn pause_slots(&mut self, mask: u32) { self.paused |= mask; }
    pub fn resume_slots(&mut self, mask: u32) { self.paused &= !mask; }
    pub fn is_paused(&self, i: usize) -> bool { i < MAX_PROCS && self.paused & (1u32 << i) != 0 }
    /// Alguem rodando em outro processador: pode mandar mensagem, entao "ninguem pronto" ainda nao e deadlock.
    pub fn any_running(&self) -> bool { self.running != 0 }

    /// C3.130: acorda agora um processo que dorme (a interrupcao que ele esperava chegou). Nao mexe em quem nao dorme.
    pub fn wake_now(&mut self, i: usize) -> bool {
        if self.state[i] != TaskState::Sleep { return false; }
        self.wake_at[i] = 0;
        true
    }

    /// Geração monotônica de progresso real, usada pelo detector de livelock do grupo.
    /// Despertar por mensagem IPC não incrementa esta geração.
    pub fn progress_epoch(&self) -> u64 { self.progress_epoch }

    /// C3.130: o instante (ms) em que o primeiro dorminhoco acorda (`u64::MAX` = ninguem dormindo). O tick do relogio
    /// compara com isto e acorda UM processador ocioso na hora certa, sem os ociosos consultarem a tabela a cada tick.
    pub fn next_wake(&self) -> u64 {
        let sleep = (0..MAX_PROCS).filter(|&i| self.state[i] == TaskState::Sleep && !self.is_running(i) && !self.is_paused(i)).map(|i| self.wake_at[i]).min().unwrap_or(u64::MAX);
        // C3.174: prazos de quem espera semaforo/porta com tempo limite tambem acordam um processador
        let timed = (0..MAX_PROCS).filter(|&i| self.state[i] == TaskState::WaitQueue && self.wq_deadline[i] != 0 && !self.is_paused(i)).map(|i| self.wq_deadline[i]).min().unwrap_or(u64::MAX);
        sleep.min(timed)
    }
    /// C3.130: ninguem mais vai rodar (todos terminaram e ninguem esta rodando): o BSP pode encerrar o grupo ja.
    pub fn all_finished(&self) -> bool {
        self.running == 0 && self.state.iter().all(|s| matches!(s, TaskState::Free | TaskState::Done))
    }

    /// C3.129: ha trabalho que nenhum processador esta fazendo (pronto, mensagem esperando, sono vencido)? So entao vale
    /// acordar um processador ocioso; acordar sem trabalho so faz ele disputar a trava global.
    pub fn has_runnable(&self, now: u64, pending: impl Fn(TaskId) -> usize) -> bool {
        (0..MAX_PROCS).any(|i| !self.is_running(i) && !self.is_paused(i) && match self.state[i] {
            TaskState::Ready => true,
            TaskState::WaitRecv => self.ipc_ready(i, &pending),
            TaskState::Sleep => now >= self.wake_at[i],
            TaskState::WaitQueue => (self.wq_deadline[i] != 0 && now >= self.wq_deadline[i]) || self.ipc_ready(i, &pending),
            _ => false,
        })
    }

    /// C22.9: o trabalho de `i` está pronto agora e ninguém o roda (o mesmo critério de `has_runnable`).
    fn runnable_now(&self, i: usize, now: u64, pending: &impl Fn(TaskId) -> usize) -> bool {
        !self.is_running(i) && !self.is_paused(i) && match self.state[i] {
            TaskState::Ready => true,
            TaskState::WaitRecv => self.ipc_ready(i, pending),
            TaskState::Sleep => now >= self.wake_at[i],
            TaskState::WaitQueue => (self.wq_deadline[i] != 0 && now >= self.wq_deadline[i]) || self.ipc_ready(i, pending),
            _ => false,
        }
    }
    /// C22.9: em quais processadores o trabalho pronto agora pode rodar (OU das afinidades; 0 = nenhum trabalho), só de
    /// quem tem prioridade efetiva >= `min_prio`. Quem acorda um ocioso acorda UM DESTES: antes era sempre o ocioso de
    /// menor número, e uma thread presa a outro processador (o audio-svc, no processador dos drivers) esperava até algo
    /// acordar o dela por acaso (no Surface, voltas do som atrasadas até 300 ms: estouros do DMA, estalos).
    pub fn runnable_cpus(&self, now: u64, pending: impl Fn(TaskId) -> usize, min_prio: u8) -> u32 {
        (0..MAX_PROCS).filter(|&i| self.effective(i) >= min_prio && self.runnable_now(i, now, &pending)).fold(0, |m, i| m | self.affinity[i])
    }
    /// C22.9: processadores de quem acorda em `next_wake` (até 1 ms depois): o disparo do relógio acorda um deles.
    pub fn next_wake_cpus(&self) -> u32 {
        let t = self.next_wake();
        if t == u64::MAX { return 0; }
        (0..MAX_PROCS).filter(|&i| !self.is_paused(i) && match self.state[i] {
            TaskState::Sleep => !self.is_running(i) && self.wake_at[i] <= t.saturating_add(1),
            TaskState::WaitQueue => self.wq_deadline[i] != 0 && self.wq_deadline[i] <= t.saturating_add(1),
            _ => false,
        }).fold(0, |m, i| m | self.affinity[i])
    }
    /// C22.9: por endpoint de IPC (< 32), os processadores de quem o atende (quem manda mensagem sem a trava acorda um
    /// destes).
    pub fn endpoint_cpus(&self) -> [u32; 32] {
        let mut t = [0u32; 32];
        for i in 0..MAX_PROCS {
            if !matches!(self.state[i], TaskState::Free | TaskState::Done) && (self.ipc_id[i] as usize) < 32 { t[self.ipc_id[i] as usize] |= self.affinity[i]; }
        }
        t
    }

    pub fn state(&self, i: usize) -> TaskState { self.state[i] }

    /// C16: estado da entrada no vocabulario do modelo C3 (`sched::thread::ThreadState`). `None` = entrada livre.
    /// Quem esta num processador agora e `Running`, mesmo que a tabela ainda diga `Ready`.
    pub fn thread_state(&self, i: usize) -> Option<ThreadState> {
        if i >= MAX_PROCS { return None; }
        let base = model_thread_state(self.state[i])?;
        Some(if base == ThreadState::Ready && self.is_running(i) { ThreadState::Running } else { base })
    }

    /// C16: `ThreadInfo` do modelo C3 da entrada `i`: estado, prioridade efetiva (com heranca) e afinidade.
    pub fn thread_info(&self, i: usize) -> Option<ThreadInfo> {
        let state = self.thread_state(i)?;
        let mut info = ThreadInfo::new(ModelThreadId(i as u64), self.effective(i));
        info.state = state as u32;
        info.affinity_mask = u64::from(self.affinity[i]);
        Some(info)
    }

    /// C16: fila de prontos do processador `cpu` como `sched::ready_queue::ReadyQueue` do modelo C7, na ordem do rodizio
    /// dessa fila (a seguinte a ultima escolhida primeiro). So entradas prontas, fora de processador e nao congeladas,
    /// cuja fila e a deste processador ou nenhuma. E uma fotografia: o `pick_on` continua sendo quem decide.
    pub fn ready_queue(&self, cpu: usize) -> ReadyQueue<MAX_PROCS> {
        let cpu = cpu.min(MAX_CPUS - 1);
        let mut q = ReadyQueue::new();
        for k in 1..=MAX_PROCS {
            let i = (self.last[cpu] + k) % MAX_PROCS;
            let mine = self.home[i] == NO_HOME || self.home[i] as usize == cpu;
            if mine && self.state[i] == TaskState::Ready && !self.is_running(i) && !self.is_paused(i) {
                let _ = q.push_back(crate::proc::ThreadId(i as u64));
            }
        }
        q
    }

    /// C16: contagem por estado do modelo C3 (indices = `ThreadState as usize`).
    pub fn model_census(&self) -> [usize; 6] {
        let mut out = [0usize; 6];
        for i in 0..MAX_PROCS { if let Some(st) = self.thread_state(i) { out[st as usize] += 1; } }
        out
    }
    pub fn set(&mut self, i: usize, s: TaskState) { self.state[i] = s; }

    /// C3.191: devolve a entrada de quem terminou DE VEZ (processo ja recolhido ou thread que saiu) para a tabela.
    /// Antes o processo morto ficava em `Done` para sempre e `add` so pega entradas `Free`: cada app fechado, cada
    /// diagnostico do Wi-Fi e cada app que caiu gastava uma das 32 entradas. Quando acabavam, nenhum processo ou thread
    /// nascia mais (o FerMedia nao subia e o video ia para dentro da interface, a interface caida nao voltava).
    /// Quem ainda roda num processador nao e devolvido (o dono termina ao voltar ao kernel).
    pub fn release(&mut self, i: usize) -> bool {
        if i >= MAX_PROCS || self.is_running(i) { return false; }
        self.state[i] = TaskState::Free;
        self.ipc_id[i] = 0;
        self.wait_queue_id[i] = 0;
        self.wq_deadline[i] = 0;
        self.wake_at[i] = 0;
        self.inherited[i] = 0;
        self.home[i] = NO_HOME;
        self.interactive &= !(1 << i);
        self.boost &= !(1 << i);
        true
    }

    /// C3.191: a entrada espera mensagem e ja tem uma na fila. Vale para os dois jeitos de esperar: `WaitRecv` e, desde
    /// a C3.143, a WaitQueue do proprio endpoint (o `recv` bloqueante de hoje). Antes `has_runnable` e
    /// `interactive_runnable` so olhavam `WaitRecv`: um app pausado que recebia "visivel" nao contava como trabalho, o
    /// `sleep(0)` de quem mandou nao cedia a vez e nenhum processador ocioso era acordado para ele.
    fn ipc_ready(&self, i: usize, pending: &impl Fn(TaskId) -> usize) -> bool {
        let id = self.ipc_id[i];
        if id == 0 { return false; }
        match self.state[i] {
            TaskState::WaitRecv => pending(id) > 0,
            TaskState::WaitQueue => self.wait_queue_id[i] == id && pending(id) > 0,
            _ => false,
        }
    }

    /// Bloqueia a thread em uma fila identificada pelo chamador. A fila FIFO
    /// mantém a ordem dos slots; este estado impede o scheduler de escolhê-la.
    pub fn block_on_wait_queue(&mut self, i: usize, queue_id: u32) -> bool { self.block_on_wait_queue_until(i, queue_id, 0) }

    /// C3.174: bloqueia ate um despertar explicito OU ate `wake_at` (ms; 0 = sem prazo). Ao vencer o prazo a thread
    /// volta a ficar pronta e reexecuta a syscall, que conclui "tempo esgotado".
    pub fn block_on_wait_queue_until(&mut self, i: usize, queue_id: u32, wake_at: u64) -> bool {
        if i >= MAX_PROCS || queue_id == 0 || matches!(self.state[i], TaskState::Free | TaskState::Done) { return false; }
        self.wait_queue_id[i] = queue_id;
        self.wq_deadline[i] = wake_at;
        self.state[i] = TaskState::WaitQueue;
        true
    }

    /// Reativa um slot retirado previamente da WaitQueue pelo chamador.
    pub fn wake_waiter(&mut self, i: usize) -> bool {
        if i >= MAX_PROCS || self.state[i] != TaskState::WaitQueue { return false; }
        self.wait_queue_id[i] = 0;
        self.wq_deadline[i] = 0;
        self.state[i] = TaskState::Ready;
        self.place(i);
        self.set_boost(i, true);
        self.progress_epoch = self.progress_epoch.wrapping_add(1);
        true
    }

    pub fn wait_queue_id(&self, i: usize) -> Option<u32> {
        if i >= MAX_PROCS || self.state[i] != TaskState::WaitQueue { None } else { Some(self.wait_queue_id[i]) }
    }

    /// Acorda todos os slots inscritos em uma fila nomeada (join/driver/eventos).
    /// O chamador serializa a condição e a inscrição com a trava global do kernel.
    pub fn wake_queue(&mut self, queue_id: u32) -> usize {
        if queue_id == 0 { return 0; }
        let mut woke = 0;
        for i in 0..MAX_PROCS {
            if self.state[i] == TaskState::WaitQueue && self.wait_queue_id[i] == queue_id {
                self.wait_queue_id[i] = 0;
                self.wq_deadline[i] = 0;
                self.state[i] = TaskState::Ready;
                self.place(i);
                self.set_boost(i, true);
                woke += 1;
            }
        }
        if woke != 0 {
            self.woke = true;
            self.progress_epoch = self.progress_epoch.wrapping_add(1);
        }
        woke
    }

    /// Endpoint IPC associado ao slot. O endpoint também é o identificador
    /// estável da fila de recepção usada por `recv` bloqueante.
    pub fn ipc_endpoint(&self, i: usize) -> Option<TaskId> {
        if i >= MAX_PROCS || self.state[i] == TaskState::Free { None } else { Some(self.ipc_id[i]) }
    }

    /// Retira da espera as threads cujo endpoint já possui mensagens.
    /// Deve ser chamado sob a mesma serialização usada para consultar IPC.
    fn wake_ready_ipc_waiters(&mut self, pending: &impl Fn(TaskId) -> usize) {
        for i in 0..MAX_PROCS {
            if self.state[i] == TaskState::WaitQueue
                && self.wait_queue_id[i] != 0
                && self.wait_queue_id[i] == self.ipc_id[i]
                && pending(self.ipc_id[i]) > 0
            {
                self.wait_queue_id[i] = 0;
                self.wq_deadline[i] = 0;
                self.state[i] = TaskState::Ready;
                self.place(i);
                self.set_boost(i, true);
                self.woke = true;
            }
        }
    }

    /// Poe `i` para dormir ate o instante `wake_at` (ms).
    pub fn sleep_until(&mut self, i: usize, wake_at: u64) {
        self.state[i] = TaskState::Sleep;
        self.wake_at[i] = wake_at;
    }

    /// Escolhe o proximo processo para o processador 0 (ver `pick_on`).
    pub fn pick(&mut self, now: u64, pending: impl Fn(TaskId) -> usize) -> Pick { self.pick_on(0, now, pending) }

    /// C3.135: fila do processador `i` (o dono dela; `None` = ainda sem dono).
    pub fn home(&self, i: usize) -> Option<usize> { (self.home[i] != NO_HOME).then_some(self.home[i] as usize) }

    /// C3.135: escolhe o proximo processo para o processador `cpu`. Ordem:
    /// 1. o interativo que ganhou a vez por um evento (a interface), em qualquer processador;
    /// 2. a FILA DESTE processador (entradas que rodaram aqui por ultimo, ou ainda sem dono), em rodizio;
    /// 3. sem nada na propria fila, ROUBA da fila de outro (a entrada passa a ser deste processador).
    /// Assim cada processo tende a ficar no mesmo nucleo (caches quentes) e nenhum nucleo fica parado com trabalho na fila
    /// de outro. `now` e o relogio em ms; `pending(id)` informa quantas mensagens esperam no endpoint `id`.
    pub fn pick_on(&mut self, cpu: usize, now: u64, pending: impl Fn(TaskId) -> usize) -> Pick {
        let cpu = cpu.min(MAX_CPUS - 1);
        self.woke = false;
        // C3.143: recv bloqueante usa a fila identificada pelo endpoint IPC.
        // A mensagem é o evento; não há polling dentro da thread bloqueada.
        self.wake_ready_ipc_waiters(&pending);
        let mut sleeping = false;
        let mut remote_ready = false;
        let paused_waiting = self.paused != 0;
        for i in 0..MAX_PROCS {
            match self.state[i] {
                TaskState::Sleep if now >= self.wake_at[i] => {
                    self.state[i] = TaskState::Ready;
                    self.place(i);
                    self.woke = true;
                    self.progress_epoch = self.progress_epoch.wrapping_add(1);
                }
                TaskState::Sleep => sleeping = true,
                // C3.174: prazo de semaforo/porta vencido: volta pronta e a syscall reexecutada conclui o tempo esgotado
                TaskState::WaitQueue if self.wq_deadline[i] != 0 && now >= self.wq_deadline[i] && !self.is_paused(i) => {
                    self.wait_queue_id[i] = 0;
                    self.wq_deadline[i] = 0;
                    self.state[i] = TaskState::Ready;
                    self.place(i);
                    self.woke = true;
                    self.progress_epoch = self.progress_epoch.wrapping_add(1);
                }
                TaskState::WaitQueue if self.wq_deadline[i] != 0 => sleeping = true,
                _ => {}
            }
        }

        // C3.174: uma varredura em ordem de rodizio por processador escolhe a melhor chave (`key`):
        // tempo real (prioridade estrita) > interface que ganhou a vez por um evento (C3.131) > tempo compartilhado
        // (menor tempo virtual ponderado: proporcional ao peso, sem inanicao) > fundo. Primeiro a fila deste processador
        // (caches quentes, C3.135); a de outro so e roubada se aqui nao ha nada ou se la ha uma classe mais urgente.
        let mut waiting = false;
        let mut external_waiting = false;
        let mut best: [Option<(usize, (u8, i128))>; 2] = [None, None];
        for pass in 0..2 {
            for k in 1..=MAX_PROCS {
                let i = (self.last[cpu] + k) % MAX_PROCS;
                let mine = self.home[i] == NO_HOME || self.home[i] as usize == cpu || self.boosted(i);
                if mine != (pass == 0) || self.is_running(i) || self.is_paused(i) { continue; }
                let runnable = match self.state[i] {
                    TaskState::Ready => true,
                    TaskState::WaitRecv => self.ipc_id[i] != 0 && pending(self.ipc_id[i]) > 0,
                    _ => false,
                };
                if !self.eligible_on(i, cpu) {
                    if runnable || self.state[i] == TaskState::WaitQueue { remote_ready = true; }
                    continue;
                }
                if !runnable {
                    match self.state[i] {
                        TaskState::WaitRecv => waiting = true,
                        TaskState::WaitQueue => {
                            if self.wait_queue_id[i] != 0 && self.wait_queue_id[i] == self.ipc_id[i] && self.wq_deadline[i] == 0 { waiting = true; }
                            else { external_waiting = true; }
                        }
                        _ => {}
                    }
                    continue;
                }
                let key = self.key(i);
                if best[pass].is_none_or(|(_, b)| key > b) { best[pass] = Some((i, key)); }
            }
        }
        let chosen = match (best[0], best[1]) {
            (Some(l), Some(r)) if r.1 .0 > l.1 .0 || (r.1 .0 == 3 && r.1 .1 > l.1 .1) => Some(r),
            (Some(l), _) => Some(l),
            (None, r) => r,
        };
        if let Some((i, (class, _))) = chosen {
            if self.state[i] == TaskState::WaitRecv { self.state[i] = TaskState::Ready; self.place(i); }
            if class == 1 { self.min_vr = self.min_vr.max(self.vruntime[i]); }
            return self.take(cpu, i, class != 2);
        }
        if sleeping || remote_ready || external_waiting || self.any_running() || paused_waiting { Pick::Idle }
        else if waiting { Pick::Deadlock } else { Pick::AllDone }
    }

    /// C3.135: `cpu` vai rodar `i`: a entrada passa para a fila dele (conta roubo se era de outro).
    fn take(&mut self, cpu: usize, i: usize, rotate: bool) -> Pick {
        if self.home[i] != NO_HOME && self.home[i] as usize != cpu {
            self.steals += 1;
            self.migrations += 1;
        }
        self.home[i] = cpu as u8;
        self.dispatches[cpu] = self.dispatches[cpu].saturating_add(1);
        if rotate { self.last[cpu] = i; }
        Pick::Run(i)
    }


    /// Seleciona uma tarefa e classifica o modo de entrada conforme exista um
    /// TrapFrame persistido. A classificacao nao executa a troca de contexto.
    pub fn pick_with_context(
        &mut self,
        cpu: usize,
        now: u64,
        pending: impl Fn(TaskId) -> usize,
        mut has_saved_context: impl FnMut(usize) -> bool,
    ) -> ContextPick {
        match self.pick_on(cpu, now, pending) {
            Pick::Run(slot) if has_saved_context(slot) => ContextPick::RunSaved(slot),
            Pick::Run(slot) => ContextPick::RunFresh(slot),
            Pick::Deadlock => ContextPick::Deadlock,
            Pick::AllDone => ContextPick::AllDone,
            Pick::Idle => ContextPick::Idle,
        }
    }
}

impl Default for Sched { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    fn none(_: TaskId) -> usize { 0 }

    #[test]
    fn c3150_paused_slots_keep_state_but_are_not_dispatched() {
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        let b = s.add(0).unwrap();
        s.pause_slots((1u32 << a) | (1u32 << b));
        assert_eq!(s.state(a), TaskState::Ready);
        assert!(s.is_paused(a) && s.is_paused(b));
        assert_eq!(s.pick_on(0, 0, none), Pick::Idle);
        s.resume_slots(1u32 << a);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(a));
        assert!(!s.is_paused(a) && s.is_paused(b));
    }

    #[test]
    fn c3150_paused_sleepers_do_not_create_timer_wakeups_or_dispatch() {
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        s.sleep_until(a, 10);
        s.pause_slots(1u32 << a);
        assert_eq!(s.next_wake(), u64::MAX);
        assert_eq!(s.pick_on(0, 10, none), Pick::Idle);
        assert_eq!(s.state(a), TaskState::Ready);
        s.resume_slots(1u32 << a);
        assert_eq!(s.pick_on(0, 10, none), Pick::Run(a));
    }

    #[test]
    fn each_processor_keeps_its_own_queue_and_steals_only_when_it_is_empty() {
        // C3.135: duas entradas prontas; a CPU 0 pega uma, a CPU 1 a outra. Depois de rodar, cada uma volta para a fila
        // do seu processador (afinidade): ninguem migra enquanto a propria fila tem trabalho.
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        let b = s.add(0).unwrap();
        let Pick::Run(x) = s.pick_on(0, 0, none) else { panic!() };
        s.start(x);
        let Pick::Run(y) = s.pick_on(1, 0, none) else { panic!() };
        s.start(y);
        assert!(x != y && [a, b].contains(&x) && [a, b].contains(&y));
        assert_eq!((s.home(x), s.home(y)), (Some(0), Some(1)));
        for _ in 0..10 {
            s.stop(x); s.stop(y);
            assert_eq!(s.pick_on(1, 0, none), Pick::Run(y), "a CPU 1 fica com a sua");
            s.start(y);
            assert_eq!(s.pick_on(0, 0, none), Pick::Run(x), "a CPU 0 fica com a sua");
            s.start(x);
        }
        assert_eq!(s.steals, 0);
        // a CPU 1 dorme o processo dela; com a fila vazia, rouba o da CPU 0 (que esta parado)
        s.stop(x); s.stop(y);
        s.sleep_until(y, 1000);
        assert_eq!(s.pick_on(1, 0, none), Pick::Run(x));
        assert_eq!((s.home(x), s.steals), (Some(1), 1));
        // quem esta rodando em outro processador nunca e roubado
        s.start(x);
        assert_eq!(s.pick_on(0, 0, none), Pick::Idle);
    }

    #[test]
    fn the_interface_runs_on_any_processor_regardless_of_queues() {
        let mut s = Sched::new();
        let bg = s.add(0).unwrap();
        let ui = s.add(0).unwrap();
        s.set_interactive(ui, true);
        let _ = s.pick_on(0, 0, none); // a interface (com a vez) vai para a CPU 0
        s.stop(ui); s.stop(bg);
        s.set_boost(ui, true);
        assert_eq!(s.pick_on(3, 0, none), Pick::Run(ui), "com a vez ganha, roda no primeiro processador livre");
    }

    #[test]
    fn irq_state_counts_quantum_without_mutable_scheduler_access() {
        let irq = SchedulerIrqState::new();
        irq.publish_running(3);
        assert_eq!(irq.current_slot(), Some(3));
        for _ in 0..(DEFAULT_QUANTUM_TICKS - 1) {
            assert!(!irq.on_timer_tick());
        }
        assert_eq!(irq.quantum_left(), 1);
        assert!(irq.on_timer_tick());
        assert!(irq.reschedule_pending());
        assert_eq!(irq.quantum_left(), 0);
        irq.clear_running();
        assert_eq!(irq.current_slot(), None);
        assert!(!irq.reschedule_pending());
    }

    #[test]
    fn reschedule_request_is_consumed_once_at_kernel_boundary() {
        let irq = SchedulerIrqState::new();
        irq.publish_running(2);
        for _ in 0..DEFAULT_QUANTUM_TICKS { irq.on_timer_tick(); }
        assert!(irq.reschedule_pending());
        assert!(irq.take_reschedule_pending());
        assert!(!irq.take_reschedule_pending());
        irq.clear_running();
    }

    #[test]
    fn publishing_new_task_reloads_quantum_and_discards_old_request() {
        let irq = SchedulerIrqState::new();
        irq.publish_running(1);
        for _ in 0..DEFAULT_QUANTUM_TICKS { irq.on_timer_tick(); }
        assert!(irq.take_reschedule_pending());
        irq.publish_running(4);
        assert_eq!(irq.current_slot(), Some(4));
        assert_eq!(irq.quantum_left(), DEFAULT_QUANTUM_TICKS);
        assert!(!irq.reschedule_pending());
        irq.clear_running();
    }

    #[test]
    fn expired_quantum_stays_saturated_without_integer_underflow() {
        let irq = SchedulerIrqState::new();
        irq.publish_running(0);
        // C3.123: o teste antigo esperava `true` desde o primeiro tick (nunca rodou: os testes do kernel no host nao
        // compilavam). O certo: falso ate o quantum vencer e, depois, `true` saturado em todo tick, sem underflow.
        for _ in 0..(DEFAULT_QUANTUM_TICKS - 1) { assert!(!irq.on_timer_tick()); }
        for _ in 0..20 {
            assert!(irq.on_timer_tick());
        }
        assert_eq!(irq.quantum_left(), 0);
        assert!(irq.reschedule_pending());
        assert!(irq.take_reschedule_pending());
        assert!(!irq.take_reschedule_pending());
        irq.clear_running();
    }

    #[test]
    fn context_picker_rotates_between_fresh_and_saved_slots() {
        let mut s = Sched::new();
        let first = s.add(10).unwrap();
        let second = s.add(20).unwrap();
        assert_eq!(s.pick_with_context(0, 0, none, |slot| slot == second),
                   ContextPick::RunFresh(first));
        assert_eq!(s.pick_with_context(0, 0, none, |slot| slot == second),
                   ContextPick::RunSaved(second));
        assert_eq!(s.pick_with_context(0, 0, none, |slot| slot == second),
                   ContextPick::RunFresh(first));
    }

    #[test]
    fn context_picker_keeps_cooperative_path_on_fresh_user_context() {
        let mut s = Sched::new();
        s.add(1).unwrap();
        assert_eq!(
            s.pick_with_context(0, 0, none, |_| false),
            ContextPick::RunFresh(0)
        );
    }

    #[test]
    fn irq_state_does_not_request_reschedule_without_user_task() {
        let irq = SchedulerIrqState::new();
        assert!(!irq.on_timer_tick());
        assert_eq!(irq.current_slot(), None);
        assert!(!irq.reschedule_pending());
        assert_eq!(irq.ticks(), 1);
    }


    #[test]
    fn quantum_expires_after_five_ticks_and_can_be_reloaded() {
        let mut q = QuantumBudget::new();
        for _ in 0..(DEFAULT_QUANTUM_TICKS - 1) { assert!(!q.tick()); }
        assert_eq!(q.remaining(), 1);
        assert!(q.tick());
        assert_eq!(q.remaining(), 0);
        assert!(q.tick(), "quantum expirado permanece expirado ate reset");
        q.reset();
        assert_eq!(q.remaining(), DEFAULT_QUANTUM_TICKS);
        assert!(!q.tick());
    }

    #[test]
    fn empty_scheduler_is_all_done() {
        assert_eq!(Sched::new().pick(0, none), Pick::AllDone);
    }

    #[test]
    fn round_robin_is_fair_and_starts_at_first() {
        let mut s = Sched::new();
        for id in [1, 2, 3] { s.add(id).unwrap(); }
        let order: std::vec::Vec<_> = (0..6).map(|_| match s.pick(0, none) { Pick::Run(i) => i, p => panic!("{p:?}") }).collect();
        assert_eq!(order, [0, 1, 2, 0, 1, 2]);
    }

    #[test]
    fn blocked_task_is_skipped_until_a_message_arrives() {
        let mut s = Sched::new();
        let rm = s.add(1).unwrap();
        let sh = s.add(2).unwrap();
        assert_eq!(s.pick(0, none), Pick::Run(rm));
        s.set(rm, TaskState::WaitRecv); // RM bloqueia sem mensagens
        assert_eq!(s.pick(0, none), Pick::Run(sh));
        // Shell continua pronta: roda de novo, RM segue bloqueado
        assert_eq!(s.pick(0, none), Pick::Run(sh));
        s.set(sh, TaskState::WaitRecv);
        // ninguem pode rodar e ha bloqueados => deadlock
        assert_eq!(s.pick(0, none), Pick::Deadlock);
        // chega mensagem para o endpoint 1: RM acorda
        assert_eq!(s.pick(0, |id| if id == 1 { 1 } else { 0 }), Pick::Run(rm));
        assert_eq!(s.state(rm), TaskState::Ready);
        assert_eq!(s.state(sh), TaskState::WaitRecv, "Shell continua bloqueada (nada para ela)");
    }

    #[test]
    fn deadlock_only_when_nobody_can_run() {
        let mut s = Sched::new();
        let a = s.add(1).unwrap();
        s.set(a, TaskState::WaitRecv);
        assert_eq!(s.pick(0, none), Pick::Deadlock);
        s.set(a, TaskState::Done);
        assert_eq!(s.pick(0, none), Pick::AllDone);
    }

    #[test]
    fn task_without_endpoint_never_wakes() {
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        s.set(a, TaskState::WaitRecv);
        assert_eq!(s.pick(0, |_| 99), Pick::Deadlock);
    }

    #[test]
    fn table_has_a_fixed_capacity() {
        let mut s = Sched::new();
        for _ in 0..MAX_PROCS { assert!(s.add(1).is_some()); }
        assert!(s.add(1).is_none());
    }

    #[test]
    fn synthetic_fault_vectors_do_not_collide_with_cpu_exceptions() {
        assert!(DEADLOCK_VECTOR > 32 && LIVELOCK_VECTOR > 32);
        assert_ne!(DEADLOCK_VECTOR, LIVELOCK_VECTOR);
    }

    #[test]
    fn sleeper_is_skipped_until_its_time_and_then_runs() {
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        let b = s.add(0).unwrap();
        assert_eq!(s.pick(0, none), Pick::Run(a));
        s.sleep_until(a, 100);
        assert_eq!(s.pick(10, none), Pick::Run(b));
        s.sleep_until(b, 50);
        assert_eq!(s.pick(20, none), Pick::Idle, "todos dormem: o kernel espera o relogio");
        assert_eq!(s.pick(49, none), Pick::Idle);
        assert!(!s.woke);
        assert_eq!(s.pick(50, none), Pick::Run(b));
        assert!(s.woke, "acordar por tempo conta como progresso");
        s.sleep_until(b, 150);
        assert_eq!(s.pick(100, none), Pick::Run(a), "a venceu primeiro (100) e b so acorda em 150");
        assert_eq!(s.state(b), TaskState::Sleep);
    }

    #[test]
    fn sleep_zero_is_a_yield_that_keeps_round_robin_fair() {
        let mut s = Sched::new();
        for id in [1, 2] { s.add(id).unwrap(); }
        let mut order = std::vec::Vec::new();
        for _ in 0..4 {
            let Pick::Run(i) = s.pick(0, none) else { panic!() };
            order.push(i);
            s.sleep_until(i, 0);
        }
        assert_eq!(order, [0, 1, 0, 1]);
    }

    #[test]
    fn waiting_for_a_message_while_someone_sleeps_is_idle_not_deadlock() {
        let mut s = Sched::new();
        let rm = s.add(1).unwrap();
        let gui = s.add(2).unwrap();
        s.set(rm, TaskState::WaitRecv);
        s.sleep_until(gui, 10);
        assert_eq!(s.pick(0, none), Pick::Idle, "o dorminhoco ainda pode mandar mensagem");
        // quando o dorminhoco acorda e termina, o que espera mensagem e deadlock de verdade
        assert_eq!(s.pick(10, none), Pick::Run(gui));
        s.set(gui, TaskState::Done);
        assert_eq!(s.pick(10, none), Pick::Deadlock);
    }

    #[test]
    fn message_wakes_receiver_even_while_another_task_sleeps() {
        let mut s = Sched::new();
        let rm = s.add(1).unwrap();
        let gui = s.add(2).unwrap();
        s.set(rm, TaskState::WaitRecv);
        s.sleep_until(gui, 1000);
        assert_eq!(s.pick(5, |id| if id == 1 { 1 } else { 0 }), Pick::Run(rm));
    }

    #[test]
    fn context_selection_distinguishes_fresh_and_saved_tasks() {
        let mut s = Sched::new();
        let a = s.add(1).unwrap();
        let b = s.add(2).unwrap();
        assert_eq!(s.pick_with_context(0, 0, none, |slot| slot == b), ContextPick::RunFresh(a));
        assert_eq!(s.pick_with_context(0, 0, none, |slot| slot == b), ContextPick::RunSaved(b));
    }

    #[test]
    fn context_selection_preserves_idle_deadlock_and_done_states() {
        let mut s = Sched::new();
        assert_eq!(s.pick_with_context(0, 0, none, |_| false), ContextPick::AllDone);
        let a = s.add(1).unwrap();
        s.set(a, TaskState::WaitRecv);
        assert_eq!(s.pick_with_context(0, 0, none, |_| false), ContextPick::Deadlock);
        s.set(a, TaskState::Ready);
        s.sleep_until(a, 100);
        assert_eq!(s.pick_with_context(0, 0, none, |_| false), ContextPick::Idle);
    }


    #[test]
    fn c3123_preemption_only_from_ring3_for_group_tasks_when_the_quantum_expires() {
        assert!(should_preempt(true, true, true, true));
        assert!(!should_preempt(false, true, true, true), "fer.preempt=0");
        assert!(!should_preempt(true, false, true, true), "IRQ no kernel: nunca");
        assert!(!should_preempt(true, true, false, true), "driver de disco (dentro de uma syscall): nunca");
        assert!(!should_preempt(true, true, true, false), "quantum ainda nao venceu");
    }

    #[test]
    fn c3123_quantum_expires_every_two_ticks_and_rearms_on_publish() {
        // C3.130: o relogio e de 1 ms e o quantum de 20 ticks = os mesmos 20 ms
        let irq = SchedulerIrqState::new();
        irq.publish_running(1);
        let first = (1..=100).find(|_| irq.on_timer_tick()).unwrap();
        assert_eq!(first, DEFAULT_QUANTUM_TICKS as usize, "vence no 20o tick (20 ms)");
        assert!(irq.on_timer_tick(), "depois de vencer, cada tick continua pedindo");
        irq.publish_running(1);
        for _ in 0..(DEFAULT_QUANTUM_TICKS - 1) { assert!(!irq.on_timer_tick(), "re-publicar rearma o quantum inteiro"); }
        assert!(irq.on_timer_tick());
        assert_eq!(irq.preemptions(), 0);
        irq.note_preemption();
        assert_eq!(irq.preemptions(), 1);
    }

    #[test]
    fn c3123_watchdog_budget_survives_preemption_and_resets_on_yield() {
        let full = 3000;
        // entra com prazo inteiro, e preemptado 20 ticks depois
        let d = watchdog_deadline(100, full, 0);
        let left = watchdog_left(d, 120);
        assert_eq!(left, full - 20);
        // volta mais tarde: o prazo continua de onde parou (CPU sem ceder a vez), nao reinicia
        assert_eq!(watchdog_deadline(500, full, left), 500 + full - 20);
        // preemptado ja no limite: sobra 1 tick, o watchdog mata na proxima entrada
        assert_eq!(watchdog_left(d, d + 7), 1);
        // cedeu a vez (left = 0): prazo inteiro
        assert_eq!(watchdog_deadline(900, full, 0), 900 + full);
    }

    #[test]
    fn c3129_a_running_task_is_never_picked_twice_and_blocks_deadlock_and_all_done() {
        let mut s = Sched::new();
        s.add(0); s.add(5);
        assert_eq!(s.pick(0, none), Pick::Run(0));
        s.start(0);
        assert_eq!(s.pick(0, none), Pick::Run(1), "o segundo processador pega o outro");
        s.start(1);
        assert_eq!(s.pick(0, none), Pick::Idle, "os dois estao rodando: o terceiro processador espera");
        // 1 bloqueia em recv enquanto 0 roda em outro processador: nao e deadlock (0 pode mandar)
        s.stop(1); s.set(1, TaskState::WaitRecv);
        assert_eq!(s.pick(0, none), Pick::Idle);
        // 0 termina: agora sim, ninguem pode acordar o 1
        s.stop(0); s.set(0, TaskState::Done);
        assert_eq!(s.pick(0, none), Pick::Deadlock);
        s.set(1, TaskState::Done);
        assert_eq!(s.pick(0, none), Pick::AllDone);
        // a mensagem chegou enquanto o dono roda em outro processador: so ele mesmo, ao voltar, o escolhe
        let mut t = Sched::new();
        t.add(7); t.set(0, TaskState::WaitRecv); t.start(0);
        assert_eq!(t.pick(0, |_| 1), Pick::Idle);
        assert!(!t.has_runnable(0, |_| 1), "o unico processo ja esta rodando: ninguem para acordar");
        t.stop(0);
        assert!(t.has_runnable(0, |_| 1) && !t.has_runnable(0, |_| 0), "mensagem esperando = trabalho");
        t.sleep_until(0, 50);
        assert!(!t.has_runnable(49, none) && t.has_runnable(50, none), "sono vencido = trabalho");
    }

    #[test]
    fn c3131_the_interface_jumps_the_queue_when_an_event_wakes_it_but_not_when_it_just_yields() {
        let mut s = Sched::new();
        let gui = s.add(7).unwrap(); let net = s.add(0).unwrap(); let media = s.add(0).unwrap();
        s.set_interactive(gui, true);
        // a GUI esperava mensagem; a rede e a midia estao prontas
        s.set(gui, TaskState::WaitRecv);
        assert_eq!(s.pick(0, none), Pick::Run(net));
        s.start(net);
        assert!(!s.interactive_runnable(0, none));
        assert!(s.interactive_runnable(0, |id| (id == 7) as usize), "mensagem para a GUI: vale tomar o processador");
        assert_eq!(s.pick(0, |id| (id == 7) as usize), Pick::Run(gui), "passa na frente da midia");
        s.start(gui);
        assert_eq!(s.pick(0, none), Pick::Run(media));
        // preemptada (ou so cedeu a vez): perde o "passe" e volta para o rodizio
        s.stop(gui); s.set_boost(gui, false); s.stop(net); s.stop(media);
        assert!(!s.interactive_runnable(0, none), "pronta mas sem o passe: nao toma o processador de ninguem");
        let order: std::vec::Vec<Pick> = (0..3).map(|_| s.pick(0, none)).collect();
        assert!(order.contains(&Pick::Run(net)) && order.contains(&Pick::Run(media)), "sem passe, a GUI divide como os outros: {order:?}");
        // dormiu de verdade: ganha o passe de novo; o relogio sabe quando ela acorda
        s.set_boost(gui, true); s.sleep_until(gui, 30);
        assert_eq!(s.next_wake_interactive(), 30);
        assert!(!s.interactive_runnable(29, none) && s.interactive_runnable(30, none));
        assert_eq!(s.pick(30, none), Pick::Run(gui));
    }

    #[test]
    fn c3130_next_wake_is_the_earliest_sleeper_and_all_finished_waits_for_runners() {
        let mut s = Sched::new();
        assert_eq!(s.next_wake(), u64::MAX);
        s.add(0); s.add(0); s.add(0);
        s.sleep_until(0, 70); s.sleep_until(1, 40);
        assert_eq!(s.next_wake(), 40);
        s.start(2);
        assert!(!s.all_finished());
        s.set(0, TaskState::Done); s.set(1, TaskState::Done); s.set(2, TaskState::Done);
        assert!(!s.all_finished(), "o 2 ainda esta rodando em algum processador");
        s.stop(2);
        assert!(s.all_finished());
        assert_eq!(s.next_wake(), u64::MAX);
        let mut w = Sched::new();
        w.add(0); w.sleep_until(0, 900);
        assert!(w.wake_now(0));
        assert_eq!(w.pick(10, none), Pick::Run(0), "a interrupcao acordou antes do prazo");
        assert!(!w.wake_now(0), "quem nao dorme nao e mexido");
    }

    #[test]
    fn c3123_a_preempted_task_lets_the_others_run_round_robin() {
        // dois processos sempre prontos (ninguem dorme nem bloqueia): a preempcao alterna os dois
        let mut s = Sched::new();
        let (a, b) = (s.add(0).unwrap(), s.add(0).unwrap());
        let mut order = std::vec::Vec::new();
        for _ in 0..6 { if let Pick::Run(i) = s.pick(0, |_| 0) { order.push(i); } }
        assert_eq!(order, [a, b, a, b, a, b]);
        // a GUI dormindo acorda no prazo mesmo com outro processo sempre pronto
        s.sleep_until(a, 50);
        assert_eq!(s.pick(10, |_| 0), Pick::Run(b));
        assert_eq!(s.pick(60, |_| 0), Pick::Run(a));
    }

    #[test]
    fn c3140_priority_precedes_round_robin_but_equal_priority_stays_fair() {
        let mut s = Sched::new();
        let normal = s.add(0).unwrap();
        let high = s.add(0).unwrap();
        assert!(s.set_priority(high, Priority::High));
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(high));
        s.start(high);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(normal));
        assert_eq!(s.priority(high), Some(Priority::High));
        assert_eq!(s.priority(normal), Some(Priority::Normal));
    }

    #[test]
    fn c3140_affinity_pins_work_and_prevents_false_deadlock() {
        let mut s = Sched::new();
        let pinned = s.add(0).unwrap();
        assert!(s.set_affinity(pinned, cpu_mask(2).unwrap()));
        assert_eq!(s.pick_on(0, 0, none), Pick::Idle);
        assert_eq!(s.pick_on(2, 0, none), Pick::Run(pinned));
        assert_eq!(s.affinity(pinned), cpu_mask(2));
    }

    #[test]
    fn c3140_pending_message_on_remote_affinity_cpu_is_not_deadlock() {
        let mut s = Sched::new();
        let task = s.add(9).unwrap();
        assert!(s.set_affinity(task, cpu_mask(3).unwrap()));
        s.set(task, TaskState::WaitRecv);
        assert_eq!(s.pick_on(0, 0, |_| 1), Pick::Idle);
        assert_eq!(s.pick_on(3, 0, |_| 1), Pick::Run(task));
    }

    #[test]
    fn c3140_affinity_change_invalidates_old_home_and_allows_migration() {
        let mut s = Sched::new();
        let task = s.add(0).unwrap();
        assert_eq!(s.pick_on(2, 0, none), Pick::Run(task));
        s.stop(task);
        assert_eq!(s.home(task), Some(2));
        assert!(s.set_affinity(task, cpu_mask(1).unwrap()));
        assert_eq!(s.home(task), None);
        assert_eq!(s.pick_on(1, 0, none), Pick::Run(task));
        assert_eq!(s.migrations(), 0);
    }

    #[test]
    fn c3140_dispatch_and_steal_metrics_are_counted() {
        let mut s = Sched::new();
        let task = s.add(0).unwrap();
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(task));
        s.stop(task);
        assert_eq!(s.pick_on(1, 0, none), Pick::Run(task));
        assert_eq!(s.dispatches(0), Some(1));
        assert_eq!(s.dispatches(1), Some(1));
        assert_eq!(s.migrations(), 1);
        assert_eq!(s.steals, 1);
    }

    #[test]
    fn c229_wakeups_name_the_cpus_that_can_run_the_work() {
        let mut s = Sched::new();
        let audio = s.add(1).unwrap();
        let ui = s.add(2).unwrap();
        assert!(s.set_affinity(audio, cpu_mask(3).unwrap()));
        s.sleep_until(audio, 100);
        s.sleep_until(ui, 500);
        assert_eq!(s.next_wake(), 100);
        assert_eq!(s.next_wake_cpus(), cpu_mask(3).unwrap(), "o primeiro a acordar so roda no processador 3");
        assert_eq!(s.runnable_cpus(50, |_| 0, 0), 0, "ninguem pronto ainda");
        assert_eq!(s.runnable_cpus(100, |_| 0, 0), cpu_mask(3).unwrap(), "venceu: acorda o 3, nao o ocioso de menor numero");
        assert_eq!(s.runnable_cpus(600, |_| 0, 0), u32::MAX, "a interface roda em qualquer um");
        let eps = s.endpoint_cpus();
        assert_eq!(eps[1], cpu_mask(3).unwrap());
        assert_eq!(eps[2], u32::MAX);
    }

    #[test]
    fn c3140_rejects_empty_affinity_and_free_slots() {
        let mut s = Sched::new();
        assert!(!s.set_affinity(0, 0));
        let task = s.add(0).unwrap();
        assert!(!s.set_affinity(task, 0));
        assert!(!s.set_priority(MAX_PROCS, Priority::High));
        assert_eq!(cpu_mask(MAX_CPUS), None);
    }


    #[test]
    fn c3143_ipc_wait_queue_wakes_when_endpoint_receives_message() {
        let mut s = Sched::new();
        let slot = s.add(17).unwrap();
        assert!(s.block_on_wait_queue(slot, 17));
        assert_eq!(s.state(slot), TaskState::WaitQueue);
        assert_eq!(s.pick(0, |_| 0), Pick::Deadlock);
        assert_eq!(s.state(slot), TaskState::WaitQueue);
        assert_eq!(s.pick(1, |id| if id == 17 { 1 } else { 0 }), Pick::Run(slot));
        assert_eq!(s.state(slot), TaskState::Ready);
        assert_eq!(s.wait_queue_id(slot), None);
    }

    #[test]
    fn c3143_non_ipc_wait_queue_requires_explicit_wake() {
        let mut s = Sched::new();
        let slot = s.add(17).unwrap();
        assert!(s.block_on_wait_queue(slot, 99));
        assert_eq!(s.pick(0, |_| 100), Pick::Idle);
        assert_eq!(s.state(slot), TaskState::WaitQueue);
        assert!(s.wake_waiter(slot));
        assert_eq!(s.state(slot), TaskState::Ready);
    }

    #[test]
    fn c3142_wait_queue_blocks_until_explicit_wake() {
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        assert!(s.block_on_wait_queue(a, 77));
        assert_eq!(s.state(a), TaskState::WaitQueue);
        assert_eq!(s.wait_queue_id(a), Some(77));
        assert_eq!(s.pick(0, none), Pick::Idle, "fila externa nao e deadlock");
        assert!(s.wake_waiter(a));
        assert_eq!(s.state(a), TaskState::Ready);
        assert_eq!(s.wait_queue_id(a), None);
        assert_eq!(s.pick(0, none), Pick::Run(a));
    }

    #[test]
    fn c3142_wait_queue_rejects_invalid_and_duplicate_wake() {
        let mut s = Sched::new();
        assert!(!s.block_on_wait_queue(MAX_PROCS, 1));
        let a = s.add(0).unwrap();
        assert!(!s.block_on_wait_queue(a, 0));
        assert!(s.block_on_wait_queue(a, 9));
        assert!(s.wake_waiter(a));
        assert!(!s.wake_waiter(a));
    }


    #[test]
    fn c3144_wake_queue_releases_all_joiners_fifo_independent() {
        let mut s = Sched::new();
        let a = s.add(1).unwrap();
        let b = s.add(1).unwrap();
        let c = s.add(1).unwrap();
        let q = 0x8000_0123;
        assert!(s.block_on_wait_queue(a, q));
        assert!(s.block_on_wait_queue(b, q));
        assert!(s.block_on_wait_queue(c, q + 1));
        assert_eq!(s.wake_queue(q), 2);
        assert_eq!(s.state(a), TaskState::Ready);
        assert_eq!(s.state(b), TaskState::Ready);
        assert_eq!(s.state(c), TaskState::WaitQueue);
        assert_eq!(s.wake_queue(q), 0);
    }


    #[test]
    fn c3149_ipc_wake_does_not_count_as_external_progress() {
        let mut s = Sched::new();
        let a = s.add(1).unwrap();
        let b = s.add(2).unwrap();
        assert!(s.block_on_wait_queue(a, 1));
        let before = s.progress_epoch();
        assert_eq!(s.pick_on(0, 0, |id| if id == 1 { 1 } else { 0 }), Pick::Run(a));
        assert_eq!(s.progress_epoch(), before, "mensagem IPC nao deve zerar o limite de ping-pong");
        assert_eq!(s.state(b), TaskState::Ready);
    }

    #[test]
    fn c3149_timer_and_io_wake_count_as_progress() {
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        s.sleep_until(a, 10);
        let before = s.progress_epoch();
        assert_eq!(s.pick_on(0, 10, none), Pick::Run(a));
        assert_eq!(s.progress_epoch(), before.wrapping_add(1));
        assert!(s.block_on_wait_queue(a, 0x1234));
        let before = s.progress_epoch();
        assert!(s.wake_waiter(a));
        assert_eq!(s.progress_epoch(), before.wrapping_add(1));
    }


    // ───── C3.174: politica BeOS ─────
    /// Roda `n` quanta de `q` us: escolhe, conta o tempo e devolve quantas vezes cada slot rodou.
    fn simulate(s: &mut Sched, n: usize, q: u64) -> [u32; MAX_PROCS] {
        let mut runs = [0u32; MAX_PROCS];
        for _ in 0..n {
            if let Pick::Run(i) = s.pick_on(0, 0, none) { s.start(i); s.account(i, q); s.stop(i); runs[i] += 1; }
        }
        runs
    }

    #[test]
    fn c3174_weights_follow_the_beos_scale_and_never_reach_zero() {
        assert_eq!(weight(B_NORMAL_PRIORITY), 1024);
        assert!(weight(B_DISPLAY_PRIORITY) > 3 * 1024 && weight(B_DISPLAY_PRIORITY) < 4 * 1024, "15 ~ 3x o normal");
        assert!(weight(B_URGENT_DISPLAY_PRIORITY) > 9 * 1024, "20 ~ 9x o normal");
        assert!(weight(B_LOWEST_ACTIVE_PRIORITY) >= 1 && weight(B_LOWEST_ACTIVE_PRIORITY) < weight(B_LOW_PRIORITY));
        assert_eq!(Priority::High.be(), B_URGENT_DISPLAY_PRIORITY);
        assert_eq!(Priority::from_be(B_DISPLAY_PRIORITY), Priority::High);
        assert_eq!(Priority::from_be(B_URGENT_PRIORITY), Priority::Realtime);
    }

    #[test]
    fn c3174_time_sharing_is_proportional_and_starvation_free() {
        let mut s = Sched::new();
        let (low, normal, display) = (s.add(0).unwrap(), s.add(0).unwrap(), s.add(0).unwrap());
        assert!(s.set_be_priority(low, B_LOW_PRIORITY));
        assert!(s.set_be_priority(display, B_DISPLAY_PRIORITY));
        let r = simulate(&mut s, 3000, 1000);
        // pesos: 5 -> ~336, 10 -> 1024, 15 -> ~3125: a CPU segue a mesma proporcao
        let (rl, rn, rd) = (r[low] as f64, r[normal] as f64, r[display] as f64);
        assert!(rl > 0.0, "a de prioridade baixa tambem roda (no BeOS podia passar fome)");
        assert!((rn / rl - 1024.0 / weight(B_LOW_PRIORITY) as f64).abs() < 0.5, "normal/baixa = {}", rn / rl);
        assert!((rd / rn - weight(B_DISPLAY_PRIORITY) as f64 / 1024.0).abs() < 0.5, "display/normal = {}", rd / rn);
    }

    #[test]
    fn c3174_real_time_preempts_everything_strictly_and_idle_class_waits_for_nothing_else() {
        let mut s = Sched::new();
        let (bg, gui, rt_lo, rt_hi) = (s.add(0).unwrap(), s.add(0).unwrap(), s.add(0).unwrap(), s.add(0).unwrap());
        s.set_be_priority(bg, B_IDLE_PRIORITY);
        s.set_interactive(gui, true);
        s.set_boost(gui, true);
        s.set_be_priority(rt_lo, B_REAL_TIME_DISPLAY_PRIORITY);
        s.set_be_priority(rt_hi, B_REAL_TIME_PRIORITY);
        let r = simulate(&mut s, 10, 1000);
        assert_eq!((r[rt_hi], r[rt_lo], r[gui], r[bg]), (10, 0, 0, 0), "tempo real e estrito, inclusive sobre a interface");
        s.sleep_until(rt_hi, 100);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(rt_lo));
        s.sleep_until(rt_lo, 100);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(gui), "a interface com a vez vem antes do tempo compartilhado");
        s.set_boost(gui, false);
        s.set_be_priority(gui, B_NORMAL_PRIORITY);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(gui));
        s.sleep_until(gui, 100);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(bg), "o fundo so roda quando nada mais pode");
        assert_eq!(s.pick_on(0, 150, none), Pick::Run(rt_hi), "ao acordar, o tempo real volta na frente");
    }

    #[test]
    fn c3174_inherited_priority_lifts_a_mutex_holder_into_real_time() {
        let mut s = Sched::new();
        let (holder, other) = (s.add(0).unwrap(), s.add(0).unwrap());
        s.set_be_priority(holder, B_LOW_PRIORITY);
        s.set_be_priority(other, B_URGENT_DISPLAY_PRIORITY);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(other));
        s.set_inherited(holder, B_URGENT_PRIORITY);
        assert_eq!(s.effective(holder), B_URGENT_PRIORITY);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(holder), "o dono do mutex roda para liberar quem espera");
        s.set_inherited(holder, 0);
        assert_eq!(s.effective(holder), B_LOW_PRIORITY);
        assert_eq!(s.be_priority(holder), Some(B_LOW_PRIORITY));
        assert!(!s.set_be_priority(MAX_PROCS, 5));
        s.set_be_priority(other, 250);
        assert_eq!(s.be_priority(other), Some(B_MAX_PRIORITY), "cortado em 120");
    }

    #[test]
    fn c3174_timed_wait_queue_wakes_at_the_deadline_or_earlier_by_event() {
        let mut s = Sched::new();
        let (a, b) = (s.add(0).unwrap(), s.add(0).unwrap());
        assert!(s.block_on_wait_queue_until(a, 0x4B53_0001, 50));
        assert!(s.block_on_wait_queue_until(b, 0x4B53_0001, 80));
        assert_eq!(s.next_wake(), 50, "o prazo acorda um processador ocioso");
        assert_eq!(s.pick_on(0, 40, none), Pick::Idle, "esperando com prazo nao e deadlock");
        assert_eq!(s.pick_on(0, 50, none), Pick::Run(a));
        assert!(s.wake_waiter(b), "evento antes do prazo");
        assert_eq!(s.wait_queue_id(b), None);
        assert!(!s.has_runnable(0, none) || s.state(b) == TaskState::Ready);
    }

    #[test]
    fn c3174_a_long_sleeper_comes_back_quickly_but_cannot_monopolize_the_cpu() {
        let mut s = Sched::new();
        let (busy, sleeper) = (s.add(0).unwrap(), s.add(0).unwrap());
        s.sleep_until(sleeper, 1_000_000);
        let _ = simulate(&mut s, 500, 1000); // 0,5 s so da `busy`
        assert!(s.vruntime(busy) >= 400_000);
        s.wake_now(sleeper);
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(sleeper), "acordou: roda logo");
        s.start(sleeper); s.account(sleeper, 1000); s.stop(sleeper);
        let r = simulate(&mut s, 20, 1000);
        assert!(r[busy] >= 8, "o credito do sono e limitado: a outra volta a dividir a CPU ({:?})", &r[..2]);
    }


    /// C3.191: quem terminou de vez devolve a entrada; antes ficava `Done` e a tabela acabava depois de 32 mortes.
    #[test]
    fn c3191_finished_entries_go_back_to_the_table() {
        let mut s = Sched::new();
        for _ in 0..MAX_PROCS { assert!(s.add(7).is_some()); }
        assert!(!s.has_free());
        // 100 processos nascendo e morrendo na mesma entrada (abrir/fechar apps, diagnosticos do Wi-Fi)
        for n in 0..100u32 {
            s.set(5, TaskState::Done);
            assert!(s.add(9).is_none(), "Done ainda ocupa a entrada ({n})");
            assert!(s.release(5));
            assert!(s.has_free());
            assert_eq!(s.add(10 + n), Some(5), "a entrada devolvida e reaproveitada");
            assert_eq!(s.ipc_endpoint(5), Some(10 + n));
            assert_eq!(s.state(5), TaskState::Ready);
        }
        // quem roda num processador nao e devolvido
        s.start(6);
        assert!(!s.release(6));
        s.stop(6);
        assert!(s.release(6));
        // a entrada devolvida nao herda nada do morto (interativo, prazo, fila)
        assert_eq!(s.add(4), Some(6));
        s.set_interactive(6, true);
        assert!(s.block_on_wait_queue_until(6, 77, 50));
        assert!(s.release(6));
        assert_eq!(s.add(3), Some(6));
        assert!(!s.is_interactive(6));
        assert_eq!(s.wait_queue_id(6), None);
        assert_eq!(s.next_wake(), u64::MAX, "nenhum prazo antigo acorda processadores");
    }

    /// C3.191: o `recv` bloqueante espera na WaitQueue do proprio endpoint (C3.143). Com mensagem na fila, isso e
    /// trabalho: `has_runnable` (o `sleep(0)` cede a vez, um ocioso e acordado) e `interactive_runnable` precisam ver.
    #[test]
    fn c3191_message_for_a_paused_app_counts_as_work() {
        let mut s = Sched::new();
        let gui = s.add(2).unwrap();
        let app = s.add(5).unwrap();
        s.set_interactive(gui, true);
        s.sleep_until(gui, 1_000);
        assert!(s.block_on_wait_queue(app, 5), "app pausado: recv bloqueante no endpoint 5");
        let empty = |_: TaskId| 0usize;
        let for_app = |id: TaskId| usize::from(id == 5);
        assert!(!s.has_runnable(0, empty), "fila vazia: nada a fazer");
        assert!(s.has_runnable(0, for_app), "a interface mandou 'visivel': o app tem trabalho");
        // a espera por outra fila (join, driver) continua nao contando so por haver mensagem
        let other = s.add(6).unwrap();
        assert!(s.block_on_wait_queue(other, 0x8000_0001));
        assert!(!s.has_runnable(0, |id: TaskId| usize::from(id == 6)));
        // a interface esperando mensagem no proprio endpoint tambem toma o processador quando ela chega
        s.set_boost(gui, true);
        assert!(s.block_on_wait_queue(gui, 2));
        assert!(!s.interactive_runnable(0, empty));
        assert!(s.interactive_runnable(0, |id: TaskId| usize::from(id == 2)));
        // e o escalonador de fato escolhe quem tem mensagem
        assert_eq!(s.pick(0, for_app), Pick::Run(app));
    }

    /// C3.191: enderecos em rodizio: o do processo que acabou de morrer nao vai logo para o proximo.
    #[test]
    fn c3191_endpoints_are_handed_out_round_robin() {
        fn give(used: &mut [bool; 32], start: u32) -> Option<u32> {
            next_free_endpoint(start, |id| if used[id as usize] { false } else { used[id as usize] = true; true })
        }
        let mut used = [false; 32];
        used[3] = true; used[4] = true;
        assert_eq!(give(&mut used, 3), Some(5));
        assert_eq!(give(&mut used, 6), Some(6));
        // morre o 5; o proximo comeca depois do ultimo dado (7), nao no 5
        used[5] = false;
        assert_eq!(give(&mut used, 7), Some(7));
        // fim da faixa: volta ao comeco, pula 1 e 2 (Root Manager, interface)
        assert_eq!(give(&mut used, 31), Some(31));
        assert_eq!(give(&mut used, 32), Some(5), "32 nao existe: recomeca em 3 e acha o 5 livre");
        assert_eq!(next_free_endpoint(0, |id| id == 3 || id == 4), Some(3));
        assert_eq!(next_free_endpoint(9, |_| false), None, "tudo ocupado: EAGAIN");
        let mut seen = 0u32;
        let _ = next_free_endpoint(3, |id| { assert!((3..32).contains(&id)); seen += 1; false });
        assert_eq!(seen, 29, "cada endereco 3..31 e tentado uma vez");
    }

    // ---- C16: ligacao com os modelos C3 (policy/thread) e C7 (timer/ready_queue/preemption) ----

    #[test]
    fn c16_engine_parameters_are_the_model_types() {
        assert_eq!(ENGINE_CLOCK.frequency_hz(), 1000);
        assert_eq!(ENGINE_CLOCK.quantum_ticks(), DEFAULT_QUANTUM_TICKS as u64);
        assert_eq!(ENGINE_TIME_SLICE, TimeSliceNs(20_000_000));
        assert!(ENGINE_TIME_SLICE.is_valid());
        assert_eq!(ENGINE_POLICY, SchedulerPolicy::Priority);
        assert_eq!(QuantumBudget::new().clock(), &ENGINE_CLOCK);
    }

    #[test]
    fn c16_quantum_budget_follows_scheduler_clock() {
        let mut q = QuantumBudget::new();
        let mut c = ENGINE_CLOCK;
        for _ in 0..DEFAULT_QUANTUM_TICKS - 1 {
            assert_eq!(q.tick(), c.on_tick());
            assert_eq!(q.remaining() as u64, c.remaining_ticks());
        }
        assert!(q.tick() && c.on_tick());
    }

    #[test]
    fn c16_task_states_map_to_model_thread_states() {
        assert_eq!(model_thread_state(TaskState::Free), None);
        assert_eq!(model_thread_state(TaskState::Ready), Some(ThreadState::Ready));
        assert_eq!(model_thread_state(TaskState::WaitRecv), Some(ThreadState::Blocked));
        assert_eq!(model_thread_state(TaskState::WaitQueue), Some(ThreadState::Blocked));
        assert_eq!(model_thread_state(TaskState::Sleep), Some(ThreadState::Sleeping));
        assert_eq!(model_thread_state(TaskState::Done), Some(ThreadState::Terminated));
        let mut s = Sched::new();
        let a = s.add(0).unwrap();
        let b = s.add(0).unwrap();
        s.start(a);
        s.set(b, TaskState::Sleep);
        assert_eq!(s.thread_state(a), Some(ThreadState::Running));
        assert_eq!(s.thread_state(b), Some(ThreadState::Sleeping));
        assert_eq!(s.thread_state(5), None);
        let census = s.model_census();
        assert_eq!((census[ThreadState::Running as usize], census[ThreadState::Sleeping as usize]), (1, 1));
        assert!(s.set_be_priority(b, B_URGENT_DISPLAY_PRIORITY));
        assert!(s.set_affinity(b, 0b10));
        let info = s.thread_info(b).unwrap();
        assert_eq!((info.id, info.state, info.priority, info.affinity_mask), (ModelThreadId(b as u64), ThreadState::Sleeping as u32, B_URGENT_DISPLAY_PRIORITY, 0b10));
    }

    #[test]
    fn c16_ready_queue_snapshot_matches_pick_order() {
        let mut s = Sched::new();
        let slots: Vec<usize> = (0..4).map(|_| s.add(0).unwrap()).collect();
        s.set(slots[2], TaskState::WaitRecv);
        s.pause_slots(1 << slots[3]);
        let mut q = s.ready_queue(0);
        assert_eq!(q.len(), 2);
        let first = q.pop_front().unwrap();
        assert_eq!(s.pick_on(0, 0, none), Pick::Run(first.0 as usize));
        // o escolhido ja nao esta na fila do modelo quando roda
        s.start(first.0 as usize);
        let q2 = s.ready_queue(0);
        assert!(!q2.contains(first) && q2.len() == 1);
    }

    #[test]
    fn c16_irq_tick_request_is_model_preemption_request() {
        let irq = SchedulerIrqState::new();
        assert_eq!(irq.tick_request(), PreemptionRequest::None);
        irq.publish_running(1);
        for _ in 0..DEFAULT_QUANTUM_TICKS - 1 { assert_eq!(irq.tick_request(), PreemptionRequest::None); }
        assert!(irq.tick_request().is_reschedule());
    }
}
