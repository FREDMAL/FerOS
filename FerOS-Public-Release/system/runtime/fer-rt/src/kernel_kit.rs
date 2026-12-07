//! C3.174 — **Kernel Kit** para programas em Ring 3: semáforos, portas, áreas, fontes de tempo, `system_time`,
//! `snooze_until` e prioridade de threads, com a semântica do BeOS/Haiku (`OS.h`). O kernel implementa as regras em
//! `kernel/src/Ke/kkit` (testadas no host); aqui só há as syscalls e tipos com RAII.
//!
//! ```ignore
//! use fer_rt::kernel_kit::*;
//! let frames = Port::create(8, "video:frames")?;            // fila de buffers prontos
//! let buffers = Area::create("video:buffers", 1024, B_READ_AREA | B_WRITE_AREA | B_CLONEABLE_AREA)?;
//! set_thread_priority(0, B_REAL_TIME_DISPLAY_PRIORITY)?;      // o apresentador de vídeo
//! frames.write(buffer_index, &timestamp.to_le_bytes())?;     // só o índice e o carimbo; os pixels ficam na área
//! ```
use crate::abi::*;
use crate::sys::syscall6;
use core::sync::atomic::{AtomicI32, Ordering};

// ───── prioridades (mesmos valores do BeOS) ─────
/// Fundo: só roda quando nada mais pode.
pub const B_IDLE_PRIORITY: i32 = 0;
pub const B_LOWEST_ACTIVE_PRIORITY: i32 = 1;
pub const B_LOW_PRIORITY: i32 = 5;
pub const B_NORMAL_PRIORITY: i32 = 10;
pub const B_DISPLAY_PRIORITY: i32 = 15;
pub const B_URGENT_DISPLAY_PRIORITY: i32 = 20;
/// Tempo real a partir daqui: precedência estrita sobre todo o tempo compartilhado (e sobre a interface).
pub const B_REAL_TIME_DISPLAY_PRIORITY: i32 = 100;
pub const B_URGENT_PRIORITY: i32 = 110;
pub const B_REAL_TIME_PRIORITY: i32 = 120;

// ───── flags ─────
pub const B_CAN_INTERRUPT: u32 = 0x1;
pub const B_DO_NOT_RESCHEDULE: u32 = 0x2;
pub const B_RELATIVE_TIMEOUT: u32 = 0x8;
pub const B_ABSOLUTE_TIMEOUT: u32 = 0x10;
pub const B_INFINITE_TIMEOUT: u64 = i64::MAX as u64;
/// Semáforo-mutex com herança de prioridade (extensão FerOS).
pub const SEM_INHERIT_PRIORITY: u32 = 0x1000;
pub const B_READ_AREA: u32 = 1;
pub const B_WRITE_AREA: u32 = 2;
pub const B_CLONEABLE_AREA: u32 = 0x100;
pub const MAX_PORT_MESSAGE: usize = 1024;
pub const PAGE_SIZE: usize = 4096;

/// Erros do Kit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitErr { BadValue, NoMemory, NotAllowed, WouldBlock, TimedOut, BadSemId, BadPortId, BadAreaId, NoMoreSems, NoMorePorts, BadThreadId, Fault, Other(i64) }

impl KitErr {
    pub fn from_code(c: i64) -> KitErr {
        match c {
            -22 => KitErr::BadValue, -12 => KitErr::NoMemory, -1 => KitErr::NotAllowed, -11 => KitErr::WouldBlock, -110 => KitErr::TimedOut,
            -3 => KitErr::BadThreadId, -14 => KitErr::Fault, -1001 => KitErr::BadSemId, -1002 => KitErr::BadPortId, -1003 => KitErr::BadAreaId,
            -1004 => KitErr::NoMoreSems, -1005 => KitErr::NoMorePorts, c => KitErr::Other(c),
        }
    }
}

fn check(r: i64) -> Result<i64, KitErr> { if r < 0 { Err(KitErr::from_code(r)) } else { Ok(r) } }
fn sc(nr: u64, a: [u64; 6]) -> i64 { unsafe { syscall6(nr, a) } }

// ───── tempo ─────
/// Microssegundos desde o boot.
pub fn system_time() -> u64 { sc(SYS_SYSTEM_TIME, [0; 6]) as u64 }
/// Dorme até o instante absoluto `t` (µs de `system_time`).
pub fn snooze_until(t: u64) { sc(SYS_SNOOZE_UNTIL, [t, 0, 0, 0, 0, 0]); }
/// Dorme `us` microssegundos.
pub fn snooze(us: u64) { snooze_until(system_time().saturating_add(us)); }

