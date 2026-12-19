//! Entrada das syscalls vindas do Ring 3 (`syscall_rust`): caminhos rápidos (lite/fast) e o
//! despacho completo com o contexto do processo.

use super::*;

pub(super) fn finish_current(result: RunResult) -> ! {
    unsafe { arch::resume_kernel(result.to_raw()) }
}

/// Executa uma syscall em nome de `proc` (descritores, memoria e capabilities dele).
pub(super) fn run_syscall(proc: &mut Process, nr: u64, args: [u64; 6]) -> SysResult {
    // Tira os descritores do Process para um valor local antes do dispatch.
    // Assim nenhuma referência `&mut Process` fica viva quando drv_enter/IRQ
    // libera a BKL; irmãos do mesmo processo estão pausados pelo worker.
    let proc_ptr = proc as *mut Process;
    let (root, pid, ipc_id, caps, send_mask, mut fds) = unsafe {
        let p = &mut *proc_ptr;
        (p.root, p.pid, p.ipc_id, p.caps, p.send_mask, core::mem::take(&mut p.fds))
    };
    let mut frames = KernelFrames;
    let mut user = UserSpace::new(&mut frames, root);
    let mut con = SerialConsole { slot: unsafe { *CUR.get() } };
    let mut dev = KernelDevices;
    let result = {
        let vfs_ptr = if crate::syscall::is_fs_call(nr) { vfs() as *mut _ } else { core::ptr::null_mut() };
        let mut ctx = SysCtx {
            vfs: vfs_ptr, fds: &mut fds, pid, user: &mut user, console: &mut con,
            ipc: &IPC, ipc_id, caps, send_mask, dev: &mut dev,
        };
        dispatch(&mut ctx, nr, args)
    };
    unsafe { (*proc_ptr).fds = fds; }
    result
}

/// Chamado pelo stub assembly de SYSCALL com os registradores salvos.
/// C3.129: pega a trava global na entrada e solta na volta ao Ring 3 (os caminhos que voltam ao escalonador por
/// `resume_kernel` ficam com ela: o laco do escalonador roda com a trava).
#[unsafe(no_mangle)]
pub extern "C" fn syscall_rust(f: &mut SyscallFrame) {
    // C3.131: as syscalls que a interface faz a cada volta e que nao mexem em nada compartilhado saem sem a trava global
    if f.rcx >= USER_BASE && f.rcx < USER_END {
        if let Some(v) = fast_syscall(f) { f.rax = v as u64; FAST_SYSCALLS.fetch_add(1, Ordering::Relaxed); return; }
        // C3.135: console, IPC, entrada e framebuffer tambem saem sem a trava global (cada um tem a sua)
        if lite_syscall(f) { return; }
    }
    let me = arch::cpu();
    let t0 = ticks();
    let holder = BKL.owner_cpu();
    BKL.acquire(me);
    // Esperar a trava (outro processador no kernel, ex.: o driver de disco) nao e CPU do processo: nao conta no watchdog.
    let waited = ticks().wrapping_sub(t0);
    if waited > 0 { unsafe { let d = DEADLINE.get(); *d = d.saturating_add(waited); } }
    // C18: o que este processador faz com a trava (para quem esperar por ela saber o motivo)
    let slot0 = unsafe { *CUR.get() };
    BKL_WHAT[me].store((f.rax << 16) | (slot0.min(0xFFFF) as u64), Ordering::Relaxed);
    if waited * 1000 / TIMER_HZ as u64 >= LAT_BKL_MS { note_bkl_wait(me, slot0, f.rax, waited * 1000 / TIMER_HZ as u64, holder); }
    // Outro processador pediu a morte deste processo (o pai morreu, livelock) enquanto ele rodava.
    let slot = unsafe { *CUR.get() };
    if slot < MAX_PROCS {
        let k = KILL_REQ[slot].load(Ordering::Acquire);
        if k != 0 { finish_current(RunResult::Faulted(k)); }
    }
    let nr = f.rax;
    syscall_inner(f);
    // Mensagem entregue: quem espera por ela pode estar num processador ocioso.
    if nr == crate::syscall::SYS_SEND || nr == crate::syscall::SYS_RODOVIA_ENVIAR { wake_idle_if_work(); }
    // C3.131: a mensagem acordou a interface e ela quer ESTE processador (processo de fundo): cede a vez ja, com o
    // valor de retorno da syscall guardado no contexto.
    if slot < MAX_PROCS && preempt_wanted(me) {
        PREEMPT_REQ[me].store(false, Ordering::Release);
        PRIO_PREEMPT[me].store(false, Ordering::Release);
        IA_PREEMPTS.fetch_add(1, Ordering::Relaxed);
        if let Some(p) = unsafe { PROCS.get()[slot].as_mut() } {
            p.sleep_ms = 0;
            p.ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), f.rax);
            unsafe { arch::resume_kernel(RAW_SLEEP) }
        }
    }
    BKL.release(me);
}

