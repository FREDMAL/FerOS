//! Execução do grupo de processos: `run_group`, classes de prioridade, laço de cada CPU (`ap_main`,
//! `group_step`), trabalhador do VFS, `run_slot` e `run_user_program`.

use super::*;

/// Cria os processos de `specs` (cada um com PML4, descritores e capabilities proprios) e
/// os executa cooperativamente ate todos terminarem, morrerem ou ficarem em deadlock.
pub fn run_group(specs: &[Spawn]) -> Result<GroupResult, VfsError> {
    if specs.is_empty() || specs.len() > MAX_PROCESSES { return Err(VfsError::InvalidArgument); }
    for (i, a) in specs.iter().enumerate() {
        if a.ipc_id >= 32 || (a.ipc_id != 0 && specs[..i].iter().any(|b| b.ipc_id == a.ipc_id)) {
            return Err(VfsError::InvalidArgument);
        }
    }
    let (blob_start, blob_end) = mm::user_blob_range();
    let kroot = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(arch::KERNEL_CR3)) };
    let g = unsafe { GROUP.get() };
    assert!(!g.active, "grupo dentro de grupo");
    *g = Group::new();
    g.progress_epoch = g.sched.progress_epoch();

    for (slot, sp) in specs.iter().enumerate() {
        // (raiz, rip inicial, rsp inicial, watchdog em ticks)
        let built: Result<(u64, u64, u64, u64), VfsError> = match sp.image {
            None => {
                let off = (sp.entry as u64).wrapping_sub(blob_start);
                if off >= blob_end - blob_start { Err(VfsError::InvalidArgument) }
                else { build_address_space(&mut KernelFrames, kroot, user_blob()).map(|root| (root, USER_CODE + off, USER_STACK_TOP, WATCHDOG_TICKS)) }
            }
            Some(bytes) => image::parse(bytes).map_err(|_| VfsError::InvalidArgument).and_then(|img| {
                let fb = if sp.caps & CAP_FB != 0 { framebuffer() } else { None };
                build_image_space(&mut KernelFrames, kroot, &img, fb.as_ref()).map(|root| (root, img.entry, image::STACK_TOP, GUI_WATCHDOG_TICKS))
            }),
        };
        let registered = built.and_then(|b| {
            if sp.ipc_id != 0 && IPC.register(sp.ipc_id).is_err() {
                destroy_user_space(&mut KernelFrames, b.0);
                return Err(VfsError::NoMemory);
            }
            Ok(b)
        });
        match registered {
            Ok((root, rip, rsp, wd)) => {
                let pid = unsafe { let n = NEXT_PID.get(); let p = *n; *n += 1; p };
                let mut proc = Process::new(pid, sp.name, root);
                proc.caps = sp.caps; proc.ipc_id = sp.ipc_id; proc.send_mask = sp.send_mask;
                proc.watchdog_ticks = wd;
                proc.ctx = UserCtx::fresh(rip, rsp);
                unsafe { PROCS.get()[slot] = Some(proc); }
                KILL_REQ[slot].store(0, Ordering::Relaxed);
                assert_eq!(g.sched.add(sp.ipc_id), Some(slot));
                g.sched.set_interactive(slot, sp.caps & CAP_FB != 0); // C3.131
            }
            Err(e) => {
                for k in 0..slot { reap(k, RunResult::Faulted(0)); } // desfaz o que ja foi criado
                return Err(e);
            }
        }
    }

    // C3.129: publica o grupo e acorda os outros processadores; todos (o BSP tambem) rodam `group_step`.
    g.active = true;
    GROUP_ACTIVE.store(true, Ordering::Release);
    crate::arch::x86_64::smp_hw::kick_idle();
    let mut last_stats = now_ms();
    let mut limit_at = match GROUP_LIMIT_MS.load(Ordering::Relaxed) { 0 => u64::MAX, ms => now_ms() + ms };
    loop {
        // C27.4: grupo de autoteste que passou do prazo: encerra todos (e insiste a cada 100 ms ate o ultimo sair)
        if now_ms() >= limit_at {
            kprintln!("[SCHED] grupo de autoteste passou de {} ms: encerrado", GROUP_LIMIT_MS.load(Ordering::Relaxed));
            limit_at = now_ms() + 100;
            let g = unsafe { GROUP.get() };
            for k in 0..MAX_PROCS {
                if g.sched.state(k) != TaskState::Done && g.sched.state(k) != TaskState::Free { kill_or_request(g, k, LIVELOCK_VECTOR); }
            }
            publish_next_wake();
            crate::arch::x86_64::smp_hw::kick_idle();
        }
        // C3.131: uma linha de diagnostico a cada 30 s (o grupo da GUI so termina no desligar)
        if now_ms().saturating_sub(last_stats) >= 30_000 { last_stats = now_ms(); smp_stats_line(); model_stats_line(); super::platform::stray_line(); }
        match group_step() {
            Step::Done => break,
            Step::Idle => {
                // Todos dormem ou rodam em outro processador: espera o proximo tick do PIT ou um "acorde" (e drena o 8042).
                pump_input();
                idle_wait();
            }
            Step::Ran => {}
        }
    }
    let g = unsafe { GROUP.get() };
    g.active = false;
    STEALS_DONE.fetch_add(core::mem::take(&mut g.sched.steals), Ordering::Relaxed);
    model_stats_line();
    GROUP_ACTIVE.store(false, Ordering::Release);
    smp_stats_line();
    Ok(g.out)
}

/// C27.4: prazo (ms) de um grupo inteiro; 0 = sem prazo (a interface). So os autotestes o usam. O teto de trocas de
/// contexto (`MAX_SWITCHES`) zera a cada preempcao, e com varios processadores e o relogio sob demanda o teste do
/// ping-pong infinito podia nunca chegar nele: o boot ficava em 0% para sempre (visto no QEMU com 4 processadores).
pub static GROUP_LIMIT_MS: AtomicU64 = AtomicU64::new(0);

