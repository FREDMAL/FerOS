//! Syscalls dos objetos do kernel (`kobj`: semáforos, portas, áreas, fontes de tempo) e os efeitos
//! delas no escalonador (acordar, herança de prioridade, limpeza quando um grupo morre).

use super::*;

// ───────────────────────────────────────────── C3.174: Kernel Kit (BeOS/Haiku)
/// Semaforos, portas, areas e fontes de tempo de todos os teams (regras em `Ke/kkit`, testadas no host).
pub(super) static KKIT: Global<crate::kobj::KernelKit> = Global::new(crate::kobj::KernelKit::new());

/// Aplica os efeitos de uma operacao do Kit: acorda quem ganhou (ou perdeu) e recalcula a heranca de prioridade.
/// Devolve a maior prioridade efetiva entre os acordados (0 = ninguem).
pub(super) fn kkit_apply(g: &mut Group, fx: &crate::kobj::Effects) -> u8 {
    let mut top = 0u8;
    for s in fx.woken.iter() { if g.sched.wake_waiter(s) { top = top.max(g.sched.effective(s)); } }
    if fx.pi_dirty {
        let inh = unsafe { KKIT.get() }.inheritance(&g.sched.base_priorities());
        for (s, p) in inh.iter().enumerate() { g.sched.set_inherited(s, *p); }
    }
    top
}

pub(super) fn kkit_slot_died(g: &mut Group, slot: usize) {
    if slot >= MAX_PROCS { return; }
    let mut fx = crate::kobj::Effects::default();
    unsafe { KKIT.get() }.thread_died(slot, &mut fx);
    g.sched.set_inherited(slot, 0);
    kkit_apply(g, &fx);
}

pub(super) fn kkit_team_died(pid: u32, name: &str) {
    let mut fx = crate::kobj::Effects::default();
    let (s, p, a) = unsafe { KKIT.get() }.team_died(pid, &mut fx);
    if s + p + a > 0 { kprintln!("[KKIT] '{}' (pid {}) terminou: {} semaforo(s), {} porta(s), {} area(s) apagados; {} thread(s) acordada(s)", name, pid, s, p, a, fx.woken.len()); }
    kkit_apply(unsafe { GROUP.get() }, &fx);
}

/// Copia um nome (ate 64 bytes) do usuario.
pub(super) fn kkit_name(root: u64, ptr: u64, len: u64) -> Result<crate::kobj::Name, i64> {
    if len == 0 { return Ok(crate::kobj::name("")); }
    if len > 64 { return Err(crate::kobj::KitError::BadValue.code()); }
    let mut b = [0u8; 64];
    let mut frames = KernelFrames;
    let user = UserSpace::new(&mut frames, root);
    crate::mem::uaccess::UserMem::read(&user, ptr, &mut b[..len as usize]).map_err(|_| EFAULT)?;
    Ok(crate::kobj::Name::from_bytes(&b[..len as usize]))
}

pub(super) fn kkit_write_user(root: u64, ptr: u64, data: &[u8]) -> bool {
    let mut frames = KernelFrames;
    let mut user = UserSpace::new(&mut frames, root);
    crate::mem::uaccess::UserMem::write(&mut user, ptr, data).is_ok()
}

pub(super) fn kkit_user_ok(root: u64, ptr: u64, len: u64, write: bool) -> bool {
    let mut frames = KernelFrames;
    let user = UserSpace::new(&mut frames, root);
    crate::mem::uaccess::UserMem::check(&user, ptr, len, write).is_ok()
}

pub(super) const EFAULT: i64 = -14;

/// C18: desde quando (us) cada thread espera num semaforo ou porta (0 = nao espera).
static KKIT_WAIT_SINCE: [AtomicU64; MAX_PROCS] = [const { AtomicU64::new(0) }; MAX_PROCS];
/// Espera a partir da qual vira linha `[LAT]`: a interface nunca deveria esperar; os outros so quando a porta de
/// destino estava cheia (quem escreve fica parado).
const LAT_KKIT_MS: u64 = 16;