/// C18: por processador, `(syscall << 16) | slot` do que ele esta fazendo com a trava global (0xFFFF = escalonador).
pub(super) static BKL_WHAT: [AtomicU64; crate::sched::smp::MAX_CPUS] = [const { AtomicU64::new(0xFFFF) }; crate::sched::smp::MAX_CPUS];
/// Espera pela trava global a partir da qual vira linha `[LAT]`.
const LAT_BKL_MS: u64 = 16;

fn note_bkl_wait(me: usize, slot: usize, nr: u64, ms: u64, holder: Option<usize>) {
    let who = |s: usize| if s < MAX_PROCS { unsafe { (*core::ptr::addr_of!((*PROCS.get())[owner_of(s)])).as_ref().map_or("?", |p| p.name) } } else { "kernel" };
    let (hn, hs) = holder.map_or((u64::MAX, usize::MAX), |c| { let w = BKL_WHAT[c].load(Ordering::Relaxed); (w >> 16, (w & 0xFFFF) as usize) });
    super::lat!("[LAT] trava global: CPU {} ('{}' syscall {}) esperou {} ms; dona: CPU {:?} ('{}' syscall {})",
        me, who(slot), nr, ms, holder, who(hs), if hn == u64::MAX { -1 } else { hn as i64 });
}