/// C3.129: o grupo de processos em execucao, compartilhado por todos os processadores (so com a trava global).
pub(super) struct Group {
    pub(super) active: bool,
    pub(super) sched: Sched,
    pub(super) out: GroupResult,
    /// Teto de trocas sem progresso (livelock), contado por todos os processadores juntos.
    pub(super) switches: u32,
    /// Ultima geração de progresso externo observada pelo detector de livelock.
    pub(super) progress_epoch: u64,
    /// C3.123: com preempcao a cada ~20 ms, as linhas de diagnostico de entrada/retorno de Ring 3 so saem nas primeiras
    /// entradas de cada processo (e em retornos fora do comum), senao a serial vira o gargalo.
    pub(super) entries: [u32; MAX_PROCS],
}
impl Group {
    const fn new() -> Self { Self { active: false, sched: Sched::new(), out: [None; MAX_PROCS], switches: 0, progress_epoch: 0, entries: [0; MAX_PROCS] } }
}
pub(super) static GROUP: Global<Group> = Global::new(Group::new());
/// Copia sem trava de `GROUP.active`, para um AP ocioso decidir se vale pegar a trava.
pub(super) static GROUP_ACTIVE: AtomicBool = AtomicBool::new(false);
/// C3.130: ms do primeiro dorminhoco do grupo (copia sem trava de `Sched::next_wake`, lida pelo tick do PIT).
pub(super) static NEXT_WAKE_MS: AtomicU64 = AtomicU64::new(u64::MAX);
/// C3.131: o mesmo, so para a interface (interativo com a vez ganha): o tick toma um processador para ela na hora.
pub(super) static NEXT_WAKE_IA_MS: AtomicU64 = AtomicU64::new(u64::MAX);
/// C22.9: processadores em que quem acorda em `NEXT_WAKE_MS` pode rodar (o disparo acorda um deles; 0 = qualquer).
pub(super) static NEXT_WAKE_CPUS: AtomicU32 = AtomicU32::new(0);
/// C22.9: por endpoint, os processadores de quem o atende (o envio sem trava acorda um deles; 0 = qualquer).
pub(super) static EP_CPUS: [AtomicU32; 32] = [const { AtomicU32::new(0) }; 32];
/// C3.131: classe do que cada processador roda agora (0 nada, 1 processo de fundo, 2 interface) e pedido de preempcao.
pub(super) const CLASS_NORMAL: u8 = 1;
pub(super) const CLASS_INTERACTIVE: u8 = 2;
pub(super) static RUN_CLASS: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];
pub(super) static PREEMPT_REQ: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// C3.174: prioridade efetiva (escala do BeOS) do que cada processador roda agora (0 = nada do grupo).
pub(super) static RUN_PRIO: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];
/// C3.174: o pedido de preempcao deste processador veio de uma thread de prioridade maior (vale ate sobre a interface).
pub(super) static PRIO_PREEMPT: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// C3.174: preempcao pedida para este processador e aceita pela classe do que roda (interface so cede a prioridade maior).
pub(super) fn preempt_wanted(me: usize) -> bool {
    PREEMPT_REQ[me].load(Ordering::Acquire) && (RUN_CLASS[me].load(Ordering::Acquire) == CLASS_NORMAL || PRIO_PREEMPT[me].load(Ordering::Acquire))
}

/// C3.174: uma thread de prioridade `p` ficou pronta. Acorda um processador ocioso ou, se todos estao ocupados, pede
/// a preempcao do que roda a MENOR prioridade (se ela for menor que `p`). Tempo real passa na frente de qualquer um.
pub(super) fn make_room_for_priority(p: u8) {
    if !PREEMPT_ENABLED.load(Ordering::Relaxed) { return; }
    // C22.9: só os processadores em que a thread que acordou pode rodar (afinidade)
    let mask = {
        let g = unsafe { GROUP.get() };
        let m = if g.active { g.sched.runnable_cpus(now_ms(), |id| IPC.pending(id).unwrap_or(0), p) } else { 0 };
        if m == 0 { u32::MAX } else { m }
    };
    let me = arch::cpu();
    if crate::arch::x86_64::smp_hw::idle_mask() & mask & !(1 << me) != 0 { crate::arch::x86_64::smp_hw::kick_mask(mask); return; }
    let mut best: Option<(usize, u8)> = None;
    for c in 0..crate::arch::x86_64::smp_hw::online() {
        if mask & (1 << c) == 0 || RUN_CLASS[c].load(Ordering::Acquire) == 0 { continue; }
        let rp = RUN_PRIO[c].load(Ordering::Acquire);
        if rp < p && best.is_none_or(|(_, b)| rp < b) { best = Some((c, rp)); }
    }
    if let Some((c, _)) = best {
        PRIO_PREEMPT[c].store(true, Ordering::Release);
        if !PREEMPT_REQ[c].swap(true, Ordering::AcqRel) && c != me { crate::arch::x86_64::smp_hw::kick_cpu(c); }
    }
}
/// C3.131: quantas vezes a interface tomou o processador de um processo de fundo (diagnostico).
pub(super) static IA_PREEMPTS: AtomicU64 = AtomicU64::new(0);