/// C22.3: `fer.afinidade=0` desliga a escolha de processadores (todos rodam em qualquer um, como antes).
pub static AFFINITY_ON: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub fn set_affinity_enabled(on: bool) { AFFINITY_ON.store(on, Ordering::Relaxed); }

fn note_kkit_wait(name: &str, pid: u32, nr: u64, id: i32, ms: u64, ret: i64) {
    use crate::syscall::{SYS_ACQUIRE_SEM, SYS_WRITE_PORT};
    use crate::kobj::KitError;
    if ms < LAT_KKIT_MS || !(name == "fer" || nr == SYS_WRITE_PORT) { return; }
    // C22.3: prazo vencido numa espera COM prazo (o sono da interface na porta "acorda") é o esperado, não atraso
    if ret == KitError::TimedOut.code() { return; }
    let what = match nr { SYS_ACQUIRE_SEM => "semaforo", SYS_WRITE_PORT => "porta (escrita, cheia)", _ => "porta (leitura)" };
    super::lat!("[LAT] {} {} esperado por '{}' pid {} durante {} ms (resultado {})", what, id, name, pid, ms, ret);
}

/// C3.174: executa uma syscall do Kernel Kit (com a trava global). Pode nao voltar: bloquear (semaforo/porta) e
/// dormir (`snooze_until`) voltam ao escalonador; ao acordar a syscall e reexecutada e o Kit conclui.
pub(super) fn kkit_syscall(slot: usize, me: *mut Process, proc: &mut Process, f: &mut SyscallFrame, a: [u64; 6]) {
    use crate::kobj::{self, area, port, Effects, KitError, Outcome};
    use crate::syscall::*;
    let nr = f.rax;
    let g = unsafe { GROUP.get() };
    let kk = unsafe { KKIT.get() };
    let (team, root) = (proc.pid, proc.root);
    let now = now_us();
    let mut fx = Effects::default();
    // o driver de disco (DRV_SLOT) nao bloqueia no Kit: as esperas dele sao o protocolo proprio
    let tslot = if slot < MAX_PROCS { slot } else { usize::MAX };
    let ret = |r: Result<i64, KitError>| Outcome::Ret(r.unwrap_or_else(|e| e.code()));
    // C22.8: sandbox (navegador): só os objetos do próprio processo
    let sandboxed = proc.caps & CAP_SANDBOX != 0 && proc.caps & CAP_FS == 0;
    let denied = sandboxed && !kk.sandbox_allows(team, nr, &a);
    let out = match nr {
        _ if denied => Outcome::Ret(KitError::NotAllowed.code()),
        SYS_CREATE_SEM => Outcome::Ret(match kkit_name(root, a[1], a[2]) { Ok(n) => kk.create_sem(team, a[0] as i32, n, a[3] as u32), Err(e) => e }),
        SYS_DELETE_SEM => Outcome::Ret(kk.delete_sem(team, a[0] as i32, &mut fx)),
        SYS_ACQUIRE_SEM => kk.acquire_sem(tslot, a[0] as i32, a[1] as i32, a[2] as u32, a[3], now, &mut fx),
        SYS_RELEASE_SEM => Outcome::Ret(kk.release_sem(a[0] as i32, a[1] as i32, &mut fx)),
        SYS_GET_SEM_COUNT => Outcome::Ret(kk.sem_count(a[0] as i32)),
        SYS_CREATE_PORT => Outcome::Ret(match kkit_name(root, a[1], a[2]) { Ok(n) => kk.create_port(team, a[0] as i32, n), Err(e) => e }),
        SYS_DELETE_PORT => Outcome::Ret(kk.delete_port(team, a[0] as i32, &mut fx)),
        SYS_CLOSE_PORT => Outcome::Ret(kk.close_port(team, a[0] as i32, &mut fx)),
        SYS_WRITE_PORT => {
            let len = a[3] as usize;
            let mut buf = [0u8; port::MAX_MESSAGE];
            if len > port::MAX_MESSAGE { Outcome::Ret(KitError::BadValue.code()) }
            else if len > 0 && !{ let mut fr = KernelFrames; let u = UserSpace::new(&mut fr, root); crate::mem::uaccess::UserMem::read(&u, a[2], &mut buf[..len]).is_ok() } { Outcome::Ret(EFAULT) }
            else { kk.write_port(tslot, a[0] as i32, a[1] as i32, &buf[..len], a[4] as u32, a[5], now, &mut fx) }
        }
        SYS_READ_PORT => {
            let size = (a[3] as usize).min(port::MAX_MESSAGE);
            if (size > 0 && !kkit_user_ok(root, a[2], size as u64, true)) || (a[1] != 0 && !kkit_user_ok(root, a[1], 4, true)) { Outcome::Ret(EFAULT) }
            else {
                let mut buf = [0u8; port::MAX_MESSAGE];
                let (o, code) = kk.read_port(tslot, a[0] as i32, &mut buf[..size], false, a[4] as u32, a[5], now, &mut fx);
                if let Outcome::Ret(n) = o {
                    if n >= 0 {
                        let k = (n as usize).min(size);
                        if (k > 0 && !kkit_write_user(root, a[2], &buf[..k])) || (a[1] != 0 && !kkit_write_user(root, a[1], &code.to_le_bytes())) { f.rax = EFAULT as u64; }
                    }
                }
                o
            }
        }
        SYS_PORT_INFO => match a[1] {
            0 => ret(kk.ports.get(a[0] as i32).map(|p| p.count() as i64)),
            1 => ret(kk.ports.get(a[0] as i32).map(|p| p.capacity as i64)),
            2 => kk.read_port(tslot, a[0] as i32, &mut [], true, a[2] as u32, a[3], now, &mut fx).0,
            _ => Outcome::Ret(KitError::BadValue.code()),
        },
        SYS_FIND_PORT => Outcome::Ret(match kkit_name(root, a[0], a[1]) { Ok(n) => kk.ports.find(&n).filter(|&id| !sandboxed || kk.ports.get(id).is_ok_and(|p| p.team == team)).map_or(KitError::BadPortId.code(), |id| id as i64), Err(e) => e }),
        SYS_CREATE_AREA => {
            let (pages, prot) = (a[2] as u32, a[3] as u32);
            match (kkit_name(root, a[0], a[1]), kk.areas.validate_new(pages, prot)) {
                (Err(e), _) => Outcome::Ret(e),
                (_, Err(e)) => Outcome::Ret(e.code()),
                (Ok(_), _) if !kkit_user_ok(root, a[4], 8, true) => Outcome::Ret(EFAULT),
                (Ok(n), Ok(())) => {
                    let mut frames = KernelFrames;
                    match unsafe { SHM.get() }.alloc(&mut frames, &[(team, root)], pages) {
                        Err(e) => Outcome::Ret(e),
                        Ok((va, _)) => match kk.areas.insert(team, n, va, pages, prot, None) {
                            Ok(id) => { kkit_write_user(root, a[4], &va.to_le_bytes()); Outcome::Ret(id as i64) }
                            Err(e) => { let _ = unsafe { SHM.get() }.drop_owner(&mut frames, va, team, root); Outcome::Ret(e.code()) }
                        },
                    }
                }
            }
        }
        SYS_CLONE_AREA => {
            let prot = a[3] as u32;
            match (kkit_name(root, a[0], a[1]), kk.areas.can_clone(team, a[2] as i32)) {
                (Err(e), _) => Outcome::Ret(e),
                (_, Err(e)) => Outcome::Ret(e.code()),
                (Ok(_), _) if !kkit_user_ok(root, a[4], 16, true) || prot & (area::B_READ_AREA | area::B_WRITE_AREA) == 0 => Outcome::Ret(KitError::BadValue.code()),
                (Ok(n), Ok(src)) => {
                    let mut frames = KernelFrames;
                    match unsafe { SHM.get() }.map_owner(&mut frames, src.address, team, root, prot & area::B_WRITE_AREA != 0) {
                        Err(e) => Outcome::Ret(e),
                        Ok(_) => match kk.areas.insert(team, n, src.address, src.pages, prot, Some(src.id)) {
                            Ok(id) => {
                                // devolve [endereco, paginas]: quem clona nao sabe o tamanho da area de origem
                                let mut out = [0u8; 16];
                                out[..8].copy_from_slice(&src.address.to_le_bytes());
                                out[8..].copy_from_slice(&(src.pages as u64).to_le_bytes());
                                kkit_write_user(root, a[4], &out);
                                Outcome::Ret(id as i64)
                            }
                            Err(e) => { let _ = unsafe { SHM.get() }.drop_owner(&mut frames, src.address, team, root); Outcome::Ret(e.code()) }
                        },
                    }
                }
            }
        }
        SYS_DELETE_AREA => match kk.areas.remove(team, a[0] as i32) {
            Err(e) => Outcome::Ret(e.code()),
            Ok(ar) => { let mut frames = KernelFrames; let _ = unsafe { SHM.get() }.drop_owner(&mut frames, ar.address, team, root); Outcome::Ret(0) }
        },
        SYS_AREA_FOR => Outcome::Ret(kk.areas.area_for(team, a[0]).map_or(KitError::BadAreaId.code(), |id| id as i64)),
        SYS_SYSTEM_TIME => Outcome::Ret(now as i64),
        SYS_SNOOZE_UNTIL => {
            if a[0] <= now || slot >= MAX_PROCS { Outcome::Ret(0) } else {
                let ms = (a[0] - now).div_ceil(1000).min(MAX_SLEEP_MS);
                unsafe { (*me).sleep_ms = ms; (*me).ctx = UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0); }
                unsafe { arch::resume_kernel(RAW_SLEEP) }
            }
        }
        SYS_SET_THREAD_PRIORITY => {
            let (tid, prio) = (a[0] as u32, a[1] as i64);
            // C22.3: a[2] = processadores permitidos (bit por processador; 0 = não mexe); u64::MAX = só pergunta quais
            // processadores estão no ar. Usado para os drivers em processo próprio (toque, som) trabalharem num
            // processador que a interface não usa: o desenho dela nunca é interrompido por eles.
            let online = { let n = crate::arch::x86_64::smp_hw::stats().0.clamp(1, 32); if n >= 32 { u32::MAX } else { (1u32 << n) - 1 } };
            if a[2] == u64::MAX { Outcome::Ret(online as i64) } else {
            let team_slot = owner_of(slot);
            let target = if slot >= MAX_PROCS { None } else if tid == 0 { Some(slot) } else {
                (0..MAX_PROCS).find(|&j| unsafe { (*core::ptr::addr_of!((*PROCS.get())[j])).as_ref() }
                    .is_some_and(|t| (t.tid == tid || (t.owner.is_none() && t.pid == tid)) && owner_of(j) == team_slot))
            };
            match target {
                None => Outcome::Ret(KitError::BadThreadId.code()),
                Some(j) => {
                    let old = g.sched.be_priority(j).unwrap_or(0) as i64;
                    if prio >= 0 {
                        g.sched.set_be_priority(j, prio.min(255) as u8);
                        let inh = kk.inheritance(&g.sched.base_priorities());
                        for (s, p) in inh.iter().enumerate() { g.sched.set_inherited(s, *p); }
                        if j == slot { RUN_PRIO[arch::cpu()].store(g.sched.effective(j).max(1), Ordering::Release); }
                        else if !g.sched.is_running(j) && g.sched.state(j) == TaskState::Ready { make_room_for_priority(g.sched.effective(j)); }
                    }
                    let m = (a[2] as u32) & online;
                    if a[2] != 0 && m == 0 { Outcome::Ret(KitError::BadValue.code()) } else {
                        if a[2] != 0 && AFFINITY_ON.load(Ordering::Relaxed) { g.sched.set_affinity(j, m); }
                        Outcome::Ret(old)
                    }
                }
            }
            }
        }
        SYS_TIME_SOURCE => match a[0] {
            0 => Outcome::Ret(match kkit_name(root, a[1], a[2]) { Ok(n) => kk.tsrc.create(team, n, now).map_or_else(|e| e.code(), |id| id as i64), Err(e) => e }),
            1 => ret(kk.tsrc.publish(team, a[1] as i32, a[2] as i64, a[3], a[4] as u32, a[4] >> 32 != 0).map(|_| 0)),
            2 => match kk.tsrc.get(a[1] as i32) {
                Ok(t) if kkit_write_user(root, a[2], &t.perf_at(now).to_le_bytes()) => Outcome::Ret(0),
                Ok(_) => Outcome::Ret(EFAULT),
                Err(e) => Outcome::Ret(e.code()),
            },
            3 => match kk.tsrc.get(a[1] as i32).map(|t| t.real_for(a[2] as i64)) {
                Ok(Some(r)) if kkit_write_user(root, a[3], &r.to_le_bytes()) => Outcome::Ret(0),
                Ok(Some(_)) => Outcome::Ret(EFAULT),
                Ok(None) => Outcome::Ret(KitError::WouldBlock.code()),
                Err(e) => Outcome::Ret(e.code()),
            },
            4 => ret(kk.tsrc.delete(team, a[1] as i32).map(|_| 0)),
            _ => Outcome::Ret(KitError::BadValue.code()),
        },
        _ => Outcome::Ret(crate::syscall::ENOSYS),
    };
    // efeitos: acordar, heranca, e dar a vez a quem acordou com prioridade bem maior (tempo real sempre)
    let top = kkit_apply(g, &fx);
    let no_resched = nr == SYS_RELEASE_SEM && a[2] as u32 & kobj::B_DO_NOT_RESCHEDULE != 0;
    if top > 0 && !no_resched {
        let mine = RUN_PRIO[arch::cpu()].load(Ordering::Acquire);
        if top >= crate::sched::engine::B_FIRST_REAL_TIME_PRIORITY || top >= mine.saturating_add(10) { make_room_for_priority(top); } else { wake_idle_if_work(); }
    } else if !fx.woken.is_empty() { wake_idle_if_work(); }
    // C18: quanto tempo esta thread ficou esperando neste semaforo/porta (a syscall e refeita a cada despertar)
    if slot < MAX_PROCS && matches!(nr, SYS_ACQUIRE_SEM | SYS_READ_PORT | SYS_WRITE_PORT) {
        match out {
            Outcome::Block { .. } => { let _ = KKIT_WAIT_SINCE[slot].compare_exchange(0, now.max(1), Ordering::AcqRel, Ordering::Acquire); }
            Outcome::Ret(v) => {
                let t0 = KKIT_WAIT_SINCE[slot].swap(0, Ordering::AcqRel);
                if t0 != 0 { note_kkit_wait(proc.name, proc.pid, nr, a[0] as i32, now.saturating_sub(t0) / 1000, v); }
            }
        }
    }
    match out {
        Outcome::Ret(v) => { if f.rax != EFAULT as u64 || v < 0 { f.rax = v as u64; } }
        Outcome::Block { queue, deadline } => {
            unsafe { (*me).ctx = UserCtx::retry_syscall(f, arch::syscall_user_rsp()); }
            let wake_ms = if deadline == u64::MAX { 0 } else { deadline.div_ceil(1000).max(1) };
            if slot < MAX_PROCS && g.sched.block_on_wait_queue_until(slot, queue, wake_ms) { unsafe { arch::resume_kernel(RAW_BLOCKED) } }
            let mut fx2 = Effects::default();
            kk.cancel_wait(tslot, &mut fx2);
            kkit_apply(g, &fx2);
            f.rax = KitError::WouldBlock.code() as u64;
        }
    }
}