/// C3.135: syscalls "leves" (`syscall::dispatch_lite`: console, send/recv, input_poll, fb_info) SEM a trava global. So
/// para processos do grupo (nao o driver). `true` = atendida (RAX pronto). Se a resposta pede o escalonador (recv que
/// bloqueia) ou chegou um pedido de morte/preempcao, pega a trava e segue pelo caminho completo, que da o mesmo resultado
/// (o recv e repetido; nada foi consumido).
pub(super) fn lite_syscall(f: &mut SyscallFrame) -> bool {
    use crate::syscall::{dispatch_lite, LiteCtx, SYS_SEND};
    let slot = unsafe { *CUR.get() };
    if slot >= MAX_PROCS || KILL_REQ[slot].load(Ordering::Acquire) != 0 { return false; }
    let nr = f.rax;
    // SEGURANCA: a entrada desta thread e deste processador enquanto roda; a principal do processo so e liberada depois
    // que todas as threads pararam (C3.134). Campos lidos: imutaveis (pid, endpoint, raiz) ou volateis (caps, mascara,
    // que `revoke`/`spawn` podem mudar com a trava global, de outro processador).
    let Some(p) = (unsafe { (*core::ptr::addr_of!((*PROCS.get())[owner_of(slot)])).as_ref() }) else { return false };
    let (root, ipc_id) = (p.root, p.ipc_id);
    let (caps, send_mask) = unsafe { (core::ptr::read_volatile(&p.caps), core::ptr::read_volatile(&p.send_mask)) };
    let mut frames = KernelFrames;
    let mut user = UserSpace::new(&mut frames, root);
    let mut con = SerialConsole { slot };
    let mut dev = KernelDevices;
    let mut c = LiteCtx { user: &mut user, console: &mut con, ipc: &IPC, ipc_id, caps, send_mask, dev: &mut dev };
    let args = [f.rdi, f.rsi, f.rdx, f.r10, f.r8, f.r9];
    let v = match dispatch_lite(&mut c, nr, args) { Some(SysResult::Ret(v)) => v, _ => return false };
    f.rax = v as u64;
    LITE_SYSCALLS.fetch_add(1, Ordering::Relaxed);
    if nr == crate::syscall::SYS_RODOVIA_RECEBER { recv_done(slot); }
    if (nr == SYS_SEND || nr == crate::syscall::SYS_RODOVIA_ENVIAR) && v == 0 {
        // mensagem entregue: acorda quem pode atende-la (a interface toma um processador ja, como no caminho completo)
        let to = args[0] as u32;
        if to < 32 && IA_ENDPOINTS.load(Ordering::Acquire) & (1 << to) != 0 { make_room_for_interactive(); }
        else if crate::arch::x86_64::smp_hw::any_idle() {
            // C22.9: um ocioso em que quem atende o endpoint pode rodar
            let m = if to < 32 { EP_CPUS[to as usize].load(Ordering::Relaxed) } else { 0 };
            crate::arch::x86_64::smp_hw::kick_mask(m);
        }
    }
    let me = arch::cpu();
    if KILL_REQ[slot].load(Ordering::Acquire) != 0 || preempt_wanted(me) {
        // morte ou preempcao pedida: o caminho da trava trata (a syscall ja foi feita; RAX guardado no contexto)
        BKL.acquire(me);
        let k = KILL_REQ[slot].load(Ordering::Acquire);
        if k != 0 { finish_current(RunResult::Faulted(k)); }
        if PREEMPT_REQ[me].swap(false, Ordering::AcqRel) {
            IA_PREEMPTS.fetch_add(1, Ordering::Relaxed);
            if let Some(t) = unsafe { PROCS.get()[slot].as_mut() } {
                t.sleep_ms = 0;
                t.ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), f.rax);
                unsafe { arch::resume_kernel(RAW_SLEEP) }
            }
        }
        BKL.release(me);
    }
    true
}
/// C3.135: syscalls leves atendidas sem a trava global (diagnostico).
pub(super) static LITE_SYSCALLS: AtomicU64 = AtomicU64::new(0);

/// C27: prazo (ms) da espera por mensagem de cada entrada (`SYS_RODOVIA_RECEBER` com prazo; 0 = sem prazo). O
/// escalonador o usa ao bloquear (`group.rs`); a syscall é repetida a cada despertar e reencontra o MESMO prazo.
pub(super) static RECV_DEADLINE: [AtomicU64; MAX_PROCS] = [const { AtomicU64::new(0) }; MAX_PROCS];
/// C27: endereço da instrução da espera dona do prazo acima (uma espera nova, noutro ponto, começa do zero).
static RECV_RIP: [AtomicU64; MAX_PROCS] = [const { AtomicU64::new(0) }; MAX_PROCS];

/// C27: a espera da entrada `slot` terminou (chegou mensagem, venceu, ou foi outra syscall): esquece o prazo.
pub(super) fn recv_done(slot: usize) {
    if slot < MAX_PROCS { RECV_DEADLINE[slot].store(0, Ordering::Relaxed); RECV_RIP[slot].store(0, Ordering::Relaxed); }
}