/// C3.131: a interface ficou pronta: um processador ocioso a pega; sem ocioso, um processador rodando processo de fundo
/// e preemptado agora (IPI; o proprio, no tick ou na volta da syscall), em vez de ela esperar ate 20 ms de quantum.
/// So atomicos: chamavel da IRQ.
pub(super) fn make_room_for_interactive() {
    if !PREEMPT_ENABLED.load(Ordering::Relaxed) { return; }
    if crate::arch::x86_64::smp_hw::any_idle() { crate::arch::x86_64::smp_hw::wake_for_timer(); return; }
    if (0..crate::arch::x86_64::smp_hw::online()).any(|c| RUN_CLASS[c].load(Ordering::Acquire) == CLASS_INTERACTIVE) { return; } // ja esta rodando
    let me = arch::cpu();
    // C3.174: a interface nunca toma o processador de uma thread de tempo real
    let normal = |c: usize| RUN_CLASS[c].load(Ordering::Acquire) == CLASS_NORMAL && RUN_PRIO[c].load(Ordering::Acquire) < crate::sched::engine::B_FIRST_REAL_TIME_PRIORITY;
    let pick = if normal(me) { Some(me) } else { (0..crate::arch::x86_64::smp_hw::online()).find(|&c| normal(c)) };
    if let Some(c) = pick {
        if !PREEMPT_REQ[c].swap(true, Ordering::AcqRel) && c != me { crate::arch::x86_64::smp_hw::kick_cpu(c); }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step { Ran, Idle, Done }

/// Solta a trava global e dorme no `hlt` ate ser acordado de proposito; volta com a trava.
/// C3.130: o ocioso nao consulta a tabela a cada tick (com o relogio a 1000 Hz isso seria a trava global disputada 1000
/// vezes por segundo por processador). Quem cria trabalho manda um "acorde"; o tick do PIT acorda um ocioso quando um
/// dorminhoco vence (`NEXT_WAKE_MS`). O BSP ainda confere a cada 10 ms (drena o 8042, fim de grupo). O AP desliga o
/// timer da APIC enquanto dorme.
/// C22.9: ciclos de TSC que cada processador passou ocioso (no `hlt`), para o Monitor mostrar a carga de verdade.
pub static IDLE_TSC: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];

pub(super) fn idle_wait() {
    let me = arch::cpu();
    let tsc0 = unsafe { core::arch::x86_64::_rdtsc() };
    crate::arch::x86_64::smp_hw::set_idle(me, true);
    let d = BKL.release_all(me);
    crate::arch::x86_64::smp_hw::ap_timer(false);
    let t0 = ticks();
    loop {
        arm_timer(); // C3.133: o disparo do proximo evento (sem tique fixo)
        // C22.9: MWAIT no C-state fundo (ou `hlt`), acordado pela interrupção ou por quem escrever no "acorde" deste
        super::cidle::idle(crate::arch::x86_64::smp_hw::kicked_addr(me));
        // C25: conta a acordada (o Monitor mostra por segundo) e aplica a preferência de energia nova, se mudou
        super::energy::note_wake(me);
        super::cpufreq::reapply_if_changed();
        if crate::arch::x86_64::smp_hw::take_kicked(me) { break; }
        if me == 0 && ticks().wrapping_sub(t0) >= super::energy::bsp_period_ms(true) * TIMER_HZ as u64 / 1000 { break; }
    }
    BKL.restore(me, d);
    crate::arch::x86_64::smp_hw::set_idle(me, false);
    IDLE_TSC[me].fetch_add(unsafe { core::arch::x86_64::_rdtsc() }.wrapping_sub(tsc0), Ordering::Relaxed);
}

/// C3.130: publica sem trava o proximo despertar do grupo (para o tick do PIT).
pub(super) fn publish_next_wake() {
    let g = unsafe { GROUP.get() };
    NEXT_WAKE_MS.store(if g.active { g.sched.next_wake() } else { u64::MAX }, Ordering::Release);
    NEXT_WAKE_IA_MS.store(if g.active { g.sched.next_wake_interactive() } else { u64::MAX }, Ordering::Release);
    NEXT_WAKE_CPUS.store(if g.active { g.sched.next_wake_cpus() } else { 0 }, Ordering::Release);
    if g.active { for (e, m) in g.sched.endpoint_cpus().iter().enumerate() { EP_CPUS[e].store(*m, Ordering::Relaxed); } }
    IA_ENDPOINTS.store(if g.active { g.sched.interactive_endpoints() } else { 0 }, Ordering::Release);
}
/// C3.135: migracoes entre filas de processadores dos grupos que ja terminaram (diagnostico acumulado).
pub(super) static STEALS_DONE: AtomicU64 = AtomicU64::new(0);
/// C3.135: copia sem trava dos endpoints da interface (ver `Sched::interactive_endpoints`).
pub(super) static IA_ENDPOINTS: AtomicU32 = AtomicU32::new(0);

/// Laco de cada AP: sem grupo, dorme; com grupo, pega a trava e roda processos como o BSP.
pub fn ap_main(cpu: usize) -> ! {
    BKL.acquire(cpu);
    kprintln!("[SMP] CPU {} (APIC id {}) trabalhando", cpu, arch::apic_id_of(cpu));
    loop {
        if GROUP_ACTIVE.load(Ordering::Acquire) {
            while group_step() == Step::Ran {}
        }
        idle_wait();
    }
}

/// Uma decisao do escalonador, em qualquer processador, com a trava global na mao. A escolha so devolve processos
/// prontos que ninguem esta rodando (`Sched::start`/`stop`).
pub(super) fn group_step() -> Step {
    super::syscall_entry::BKL_WHAT[arch::cpu()].store(0xFFFF, Ordering::Relaxed);
    let r = group_step_inner();
    publish_next_wake();
    r
}

/// Executa um pedido VFS pendente em contexto do scheduler. O worker e
/// serializado para proteger NextFS, mas nao monopoliza a BKL durante I/O ATA.
pub(super) fn vfs_worker_step() -> bool {
    if VFS_WORKER_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return false;
    }
    // C18: escolhe o pedido, nao so a cabeca. Antes, se o dono da cabeca tinha outra thread rodando, a fila inteira
    // parava (inclusive a interface); e a interface esperava atras de qualquer gravacao grande. Agora: (1) pedidos
    // velhos/invalidos saem; (2) primeiro um pedido da interface que possa comecar; (3) senao o mais antigo que possa.
    let q = unsafe { VFS_WORK.get() };
    let mut pick: Option<(usize, usize, u32)> = None; // (posicao, dono, mascara)
    let mut skipped = false;
    for pass in 0..2 {
        for i in 0..q.len() {
            let Some(c) = q.get(i) else { break };
            // pedido de um slot que morreu ou foi reaproveitado (pid/tid nao conferem): sai sem acordar ninguem
            let candidate_matches = c.slot < MAX_PROCS && {
                let o = owner_of(c.slot);
                unsafe { PROCS.get()[o].as_ref().is_some_and(|p| p.pid == c.owner_pid)
                    && PROCS.get()[c.slot].as_ref().is_some_and(|p| p.tid == c.thread_id && owner_of(c.slot) == o) }
            };
            if !candidate_matches {
                let _ = q.remove_at(i);
                VFS_WORKER_ACTIVE.store(false, Ordering::Release);
                return true;
            }
            let owner = owner_of(c.slot);
            let g = unsafe { GROUP.get() };
            if pass == 0 && !g.sched.is_interactive(owner) { continue; }
            let mask = (0..MAX_PROCS).filter(|&slot| unsafe { PROCS.get()[slot].as_ref() }.is_some_and(|_| owner_of(slot) == owner))
                .fold(0u32, |m, slot| m | (1u32 << slot));
            // Nunca inicia o worker enquanto outra thread do mesmo processo estiver executando. Depois da pausa,
            // nenhum slot desse processo pode ser escolhido ate o worker publicar o resultado.
            if (0..MAX_PROCS).any(|slot| mask & (1u32 << slot) != 0 && g.sched.is_running(slot)) { skipped = true; continue; }
            pick = Some((i, owner, mask));
            break;
        }
        if pick.is_some() { break; }
    }
    let Some((pos, owner, owner_mask)) = pick else {
        if skipped {
            let _ = VFS_HEAD_BLOCKED_SINCE.compare_exchange(0, now_ms().max(1), Ordering::AcqRel, Ordering::Acquire);
            VFS_HEAD_BLOCKED.fetch_add(1, Ordering::Relaxed);
        } else if q.len() == 0 {
            // C22.8: fila vazia: hora de gravar a transação do journal se o prazo venceu (contexto do trabalhador)
            super::root_writeback_tick();
        }
        VFS_WORKER_ACTIVE.store(false, Ordering::Release);
        return false;
    };
    let head_blocked_ms = match VFS_HEAD_BLOCKED_SINCE.swap(0, Ordering::AcqRel) { 0 => 0, t => now_ms().saturating_sub(t) };
    let head_blocked_n = VFS_HEAD_BLOCKED.swap(0, Ordering::Relaxed);
    let Some(mut item) = q.remove_at(pos) else {
        VFS_WORKER_ACTIVE.store(false, Ordering::Release);
        return false;
    };
    {
        let g = unsafe { GROUP.get() };
        g.sched.pause_slots(owner_mask);
    }

    let previous_cur = unsafe { *CUR.get() };
    VFS_ACTIVE_OWNER_SLOT.store((owner as u32).saturating_add(1), Ordering::Release);
    unsafe { *CUR.get() = item.slot; }
    let valid = {
        let g = unsafe { GROUP.get() };
        g.sched.wait_queue_id(item.slot) == Some(crate::fs::vfs::async_io::WORK_QUEUE_ID)
            && g.sched.state(item.slot) == TaskState::WaitQueue
            && unsafe {
                PROCS.get()[owner].as_ref().is_some_and(|p| p.pid == item.owner_pid)
                    && PROCS.get()[item.slot].as_ref().is_some_and(|p| p.tid == item.thread_id && owner_of(item.slot) == owner)
            }
    };
    let t_run = now_ms();
    super::syscall_entry::BKL_WHAT[arch::cpu()].store((item.syscall << 16) | item.slot as u64, Ordering::Relaxed);
    use crate::fs::vfs::async_io::{slice_args, slice_merge};
    let sliced = slice_args(item.syscall, item.args, item.done, crate::syscall::SYS_READ, crate::syscall::SYS_WRITE);
    let mut again = false;
    let result = if valid {
        let (args, want) = sliced.unwrap_or((item.args, 0));
        let value = match run_syscall(unsafe { PROCS.get()[owner].as_mut().expect("cliente VFS vivo") }, item.syscall, args) {
            SysResult::Ret(v) => v,
            _ => crate::syscall::ENOSYS,
        };
        if sliced.is_some() {
            match slice_merge(item.done, item.args[2], want, value) {
                Ok(Some(total)) => Some(total),
                // falta: o cliente continua dormindo e o resto volta para o FIM da fila (os outros andam antes)
                Ok(None) | Err(()) => { item.done += want; again = true; None }
            }
        } else { Some(value) }
    } else { None };

    VFS_ACTIVE_OWNER_SLOT.store(0, Ordering::Release);
    if again {
        if q.push(item).is_err() {
            // fila cheia (nao deveria: o lugar dele acabou de vagar): devolve o que ja foi feito
            if let Some(p) = unsafe { PROCS.get()[item.slot].as_mut() } { p.ctx.rax = item.done; p.set_state(ProcState::Ready); }
            let _ = unsafe { GROUP.get() }.sched.wake_waiter(item.slot);
        }
    } else {
        note_vfs_latency(owner, &item, t_run, head_blocked_ms, head_blocked_n);
    }
    if item.slot < MAX_PROCS && !again {
        let same_client = unsafe {
            PROCS.get()[owner].as_ref().is_some_and(|p| p.pid == item.owner_pid)
                && PROCS.get()[item.slot].as_ref().is_some_and(|p| p.tid == item.thread_id && owner_of(item.slot) == owner && !matches!(p.state, ProcState::Done(_)))
        };
        if same_client {
            if let Some(p) = unsafe { PROCS.get()[item.slot].as_mut() } {
                p.ctx.rax = result.unwrap_or(-5) as u64;
                p.set_state(ProcState::Ready);
            }
            let g = unsafe { GROUP.get() };
            let _ = g.sched.wake_waiter(item.slot);
        }
    }
    // Um pai pode encerrar o processo cliente durante o intervalo sem BKL.
    // A morte foi apenas registrada atomicamente e agora é aplicada com o borrow liberado.
    for m in 0..MAX_PROCS {
        if VFS_DEFERRED_KILL_PENDING[m].swap(false, Ordering::AcqRel) {
            let raw = VFS_DEFERRED_KILL_RAW[m].load(Ordering::Acquire) as i32 as i64;
            let g = unsafe { GROUP.get() };
            process_die(g, m, RunResult::from_raw(raw));
        }
    }
    {
        let g = unsafe { GROUP.get() };
        g.sched.resume_slots(owner_mask);
    }
    unsafe { *CUR.get() = previous_cur; }
    VFS_WORKER_ACTIVE.store(false, Ordering::Release);
    true
}