// ───── threads ─────
/// Muda a prioridade da thread `tid` (0 = a chamadora) deste processo; devolve a anterior.
pub fn set_thread_priority(tid: u32, priority: i32) -> Result<i32, KitErr> {
    check(sc(SYS_SET_THREAD_PRIORITY, [tid as u64, priority.clamp(0, 120) as u64, 0, 0, 0, 0])).map(|v| v as i32)
}
/// C22.3: processadores em que a thread `tid` (0 = a atual) pode rodar (um bit por processador).
pub fn set_thread_affinity(tid: u32, mask: u32) -> Result<(), KitErr> {
    check(sc(SYS_SET_THREAD_PRIORITY, [tid as u64, (-1i64) as u64, mask as u64, 0, 0, 0])).map(|_| ())
}
/// C22.3: processadores no ar (um bit por processador).
pub fn online_cpus() -> u32 { check(sc(SYS_SET_THREAD_PRIORITY, [0, (-1i64) as u64, u64::MAX, 0, 0, 0])).map_or(1, |v| v as u32) }
/// C22.3: o processador reservado aos drivers em processo próprio (o último; `None` com um processador só).
pub fn driver_cpu_mask() -> Option<u32> {
    let m = online_cpus();
    if m.count_ones() < 2 { return None; }
    Some(1u32 << (31 - m.leading_zeros()))
}
pub fn thread_priority(tid: u32) -> Result<i32, KitErr> { check(sc(SYS_SET_THREAD_PRIORITY, [tid as u64, (-1i64) as u64, 0, 0, 0, 0])).map(|v| v as i32) }

// ───── semáforos ─────
/// Semáforo contador. Apagado ao sair do escopo (quem esperava acorda com `BadSemId`).
pub struct Sem { id: i32, owned: bool }

impl Sem {
    pub fn new(count: i32, name: &str) -> Result<Sem, KitErr> { Self::with_flags(count, name, 0) }
    /// Mutex (contagem 1) com herança de prioridade: quem o detém herda a prioridade de quem espera.
    pub fn new_mutex(name: &str) -> Result<Sem, KitErr> { Self::with_flags(1, name, SEM_INHERIT_PRIORITY) }
    pub fn with_flags(count: i32, name: &str, flags: u32) -> Result<Sem, KitErr> {
        let id = check(sc(SYS_CREATE_SEM, [count as u64, name.as_ptr() as u64, name.len() as u64, flags as u64, 0, 0]))?;
        Ok(Sem { id: id as i32, owned: true })
    }
    /// Usa um semáforo criado por outro (não apaga ao sair do escopo).
    pub fn from_id(id: i32) -> Sem { Sem { id, owned: false } }
    pub fn id(&self) -> i32 { self.id }
    pub fn acquire(&self) -> Result<(), KitErr> { self.acquire_etc(1, 0, 0) }
    /// `acquire_sem_etc`: `flags` com `B_RELATIVE_TIMEOUT`/`B_ABSOLUTE_TIMEOUT` e `timeout` em µs.
    pub fn acquire_etc(&self, count: i32, flags: u32, timeout: u64) -> Result<(), KitErr> {
        check(sc(SYS_ACQUIRE_SEM, [self.id as u64, count as u64, flags as u64, timeout, 0, 0])).map(|_| ())
    }
    pub fn try_acquire(&self) -> bool { self.acquire_etc(1, B_RELATIVE_TIMEOUT, 0).is_ok() }
    pub fn release(&self) -> Result<(), KitErr> { self.release_etc(1, 0) }
    pub fn release_etc(&self, count: i32, flags: u32) -> Result<(), KitErr> { check(sc(SYS_RELEASE_SEM, [self.id as u64, count as u64, flags as u64, 0, 0, 0])).map(|_| ()) }
    /// Livres menos as pedidas por quem espera (negativo = há fila).
    pub fn count(&self) -> Result<i32, KitErr> { let r = sc(SYS_GET_SEM_COUNT, [self.id as u64, 0, 0, 0, 0, 0]); if r <= -1001 && r >= -1005 { Err(KitErr::from_code(r)) } else { Ok(r as i32) } }
}