/// C27: as pistas vazias numa espera. `true` = bloquear (prazo guardado em `RECV_DEADLINE`); `false` = o prazo venceu
/// (RAX = `-ETIMEDOUT` já escrito).
fn recv_block(slot: usize, f: &mut SyscallFrame, nr: u64, timeout_us: u64) -> bool {
    if slot >= MAX_PROCS { return true; }
    if nr != crate::syscall::SYS_RODOVIA_RECEBER || timeout_us == 0 { recv_done(slot); return true; }
    let rip = f.rcx;
    let stored = if RECV_RIP[slot].load(Ordering::Relaxed) == rip { RECV_DEADLINE[slot].load(Ordering::Relaxed) } else { 0 };
    match crate::syscall::recv_wait(stored, now_ms(), timeout_us) {
        crate::syscall::RecvWait::Block(dl) => {
            RECV_DEADLINE[slot].store(dl, Ordering::Relaxed);
            RECV_RIP[slot].store(rip, Ordering::Relaxed);
            true
        }
        crate::syscall::RecvWait::TimedOut => { recv_done(slot); f.rax = fer_abi::rodovia::ETIMEDOUT as u64; false }
    }
}
pub fn lite_syscalls() -> u64 { LITE_SYSCALLS.load(Ordering::Relaxed) }

/// C3.131: syscalls atendidas SEM a trava global (contador no diagnostico do `[SMP]`).
pub(super) static FAST_SYSCALLS: AtomicU64 = AtomicU64::new(0);

/// C3.131: `time_ms`, `getpid`, `caps` e `recv` sem esperar com a fila vazia (o caso comum do laco da GUI, que esvazia a
/// fila a cada volta). So le: o relogio (atomico), o proprio processo (que esta rodando AQUI: ninguem o reaproveita nem o
/// mata sem passar por este processador) e a fila (o IPC tem trava propria). Qualquer outro caso: caminho completo.
pub(super) fn fast_syscall(f: &SyscallFrame) -> Option<i64> {
    use crate::syscall::{CAP_IPC, RECV_NOWAIT, SYS_CAPS, SYS_GETPID, SYS_RECV, SYS_TIME_MS};
    if f.rax == SYS_TIME_MS { return Some(now_ms().min(i64::MAX as u64) as i64); }
    use crate::syscall::SYS_RODOVIA_RECEBER;
    if f.rax != SYS_GETPID && f.rax != SYS_CAPS && f.rax != SYS_RECV && f.rax != SYS_RODOVIA_RECEBER { return None; }
    let slot = unsafe { *CUR.get() };
    if slot >= MAX_PROCS || KILL_REQ[slot].load(Ordering::Acquire) != 0 { return None; }
    let p = unsafe { (*core::ptr::addr_of!((*PROCS.get())[owner_of(slot)])).as_ref()? }; // C3.134: dados do processo
    let caps = unsafe { core::ptr::read_volatile(&p.caps) }; // `cap_revoke` pode mudar com a trava, de outro processador
    match f.rax {
        SYS_GETPID => Some(p.pid as i64),
        SYS_CAPS => Some(caps as i64),
        _ => {
            // C27: `SYS_RODOVIA_RECEBER` sem esperar (bandeiras válidas, com `R_NOWAIT`): o mesmo atalho (pistas vazias)
            let nowait = if f.rax == SYS_RECV { f.rsi == RECV_NOWAIT }
                else { f.rsi & !fer_abi::rodovia::R_VALID == 0 && f.rsi & fer_abi::rodovia::R_NOWAIT != 0 };
            if !nowait || caps & CAP_IPC == 0 || p.ipc_id == 0 { return None; }
            if IPC.pending(p.ipc_id).ok()? != 0 { return None; }
            let mut frames = KernelFrames;
            let user = UserSpace::new(&mut frames, p.root);
            if crate::mem::uaccess::UserMem::check(&user, f.rdi, crate::ipc::messages::Message::WIRE_SIZE as u64, true).is_err() { return None; }
            Some(crate::ipc::messages::IpcError::QueueFull.to_ret()) // EAGAIN, como o caminho completo
        }
    }
}