/// C18: desde quando a cabeca da fila VFS nao pode comecar (0 = andando) e quantas vezes foi adiada.
static VFS_HEAD_BLOCKED_SINCE: AtomicU64 = AtomicU64::new(0);
static VFS_HEAD_BLOCKED: AtomicU64 = AtomicU64::new(0);
/// C18: linhas `[LAT]` ja impressas (teto, para nao inundar o serial).
pub(crate) static LAT_LINES: AtomicU64 = AtomicU64::new(0);
/// Espera total (fila + execucao) a partir da qual um pedido VFS vira linha `[LAT]`; para a interface o limite e menor.
const LAT_VFS_MS: u64 = 100;
const LAT_VFS_GUI_MS: u64 = 16;

fn note_vfs_latency(owner: usize, item: &crate::fs::vfs::async_io::VfsWorkItem, t_run: u64, head_ms: u64, head_n: u64) {
    let now = now_ms();
    let (total, run) = (now.saturating_sub(item.queued_ms), now.saturating_sub(t_run));
    let (name, gui) = unsafe { PROCS.get()[owner].as_ref().map_or(("?", false), |p| (p.name, p.name == "fer")) };
    let limit = if gui { LAT_VFS_GUI_MS } else { LAT_VFS_MS };
    if total < limit && head_ms < limit { return; }
    if head_n > 0 {
        super::lat!("[LAT] vfs: '{}' pid {} syscall {} esperou {} ms na fila, rodou {} ms (a fila ficou {} ms parada {} vezes: thread irma do dono da cabeca rodando)",
            name, item.owner_pid, item.syscall, total.saturating_sub(run), run, head_ms, head_n);
    } else {
        super::lat!("[LAT] vfs: '{}' pid {} syscall {} esperou {} ms na fila, rodou {} ms (ultima fatia)", name, item.owner_pid, item.syscall, total.saturating_sub(run), run);
    }
}