impl Drop for Sem { fn drop(&mut self) { if self.owned { sc(SYS_DELETE_SEM, [self.id as u64, 0, 0, 0, 0, 0]); } } }

/// "Benaphore" (técnica clássica do BeOS): mutex que só entra no kernel quando há disputa. Sem disputa, travar e
/// destravar são uma operação atômica. O semáforo por trás tem herança de prioridade.
pub struct Benaphore { count: AtomicI32, sem: Sem }

impl Benaphore {
    pub fn new(name: &str) -> Result<Benaphore, KitErr> { Ok(Benaphore { count: AtomicI32::new(0), sem: Sem::with_flags(0, name, SEM_INHERIT_PRIORITY)? }) }
    pub fn lock(&self) -> Result<(), KitErr> {
        if self.count.fetch_add(1, Ordering::Acquire) > 0 { self.sem.acquire()?; }
        Ok(())
    }
    /// C3.176: pega só se estiver livre (nunca dorme). Uma thread de tempo real usa isto para nunca esperar uma de
    /// prioridade menor que esteja segurando o benaphore (inversão de prioridade).
    pub fn try_lock(&self) -> bool { self.count.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() }
    pub fn unlock(&self) -> Result<(), KitErr> {
        if self.count.fetch_sub(1, Ordering::Release) > 1 { self.sem.release()?; }
        Ok(())
    }
}

// ───── portas ─────
/// Porta: fila de mensagens (código i32 + até 1024 bytes). Apagada ao sair do escopo se foi criada aqui.
pub struct Port { id: i32, owned: bool }

impl Port {
    pub fn create(capacity: i32, name: &str) -> Result<Port, KitErr> {
        let id = check(sc(SYS_CREATE_PORT, [capacity as u64, name.as_ptr() as u64, name.len() as u64, 0, 0, 0]))?;
        Ok(Port { id: id as i32, owned: true })
    }
    pub fn find(name: &str) -> Result<Port, KitErr> {
        let id = check(sc(SYS_FIND_PORT, [name.as_ptr() as u64, name.len() as u64, 0, 0, 0, 0]))?;
        Ok(Port { id: id as i32, owned: false })
    }
    pub fn from_id(id: i32) -> Port { Port { id, owned: false } }
    pub fn id(&self) -> i32 { self.id }
    pub fn write(&self, code: i32, data: &[u8]) -> Result<(), KitErr> { self.write_etc(code, data, 0, 0) }
    pub fn write_etc(&self, code: i32, data: &[u8], flags: u32, timeout: u64) -> Result<(), KitErr> {
        check(sc(SYS_WRITE_PORT, [self.id as u64, code as u32 as u64, data.as_ptr() as u64, data.len() as u64, flags as u64, timeout])).map(|_| ())
    }
    /// Lê a próxima mensagem; devolve (código, tamanho real). Copia o que couber em `buf`.
    pub fn read(&self, buf: &mut [u8]) -> Result<(i32, usize), KitErr> { self.read_etc(buf, 0, 0) }
    pub fn read_etc(&self, buf: &mut [u8], flags: u32, timeout: u64) -> Result<(i32, usize), KitErr> {
        let mut code = 0i32;
        let n = check(sc(SYS_READ_PORT, [self.id as u64, &mut code as *mut i32 as u64, buf.as_mut_ptr() as u64, buf.len() as u64, flags as u64, timeout]))?;
        Ok((code, n as usize))
    }
    pub fn count(&self) -> Result<usize, KitErr> { check(sc(SYS_PORT_INFO, [self.id as u64, 0, 0, 0, 0, 0])).map(|v| v as usize) }
    /// `port_buffer_size_etc`: tamanho da próxima mensagem, esperando por ela conforme `flags`/`timeout`.
    pub fn buffer_size_etc(&self, flags: u32, timeout: u64) -> Result<usize, KitErr> { check(sc(SYS_PORT_INFO, [self.id as u64, 2, flags as u64, timeout, 0, 0])).map(|v| v as usize) }
    pub fn close(&self) -> Result<(), KitErr> { check(sc(SYS_CLOSE_PORT, [self.id as u64, 0, 0, 0, 0, 0])).map(|_| ()) }
}

impl Drop for Port { fn drop(&mut self) { if self.owned { sc(SYS_DELETE_PORT, [self.id as u64, 0, 0, 0, 0, 0]); } } }