pub(super) fn syscall_inner(f: &mut SyscallFrame) {
    // Defesa contra o bug de SYSRET com RIP nao canonico: RCX deve ficar na janela de usuario.
    if f.rcx < USER_BASE || f.rcx >= USER_END { finish_current(RunResult::Faulted(13)); }
    let slot = unsafe { *CUR.get() };
    // C3.134: `me` e a linha de execucao que chamou (contexto, sono, watchdog sao dela); `proc` e o processo dono
    // (memoria, descritores, capabilities, dispositivos). Numa thread principal, os dois sao a mesma entrada. Ponteiros
    // crus (podem apontar para o mesmo lugar); tudo aqui roda com a trava global.
    let me: *mut Process = if slot == DRV_SLOT { unsafe { DRIVER.get().as_mut() } } else { unsafe { PROCS.get()[slot].as_mut() } }.expect("syscall sem processo");
    let main_slot = if slot == DRV_SLOT { slot } else { owner_of(slot) };
    let proc: &mut Process = if main_slot == slot { unsafe { &mut *me } } else { unsafe { PROCS.get()[main_slot].as_mut() }.expect("processo dono vivo") };
    let args = [f.rdi, f.rsi, f.rdx, f.r10, f.r8, f.r9];
    if f.rax == crate::syscall::SYS_DRV_IRQ_WAIT {
        if slot != DRV_SLOT { f.rax = crate::proc::tree::EACCES as u64; return; }
        let Some(request_id) = crate::io::ata_pio::ATA_PIO.request_id() else { f.rax = (-5i64) as u64; return; };
        match crate::io::ata_pio::ATA_PIO.prepare_irq_wait(request_id) {
            Some(false) => {
                // A IRQ chegou antes da syscall: consome-a sem suspender.
                let _ = crate::io::irq_completion::IRQ_COMPLETIONS.take(crate::io::ata_pio::IRQ_PRIMARY);
                f.rax = if crate::io::ata_pio::ATA_PIO.acknowledge_irq(request_id) { 1 } else { (-5i64) as u64 };
                return;
            }
            Some(true) => {
                proc.ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0);
                unsafe { arch::resume_kernel(RAW_DRV_IRQ_WAIT) }
            }
            None => { f.rax = (-5i64) as u64; return; }
        }
    }
    if slot != DRV_SLOT && is_fs_call(f.rax) {
        // Pode tocar o disco (processo Ring 3): adia para o laco do escalonador e continua DEPOIS do `syscall`.
        unsafe { *PENDING_FS.get() = (f.rax, args); }
        unsafe { (*me).ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0) };
        unsafe { arch::resume_kernel(RAW_FS) }
    }
    // C3.174: Kernel Kit (semaforos, portas, areas, tempo, prioridade): estado global + escalonador, fora do `dispatch` puro
    if crate::syscall::is_kit_call(f.rax) { kkit_syscall(slot, me, proc, f, args); return; }
    let syscall_t0 = crate::diag::benchmark::read_tsc();
    let res = run_syscall(proc, f.rax, args);
    crate::diag::benchmark::record_syscall_dispatch(crate::diag::benchmark::read_tsc().saturating_sub(syscall_t0));
    if f.rax == crate::syscall::SYS_RODOVIA_RECEBER && !matches!(res, SysResult::Block) { recv_done(slot); }
    let nr_now = f.rax;
    match res {
        SysResult::DrvWait { status, buf } => {
            if slot != DRV_SLOT { f.rax = crate::proc::tree::EACCES as u64; return; } // so o processo-driver
            unsafe { *DRV_REPORT.get() = (status, buf); }
            unsafe { (*me).ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0) };
            unsafe { arch::resume_kernel(RAW_DRV) }
        }
        SysResult::Ret(v) => f.rax = v as u64,
        SysResult::MmioMap { bdf, bar } => {
            let mut frames = KernelFrames;
            f.rax = crate::platform::pci::mmio_map(&mut frames, &mut KernelDevices, proc.root, &mut proc.mmio, bdf, bar) as u64;
        }
        SysResult::DmaAlloc { pages, out_phys } => {
            let mut frames = KernelFrames;
            f.rax = match crate::platform::pci::dma_alloc(&mut frames, proc.root, &mut proc.dma_pages, pages) {
                Ok((va, pa)) => {
                    super::iommu::note_alloc(proc.pid, pa, pages);
                    let mut user = UserSpace::new(&mut frames, proc.root);
                    if crate::mem::uaccess::UserMem::write(&mut user, out_phys, &pa.to_le_bytes()).is_ok() { va } else { crate::platform::pci::EINVAL as u64 }
                }
                Err(e) => e as u64,
            };
        }
        SysResult::ShmAlloc { pages, out_phys } => {
            // C3.126: o chamador e o pai (se o pai tem CAP_DMA) veem as mesmas paginas no mesmo endereco
            let ppid = proc.parent;
            let parent = (0..MAX_PROCS).filter(|&j| j != slot).find_map(|j| unsafe { (*core::ptr::addr_of!((*PROCS.get())[j])).as_ref() }
                .filter(|p| p.pid == ppid && p.caps & CAP_DMA != 0).map(|p| (p.pid, p.root)));
            let mut owners = [(proc.pid, proc.root), (0, 0)];
            let n = if let Some(pp) = parent { owners[1] = pp; 2 } else { 1 };
            let mut frames = KernelFrames;
            f.rax = match unsafe { SHM.get() }.alloc(&mut frames, &owners[..n], pages) {
                Ok((va, pa)) => {
                    let mut user = UserSpace::new(&mut frames, proc.root);
                    if crate::mem::uaccess::UserMem::write(&mut user, out_phys, &pa.to_le_bytes()).is_ok() { va } else { crate::platform::pci::EINVAL as u64 }
                }
                Err(e) => e as u64,
            };
        }
        SysResult::AppSurfaceValidate { child_pid, va, bytes } => {
            let child = (0..MAX_PROCS).filter(|&j| j != slot).find_map(|j| unsafe { (*core::ptr::addr_of!((*PROCS.get())[j])).as_ref() }
                .filter(|p| p.pid == child_pid && p.parent == proc.pid).map(|p| p.pid));
            let valid = child.and_then(|pid| unsafe { SHM.get() }.surface_pages_at(va, pid, proc.pid))
                .is_some_and(|pages| bytes <= pages as u64 * PAGE_SIZE);
            f.rax = if valid { 0 } else { crate::platform::pci::EACCES as u64 };
        }
        SysResult::AppSurfaceRelease { va } => {
            // C3.188: o pai deixa de ser dono (desmapeia dele); se o filho ja morreu, os frames voltam agora. A validacao
            // (`surface_pages_at`) exige os dois donos, entao nenhuma leitura atrasada do pai passa depois disto.
            let mut frames = KernelFrames;
            f.rax = match unsafe { SHM.get() }.drop_owner(&mut frames, va, proc.pid, proc.root) {
                Ok(n) => { if n > 0 { kprintln!("[SHM] pid {} largou a superficie {:#x}: {} paginas devolvidas", proc.pid, va, n); } 0 }
                Err(e) => e as u64,
            };
        }
        SysResult::AppSurfaceAlloc { pages } => {
            // C3.163: somente o processo-pai com CAP_FB recebe o mapeamento espelhado.
            // Não é exigido nem delegado CAP_DMA; nenhum endereço físico sai do kernel.
            let ppid = proc.parent;
            let parent = (0..MAX_PROCS).filter(|&j| j != slot).find_map(|j| unsafe { (*core::ptr::addr_of!((*PROCS.get())[j])).as_ref() }
                .filter(|p| p.pid == ppid && p.caps & CAP_FB != 0).map(|p| (p.pid, p.root)));
            let mut frames = KernelFrames;
            if proc.caps & CAP_APP_SURFACE == 0 || parent.is_none() || unsafe { SHM.get() }.pages_of(proc.pid) != 0 {
                f.rax = crate::platform::pci::EACCES as u64;
            } else {
                let pp = parent.unwrap();
                f.rax = match unsafe { SHM.get() }.alloc(&mut frames, &[(proc.pid, proc.root), pp], pages) {
                    Ok((va, _physical_never_exposed)) => va,
                    Err(e) => e as u64,
                };
            }
        }
        SysResult::Busmaster { bdf, on } => {
            f.rax = match crate::platform::pci::set_busmaster(&mut KernelDevices, bdf, on) {
                Ok(()) if proc.track_busmaster(bdf, on) => { if on { super::iommu::attach(proc.pid, bdf) } else { super::iommu::detach(proc.pid, bdf) } 0 }
                Ok(()) => { let _ = crate::platform::pci::set_busmaster(&mut KernelDevices, bdf, false); crate::platform::pci::ENOMEM as u64 }
                Err(e) => e as u64,
            };
        }
        SysResult::Exit(code) => finish_current(RunResult::Exited(code)),
        SysResult::ThreadExit(code) => {
            // C3.134: na principal (ou no driver), terminar a thread e terminar o processo
            if main_slot == slot { finish_current(RunResult::Exited(code as u8)); }
            let tid = unsafe { (*me).tid };
            match proc.thread_codes.iter_mut().find(|e| e.0 == 0) {
                Some(e) => *e = (tid, code),
                None => kprintln!("[THREAD] pid {}: {} saidas de thread sem `thread_join`; o codigo da thread {} se perdeu", proc.pid, crate::proc::task::THREAD_CODES, tid),
            }
            unsafe { arch::resume_kernel(RAW_THREAD_EXIT) }
        }
        SysResult::ThreadJoin(tid) => {
            if let Some(e) = proc.thread_codes.iter_mut().find(|e| e.0 == tid) {
                let c = e.1; *e = (0, 0); f.rax = c as u64;
            } else if slot != DRV_SLOT && tid == unsafe { (*me).tid } {
                f.rax = (-35i64) as u64; // EDEADLK: esperar a si mesma
            } else {
                let live = slot != DRV_SLOT && (0..MAX_PROCS).any(|j| unsafe { (*core::ptr::addr_of!((*PROCS.get())[j])).as_ref() }
                    .is_some_and(|t| t.owner == Some(main_slot) && t.tid == tid));
                if live {
                    let qid = thread_join_queue_id(tid);
                    // Reexecuta a syscall ao acordar; a condicao e revalidada antes
                    // de bloquear, sob BKL, evitando perder a notificacao de saida.
                    unsafe { (*me).ctx = UserCtx::retry_syscall(f, arch::syscall_user_rsp()); }
                    if unsafe { (*GROUP.get()).sched.block_on_wait_queue(slot, qid) } {
                        unsafe { arch::resume_kernel(RAW_BLOCKED) }
                    } else { f.rax = crate::syscall::EAGAIN_THREAD as u64; }
                } else {
                    f.rax = crate::syscall::ESRCH as u64;
                }
            }
        }
        SysResult::IrqAttach { bdf } => {
            let class = KernelDevices.cfg_read(bdf, 0x08) >> 24;
            let (vendor, _) = crate::platform::pci::id_of(&mut KernelDevices, bdf).unwrap_or((0, 0));
            f.rax = if vendor != 0x8086 || class != 0x03 { crate::platform::pci::EACCES as u64 }
                else if !crate::arch::x86_64::smp_hw::lapic_ready() { crate::platform::pci::ENODEV as u64 }
                else if KernelDevices.cfg_read(bdf, 0x04) & 4 == 0 { kprintln!("[MSI] {:02x}:{:02x}.{} sem bus-master: a mensagem nao sairia", bdf >> 8, (bdf >> 3) & 31, bdf & 7); crate::platform::pci::ENODEV as u64 }
                else if unsafe { *IRQ_BIND.get() }.is_some_and(|(_, pid)| pid != proc.pid) { (-16i64) as u64 } // EBUSY
                else {
                    match crate::arch::x86_64::msi::enable(&mut KernelDevices, bdf, arch::apic_id_of(0), crate::arch::x86_64::msi::VEC_DEVICE) {
                        Some(cap) => {
                            unsafe { *IRQ_BIND.get() = Some((bdf, proc.pid)); }
                            IRQ_PENDING.store(false, Ordering::Release);
                            kprintln!("[MSI] {:02x}:{:02x}.{} -> vetor {:#x} na CPU 0 para '{}' (pid {}), capability em {:#x}", bdf >> 8, (bdf >> 3) & 31, bdf & 7, crate::arch::x86_64::msi::VEC_DEVICE, proc.name, proc.pid, cap);
                            0
                        }
                        None => crate::platform::pci::ENODEV as u64,
                    }
                };
        }
        SysResult::IrqWait { ms } => {
            if !unsafe { *IRQ_BIND.get() }.is_some_and(|(_, pid)| pid == proc.pid) || slot >= MAX_PROCS { f.rax = crate::platform::pci::EACCES as u64; return; }
            IRQ_WAITER.store(slot, Ordering::Release);
            if IRQ_PENDING.swap(false, Ordering::AcqRel) { IRQ_WAITER.store(usize::MAX, Ordering::Release); f.rax = 1; return; }
            if ms == 0 { IRQ_WAITER.store(usize::MAX, Ordering::Release); f.rax = 0; return; }
            // dorme ate a interrupcao (o tratador acorda via `group_step`, RAX = 1) ou ate o prazo (RAX = 0)
            unsafe { (*me).sleep_ms = ms; }
            unsafe { (*me).ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0) };
            unsafe { arch::resume_kernel(RAW_SLEEP) }
        }
        SysResult::Sleep(0) if slot < MAX_PROCS && !unsafe { GROUP.get() }.sched.has_runnable(now_ms(), |id| IPC.pending(id).unwrap_or(0)) => {
            // C3.130: ceder a vez sem ninguem esperando seria sair para o escalonador so para voltar ao mesmo processo
            // (com a trava global na mao). Continua na hora; ceder conta como ceder: o watchdog volta ao prazo inteiro.
            unsafe { *DEADLINE.get() = watchdog_deadline(ticks(), (*me).watchdog_ticks, 0); (*me).wd_left = 0; }
            f.rax = 0;
        }
        SysResult::Sleep(ms) => {
            // Continua DEPOIS da instrucao `syscall`, com RAX = 0.
            unsafe { (*me).sleep_ms = ms; }
            unsafe { (*me).ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0) };
            unsafe { arch::resume_kernel(RAW_SLEEP) }
        }
        SysResult::Power(op) => {
            kprintln!("[POWER] pid {} pediu {}", proc.pid, if op == 1 { "desligar" } else { "reiniciar" });
            // C22.4: o NextFS grava direto no disco; o cache do proprio disco (eMMC, NVMe) a interface descarrega antes de
            // pedir isto, por `SYS_BLK_IO` (flush), que passa pelo trabalhador de E/S. Daqui (dentro da syscall) o driver
            // de disco nao roda: um pedido a ele com outro em andamento falhava (Io). Nao retorna.
            if op == 1 { acpi_power_off() } else { acpi_reboot() }
        }
        SysResult::Tree(req) => {
            // Precisa do escalonador: o laco de `run_group` executa e preenche RAX no contexto salvo.
            unsafe { *PENDING_TREE.get() = Some(req); }
            unsafe { (*me).ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0) };
            unsafe { arch::resume_kernel(RAW_TREE) }
        }
        SysResult::Block => {
            // C27: espera com prazo (`SYS_RODOVIA_RECEBER`): vencido, volta já com -ETIMEDOUT
            if !recv_block(slot, f, nr_now, args[2]) { return; }
            // Guarda o contexto de modo que, ao voltar, a instrucao `syscall` rode de novo.
            unsafe { (*me).ctx = UserCtx::retry_syscall(f, arch::syscall_user_rsp()) };
            unsafe { arch::resume_kernel(RAW_BLOCKED) }
        }
    }
}