pub(super) fn group_step_inner() -> Step {
    let group_active = unsafe { GROUP.get().active };
    if !group_active { return Step::Done; }
    // C3.150: drena no maximo um syscall VFS por passagem. Enquanto o worker
    // aguarda o disco, a BKL fica livre e outros CPUs continuam executando.
    // A referencia mutavel a GROUP so e obtida DEPOIS que o worker retorna.
    if vfs_worker_step() { return Step::Ran; }
    let g = unsafe { GROUP.get() };
    // C3.146: consome a conclusao ATA fora do handler; a validacao do resultado
    // continua no servico Ring 3, que ainda usa polling como fallback.
    let _ata_completion = crate::io::irq_completion::IRQ_COMPLETIONS.take(crate::io::ata_pio::IRQ_PRIMARY);
    // C3.130: a interrupcao que um processo esperava chegou: acorda-o agora, com RAX = 1 ("chegou").
    if IRQ_WAKE.swap(false, Ordering::AcqRel) {
        // C3.145: a IRQ so publica no mailbox atomico; a retirada ocorre aqui,
        // fora do handler, antes de tocar no scheduler/estado do processo.
        let _completion = crate::io::irq_completion::IRQ_COMPLETIONS.take(crate::arch::x86_64::msi::VEC_DEVICE);
        let s = IRQ_WAITER.load(Ordering::Acquire);
        if s < MAX_PROCS && !g.sched.is_running(s) && g.sched.wake_now(s) {
            IRQ_WAITER.store(usize::MAX, Ordering::Release);
            IRQ_PENDING.store(false, Ordering::Release);
            if let Some(p) = unsafe { PROCS.get()[s].as_mut() } { p.ctx.rax = 1; }
        }
    }
    // C3.11: classifica a entrada antes de executar. O caminho ativo permanece
    // RunFresh: snapshots IRQ são apenas diagnósticos até haver protocolo
    // completo de suspensão/retomada Ring0; nunca os restauramos aqui.
    match g.sched.pick_with_context(arch::cpu(), now_ms(), |id| IPC.pending(id).unwrap_or(0), |_| false) {
        ContextPick::AllDone => Step::Done,
        ContextPick::Idle => Step::Idle,
        ContextPick::Deadlock => {
            // C3.134: primeiro marca TODOS os processos em deadlock (assim um pai em deadlock nao leva o filho, tambem
            // em deadlock, como "orfao"); depois encerra cada um.
            let mut victims = 0u32;
            for i in 0..MAX_PROCS {
                let waiting_for_ipc = g.sched.state(i) == TaskState::WaitRecv
                    || (g.sched.wait_queue_id(i).is_some()
                        && g.sched.wait_queue_id(i) == g.sched.ipc_endpoint(i));
                if waiting_for_ipc {
                    let m = owner_of(i);
                    if let Some(p) = unsafe { PROCS.get()[m].as_mut() } {
                        kprintln!("[SCHED] Deadlock: '{}' espera mensagem que nunca chegara -> encerrado", p.name);
                        if p.dying.is_none() { p.dying = Some(RunResult::Faulted(DEADLOCK_VECTOR)); }
                        victims |= 1 << m;
                    }
                }
            }
            for m in 0..MAX_PROCS { if victims & (1 << m) != 0 { process_die(g, m, RunResult::Faulted(DEADLOCK_VECTOR)); } }
            Step::Ran
        }
        ContextPick::RunFresh(i) => { run_slot(i); Step::Ran }
        // O seletor C3.11 deliberadamente só admite RunFresh: RunSaved exige
        // um protocolo de retomada Ring0/FPU/locks ainda não implementado.
        ContextPick::RunSaved(_) => unreachable!("RunSaved ainda nao habilitado no escalonador"),
    }
}