// ───── áreas ─────
/// Área de memória (mesmo endereço em todos os teams que a enxergam). Desmapeada ao sair do escopo.
pub struct Area { id: i32, addr: *mut u8, len: usize }

impl Area {
    pub fn create(name: &str, pages: u32, protection: u32) -> Result<Area, KitErr> {
        let mut addr = 0u64;
        let id = check(sc(SYS_CREATE_AREA, [name.as_ptr() as u64, name.len() as u64, pages as u64, protection as u64, &mut addr as *mut u64 as u64, 0]))?;
        Ok(Area { id: id as i32, addr: addr as *mut u8, len: pages as usize * PAGE_SIZE })
    }
    /// Mapeia neste team a área `source` de outro (precisa de `B_CLONEABLE_AREA`); sem `B_WRITE_AREA` fica só leitura.
    pub fn clone_from(name: &str, source: i32, protection: u32) -> Result<Area, KitErr> {
        // o kernel devolve [endereco, paginas]
        let mut out = [0u64; 2];
        let id = check(sc(SYS_CLONE_AREA, [name.as_ptr() as u64, name.len() as u64, source as u64, protection as u64, out.as_mut_ptr() as u64, 0]))?;
        Ok(Area { id: id as i32, addr: out[0] as *mut u8, len: out[1] as usize * PAGE_SIZE })
    }
    pub fn id(&self) -> i32 { self.id }
    pub fn address(&self) -> *mut u8 { self.addr }
    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
    /// Id da área deste team que contém `addr`.
    pub fn area_for(addr: *const u8) -> Result<i32, KitErr> { check(sc(SYS_AREA_FOR, [addr as u64, 0, 0, 0, 0, 0])).map(|v| v as i32) }
}

impl Drop for Area { fn drop(&mut self) { sc(SYS_DELETE_AREA, [self.id as u64, 0, 0, 0, 0, 0]); } }

// ───── fontes de tempo (relógio de mídia) ─────
/// Fonte de tempo do kernel: liga o tempo de apresentação ao tempo real. `TimeSource::system()` é o relógio do sistema.
pub struct TimeSource { id: i32, owned: bool }

pub const DRIFT_ONE: u32 = 1 << 16;

impl TimeSource {
    pub fn system() -> TimeSource { TimeSource { id: 0, owned: false } }
    pub fn create(name: &str) -> Result<TimeSource, KitErr> {
        let id = check(sc(SYS_TIME_SOURCE, [0, name.as_ptr() as u64, name.len() as u64, 0, 0, 0]))?;
        Ok(TimeSource { id: id as i32, owned: true })
    }
    pub fn from_id(id: i32) -> TimeSource { TimeSource { id, owned: false } }
    pub fn id(&self) -> i32 { self.id }
    /// Publica a âncora (tempo de apresentação `perf` acontece no instante real `real`) e a velocidade (16.16).
    pub fn publish(&self, perf: i64, real: u64, drift: u32, running: bool) -> Result<(), KitErr> {
        check(sc(SYS_TIME_SOURCE, [1, self.id as u64, perf as u64, real, drift as u64 | (running as u64) << 32, 0])).map(|_| ())
    }
    /// Tempo de apresentação agora.
    pub fn now(&self) -> Result<i64, KitErr> {
        let mut v = 0i64;
        check(sc(SYS_TIME_SOURCE, [2, self.id as u64, &mut v as *mut i64 as u64, 0, 0, 0]))?;
        Ok(v)
    }
    /// Instante real (µs de `system_time`) em que o tempo de apresentação `perf` acontece (`WouldBlock` = parada).
    pub fn real_time_for(&self, perf: i64) -> Result<u64, KitErr> {
        let mut v = 0u64;
        check(sc(SYS_TIME_SOURCE, [3, self.id as u64, perf as u64, &mut v as *mut u64 as u64, 0, 0]))?;
        Ok(v)
    }
    /// Dorme até o tempo de apresentação `perf` menos `latency` µs (o "acordar a tempo" de um nó de mídia).
    pub fn snooze_until_perf(&self, perf: i64, latency: u64) -> Result<(), KitErr> {
        snooze_until(self.real_time_for(perf)?.saturating_sub(latency));
        Ok(())
    }
}

impl Drop for TimeSource { fn drop(&mut self) { if self.owned { sc(SYS_TIME_SOURCE, [4, self.id as u64, 0, 0, 0, 0]); } } }