/// Pede a morte de `k`: se ele esta rodando em outro processador, o dono o mata (tick ou syscall); senao, agora.
pub(super) fn kill_or_request(g: &mut Group, k: usize, vector: u8) {
    if g.sched.is_running(k) {
        KILL_REQ[k].store(vector, Ordering::Release);
    } else {
        task_died(g, k, RunResult::Faulted(vector));
    }
}

/// Roda o processo `i` (escolhido por este processador) ate ele voltar ao kernel por uma fronteira e decide o que fazer.
pub(super) fn run_slot(i: usize) {
    let g = unsafe { GROUP.get() };
    // C3.149: despertar por IPC nao e progresso para o detector: um ping-pong
    // infinito acorda o par a cada mensagem e antes zerava `switches` para sempre.
    // Sono vencido e conclusao de WaitQueue externa incrementam progress_epoch.
    let progress = g.sched.progress_epoch();
    if progress != g.progress_epoch {
        g.progress_epoch = progress;
        g.switches = 0;
    }
    g.switches = g.switches.saturating_add(1);
    if g.switches > MAX_SWITCHES {
        // C3.191: quem tem a tela (a interface e o Root Manager, os dois com CAP_FB = interativos) fica. Antes o grupo
        // INTEIRO era encerrado: sem o Root Manager a interface nao podia ser recriada e a tela congelava para sempre no
        // ultimo quadro. Quem gira trocando mensagens sem progresso sao os outros (apps, servicos); eles caem, a interface
        // mostra "parou" e segue.
        let keep = |g: &Group, k: usize| g.sched.is_interactive(owner_of(k));
        let mut victims = 0u32;
        for k in 0..MAX_PROCS {
            if g.sched.state(k) != TaskState::Done && g.sched.state(k) != TaskState::Free && !keep(g, k) { victims |= 1 << k; }
        }
        kprintln!("[SCHED] Limite de {} trocas de contexto sem progresso excedido -> {} entradas encerradas (interface e Root Manager ficam)", MAX_SWITCHES, victims.count_ones());
        for k in 0..MAX_PROCS { if victims & (1 << k) != 0 { kill_or_request(g, k, LIVELOCK_VECTOR); } }
        g.switches = 0;
        g.progress_epoch = g.sched.progress_epoch();
        return;
    }
    // Diagnostico de fronteira: permite identificar se o travamento ocorre
    // antes da entrada Ring 3, dentro do Root Manager ou ao retornar do Fer.
    let (boot_pid, boot_name) = unsafe {
        let p = PROCS.get()[i].as_ref().expect("processo pronto");
        (p.pid, p.name)
    };
    g.entries[i] = g.entries[i].saturating_add(1);
    let verbose = g.entries[i] <= 3;
    let me = arch::cpu();
    if verbose { kprintln!("[BOOT-PROC] entrando Ring 3: pid {} '{}' (CPU {})", boot_pid, boot_name, me); }
    // C3.129: ninguem mais escolhe este slot ate `stop`; PROCS[i] e deste processador enquanto roda.
    g.sched.start(i);
    crate::arch::x86_64::smp_hw::ap_timer(true); // C3.130: o AP precisa do timer rodando processo (quantum, watchdog)
    // C3.131: o que este processador roda (a interface nunca e alvo da preempcao por prioridade)
    PREEMPT_REQ[me].store(false, Ordering::Release);
    PRIO_PREEMPT[me].store(false, Ordering::Release);
    RUN_CLASS[me].store(if g.sched.is_interactive(i) { CLASS_INTERACTIVE } else { CLASS_NORMAL }, Ordering::Release);
    RUN_PRIO[me].store(g.sched.effective(i).max(1), Ordering::Release);
    let t_run = now_us(); // C3.174: tempo de CPU para o tempo virtual da thread
    RUNS[me].fetch_add(1, Ordering::Relaxed);
    // Nenhuma referencia a estado global pode estar viva durante enter_ctx.
    let (ctx, root, fx, wd, wd_left) = unsafe {
        let p = PROCS.get()[i].as_mut().expect("processo pronto");
        // C16: quem estava bloqueado (recv, sono, fila) e foi escolhido ja foi ACORDADO pelo `Sched` (a mensagem, o prazo
        // ou o `wake_waiter`): registra o acordar antes de rodar, como o modelo C6 exige (Blocked -> Ready -> Running).
        if p.state == ProcState::Blocked { p.set_state(ProcState::Ready); }
        p.set_state(ProcState::Running);
        (&p.ctx as *const UserCtx, p.root, &mut p.fx as *mut crate::proc::task::FxArea, p.watchdog_ticks, p.wd_left)
    };
    // C3.123: o prazo do watchdog continua de onde a ultima preempcao parou (CPU sem ceder a vez)
    unsafe { *CUR.get() = i; *DEADLINE.get() = watchdog_deadline(ticks(), wd, wd_left); }
    // Publicacao atomica para IRQ0: o handler nunca toma emprestado PROCS/Sched.
    IRQ_STATE.publish_running(i);
    QUANTUM_END[me].store(if PREEMPT_ENABLED.load(Ordering::Relaxed) { ticks() + QUANTUM_MS } else { u64::MAX }, Ordering::Relaxed);
    let raw = loop {
        // Re-seleciona apos cada serviço auxiliar (ex.: driver de disco), que usa seu slot.
        // A pilha escolhida alimenta tanto a pilha de syscall deste processador quanto TSS.RSP0.
        unsafe { arch::select_task_kernel_stack(i); }
        arm_timer(); // C3.133
        // O callback completo roda na pilha Rust privada deste slot e solta a trava global durante o Ring 3.
        // Assim SAVED_CALLER_RSP_BY_TASK nunca aponta para a pilha compartilhada
        // do scheduler; FXRSTOR/FXSAVE continuam envolvendo cada entrada Ring 3.
        let r = unsafe { arch::enter_ctx_on_task_stack(i, ctx, root, fx) };
        if r != RAW_FS { break r; }
        // C3.150: transforma a syscall em trabalho VFS assíncrono. O contexto
        // do cliente ja aponta para depois do SYSCALL; o worker publica RAX ao
        // concluir e acorda somente este slot. Fila cheia usa fallback serial.
        let (nr, a) = unsafe { *PENDING_FS.get() };
        let owner = owner_of(i);
        let (owner_pid, thread_id) = unsafe {
            (PROCS.get()[owner].as_ref().map_or(0, |p| p.pid), PROCS.get()[i].as_ref().map_or(0, |p| p.tid))
        };
        let item = crate::fs::vfs::async_io::VfsWorkItem { slot: i, owner_pid, thread_id, syscall: nr, args: a, queued_ms: now_ms(), done: 0 };
        if (unsafe { VFS_WORK.get() }).push(item).is_ok()
            && g.sched.block_on_wait_queue(i, crate::fs::vfs::async_io::WORK_QUEUE_ID)
        {
            break RAW_BLOCKED;
        }
        // Fila cheia: devolve EAGAIN sem executar I/O dentro do caminho do cliente.
        unsafe { PROCS.get()[i].as_mut().expect("processo vivo").ctx.rax = (-11i64) as u64; *CUR.get() = i; }
        continue;
    };
    let g = unsafe { GROUP.get() };
    g.sched.stop(i);
    let ran_us = now_us().saturating_sub(t_run);
    g.sched.account(i, ran_us);
    account_cpu(i, ran_us); // C22.9: o Monitor mostra quem gasta o processador
    RUN_CLASS[me].store(0, Ordering::Release);
    RUN_PRIO[me].store(0, Ordering::Release);
    PREEMPT_REQ[me].store(false, Ordering::Release);
    PRIO_PREEMPT[me].store(false, Ordering::Release);
    // C3.131: voltou por um evento (dormir de verdade, esperar mensagem) = passe para furar a fila; preemptado ou so
    // cedendo a vez = fila normal
    let boost = raw == RAW_BLOCKED || (raw == RAW_SLEEP && unsafe { PROCS.get()[i].as_ref() }.is_some_and(|p| p.sleep_ms > 0));
    if raw == RAW_BLOCKED || raw == RAW_SLEEP || raw == RAW_PREEMPT { g.sched.set_boost(i, boost); }
    // C22.3: RAW_TREE (spawn/terminate/"ainda vive?") também fica fora do serial: a vigia dos drivers em processo próprio
    // pergunta "ainda vive?" muitas vezes, e cada linha no serial (115200 baud) segurava o kernel ~5 ms
    if verbose || !(raw == RAW_SLEEP || raw == RAW_PREEMPT || raw == RAW_BLOCKED || raw == RAW_TREE) {
        kprintln!("[BOOT-PROC] retorno Ring 3: pid {} '{}' raw={:#x}", boot_pid, boot_name, raw);
    }
    // A IRQ só sinaliza o quantum e, na preempcao (C3.123), so guarda o quadro de usuario e volta para ca.
    // A escolha do proximo processo acontece aqui, depois que enter_ctx devolveu o controle ao kernel por
    // uma fronteira (block/sleep/tree/exit/fault/preempt); nunca dentro do handler.
    let _quantum_expired_at_boundary = IRQ_STATE.take_reschedule_pending();
    IRQ_STATE.clear_running();
    QUANTUM_END[me].store(u64::MAX, Ordering::Relaxed);
    let left = unsafe { watchdog_left(*DEADLINE.get(), ticks()) };
    unsafe { *DEADLINE.get() = u64::MAX; }
    if raw != RAW_PREEMPT { unsafe { if let Some(p) = PROCS.get()[i].as_mut() { p.wd_left = 0; } } } // cedeu a vez: prazo inteiro
    if raw == RAW_PREEMPT {
        // C3.123: quadro de usuario guardado pela IRQ -> UserCtx (aqui, fora da IRQ). Volta como RunFresh.
        let ctx = unsafe { arch::validated_user_trap_frame(i) }.and_then(|f| UserCtx::from_trap_frame(unsafe { &*f }));
        unsafe { arch::clear_saved_user_trap_frame(i); }
        match ctx {
            Some(c) => unsafe {
                let p = PROCS.get()[i].as_mut().expect("processo preemptado");
                p.ctx = c;
                p.wd_left = left;
                p.set_state(ProcState::Ready);
                g.switches = 0; // quantum expirou: CPU cedeu tempo real
                g.progress_epoch = g.sched.progress_epoch();
            },
            None => {
                kprintln!("[SCHED] preempcao sem quadro valido de Ring 3 -> processo encerrado");
                task_died(g, i, RunResult::Faulted(crate::runtime::WATCHDOG_VECTOR));
            }
        }
    } else if raw == RAW_BLOCKED {
        unsafe { PROCS.get()[i].as_mut().expect("processo bloqueado").set_state(ProcState::Blocked); }
        // C3.143: recv associa a thread à fila do endpoint. Se uma mensagem
        // chegar antes da próxima seleção, o scheduler a acorda sem perder o evento.
        if g.sched.wait_queue_id(i).is_some() {
            // A syscall já registrou uma fila específica (join/driver); não sobrescrever.
        } else {
            let endpoint = g.sched.ipc_endpoint(i).unwrap_or(0);
            // C27: espera por mensagem com prazo (`SYS_RODOVIA_RECEBER`). Como o sono, o prazo de um processo comum cai na
            // grade comum de acordadas (C25): os serviços parados acordam juntos, e com a tela apagada bem menos
            let dl = super::syscall_entry::RECV_DEADLINE[i].load(Ordering::Relaxed);
            let dl = if dl == 0 { 0 } else {
                let now = now_ms();
                let exempt = g.sched.is_interactive(i) || g.sched.effective(i) >= crate::sched::engine::B_FIRST_REAL_TIME_PRIORITY;
                let w = crate::sched::energia::coalesce(now, dl.saturating_sub(now), super::energy::hint(), exempt);
                // a syscall repetida confere o prazo guardado: ele acompanha o arredondamento da grade
                super::syscall_entry::RECV_DEADLINE[i].store(w.max(dl), Ordering::Relaxed);
                w.max(dl)
            };
            if endpoint != 0 && g.sched.block_on_wait_queue_until(i, endpoint, dl) {
                // Fila IPC registrada; a próxima seleção revalida a condição.
            } else {
                g.sched.set(i, TaskState::WaitRecv);
            }
        }
    } else if raw == RAW_SLEEP {
        let ms = unsafe { let p = PROCS.get()[i].as_mut().expect("processo dormindo"); p.set_state(ProcState::Blocked); p.sleep_ms };
        // C25: o sono de um processo comum termina na grade comum (acordadas juntas); a interface e o tempo real não
        let exempt = g.sched.is_interactive(i) || g.sched.effective(i) >= crate::sched::engine::B_FIRST_REAL_TIME_PRIORITY;
        g.sched.sleep_until(i, crate::sched::energia::coalesce(now_ms(), ms, super::energy::hint(), exempt));
    } else if raw == RAW_TREE {
        let req = unsafe { PENDING_TREE.get().take() }.expect("pedido de arvore pendente");
        let ret = handle_tree(g, i, req);
        unsafe {
            let p = PROCS.get()[i].as_mut().expect("processo vivo");
            p.ctx.rax = ret as u64;
            p.set_state(ProcState::Ready);
        }
    } else if raw == RAW_THREAD_EXIT {
        // C3.144: o codigo de saida ja foi publicado no processo dono; acorda
        // todos os joiners. Eles reexecutam SYS_THREAD_JOIN e recolhem o codigo.
        let m = owner_of(i);
        let tid = unsafe { PROCS.get()[i].as_ref() }.map(|p| p.tid).unwrap_or(0);
        reap_thread(i, g);
        if tid != 0 { g.sched.wake_queue(thread_join_queue_id(tid)); }
        try_finish_process(g, m);
    } else {
        task_died(g, i, RunResult::from_raw(raw));
    }
    // C3.129: pedido de morte que chegou enquanto rodava (e o processo ainda nao morreu por outro motivo)
    let kr = KILL_REQ[i].swap(0, Ordering::AcqRel);
    if kr != 0 && unsafe { PROCS.get()[i].as_ref() }.is_some_and(|p| p.owner.is_some() || p.dying.is_none() || g.sched.state(i) != TaskState::Done) {
        task_died(g, i, RunResult::Faulted(kr));
    } else if unsafe { PROCS.get()[i].as_ref() }.is_some_and(|p| p.owner.is_none() && p.dying.is_some()) {
        // a principal de um processo que esta morrendo acabou de parar: talvez seja a ultima
        try_finish_process(g, i);
    }
    // Pode haver trabalho para quem esta ocioso (processo de volta a fila, filho novo, mensagem entregue).
    wake_idle_if_work();
    // C3.130: acabou o grupo: o BSP (que espera em `run_group`) fica sabendo ja, sem esperar a conferencia de 10 ms.
    if g.sched.all_finished() { crate::arch::x86_64::smp_hw::kick_idle(); }
}

/// C3.129: acorda um processador ocioso so se houver trabalho que ninguem esta fazendo (com a trava global na mao).
pub(super) fn wake_idle_if_work() {
    let g = unsafe { GROUP.get() };
    if !g.active { return; }
    let pending = |id| IPC.pending(id).unwrap_or(0);
    if g.sched.interactive_runnable(now_ms(), pending) { make_room_for_interactive(); }
    else {
        // C22.9: acorda um ocioso que possa rodar o trabalho pronto (afinidade), não o de menor número
        let m = g.sched.runnable_cpus(now_ms(), pending, 0);
        if m != 0 { crate::arch::x86_64::smp_hw::kick_mask(m); }
    }
}

/// Roda um unico processo sem IPC ate sair/morrer (caminho dos testes de Ring 3).
pub fn run_user_program(name: &'static str, entry: usize) -> Result<(u32, RunResult), VfsError> {
    let r = run_group(&[Spawn::plain(name, entry)])?;
    let f = r[0].expect("processo terminou");
    Ok((f.pid, f.result))
}
