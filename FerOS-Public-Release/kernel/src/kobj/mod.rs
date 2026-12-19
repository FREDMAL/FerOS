//! Objetos do kernel FerOS: semáforos, portas, áreas compartilhadas e fontes de tempo.
//! (Legado: `Ke/kkit/` — "Kernel Kit" no modelo BeOS/Haiku.)
//!
//! C3.174 — **Kernel Kit** do FerOS: os primitivos do kernel do BeOS/Haiku com a mesma semântica e algumas melhorias.
//!
//! | BeOS                                   | FerOS                                         |
//! |----------------------------------------|-----------------------------------------------|
//! | `create_sem`/`acquire_sem_etc`/...     | [`sem`] — FIFO estrito, herança de prioridade |
//! | `create_port`/`write_port_etc`/...     | [`port`] — entrega reservada, pool fixo       |
//! | `create_area`/`clone_area`/...         | [`area`] + `ShmTable` (mesmo endereço em todos)|
//! | `BTimeSource` (servidor de mídia)      | [`timesrc`] — relógio de mídia no kernel      |
//! | `system_time`/`snooze_until`           | µs pelo TSC; prazos absolutos e relativos     |
//!
//! Tudo aqui é puro, sem heap e testado no host. O kernel (`Ke/kernel.rs`) só copia memória do usuário, aplica os
//! efeitos (acordar threads, herdar prioridade) e bloqueia com o modelo de syscall reexecutada: a thread bloqueada
//! volta a executar a MESMA syscall ao acordar, e o estado da espera (prazo absoluto, unidades já entregues) fica
//! guardado aqui por slot — por isso um prazo relativo não recomeça a cada despertar.
pub mod area;
pub mod port;
pub mod sem;
pub mod timesrc;

use port::{Io, PortTable};
use sem::{SemTable, Slots, Try};

pub const MAX_SLOTS: usize = crate::sched::engine::MAX_PROCS;
pub const NO_SLOT: u8 = 0xFF;
pub const NAME_LEN: usize = 32;

// flags de espera (valores do BeOS)
pub const B_CAN_INTERRUPT: u32 = 0x1;
pub const B_DO_NOT_RESCHEDULE: u32 = 0x2;
pub const B_CHECK_PERMISSION: u32 = 0x4;
pub const B_RELATIVE_TIMEOUT: u32 = 0x8;
pub const B_ABSOLUTE_TIMEOUT: u32 = 0x10;
pub const B_INFINITE_TIMEOUT: u64 = i64::MAX as u64;

/// Ids de fila de espera do escalonador (só contabilidade: os despertares são por slot).
pub const QUEUE_SEM: u32 = 0x4B53_0000;
pub const QUEUE_PORT_READ: u32 = 0x4B52_0000;
pub const QUEUE_PORT_WRITE: u32 = 0x4B57_0000;

/// Erros (negativos, devolvidos em RAX). Os do BeOS que têm equivalente POSIX usam o errno; os próprios ficam em -1001..
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitError { BadValue, NoMemory, NotAllowed, WouldBlock, TimedOut, BadSemId, BadPortId, BadAreaId, NoMoreSems, NoMorePorts, BadThreadId }

impl KitError {
    pub const fn code(self) -> i64 {
        match self {
            KitError::BadValue => -22, KitError::NoMemory => -12, KitError::NotAllowed => -1, KitError::WouldBlock => -11,
            KitError::TimedOut => -110, KitError::BadThreadId => -3,
            KitError::BadSemId => -1001, KitError::BadPortId => -1002, KitError::BadAreaId => -1003,
            KitError::NoMoreSems => -1004, KitError::NoMorePorts => -1005,
        }
    }
}

/// Nome curto (até 32 bytes, ASCII imprimível).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name { b: [u8; NAME_LEN], n: u8 }
impl Name {
    pub fn from_bytes(src: &[u8]) -> Name {
        let mut b = [0u8; NAME_LEN];
        let mut n = 0;
        for &c in src.iter().take(NAME_LEN) { b[n] = if (0x20..0x7F).contains(&c) { c } else { b'?' }; n += 1; }
        Name { b, n: n as u8 }
    }
    pub fn as_str(&self) -> &str { core::str::from_utf8(&self.b[..self.n as usize]).unwrap_or("?") }
}
pub fn name(s: &str) -> Name { Name::from_bytes(s.as_bytes()) }

/// Prazo absoluto (µs) a partir das flags do BeOS: sem flag de prazo = espera infinita.
pub fn deadline(now: u64, flags: u32, timeout: u64) -> u64 {
    if flags & B_ABSOLUTE_TIMEOUT != 0 { timeout }
    else if flags & B_RELATIVE_TIMEOUT != 0 { if timeout >= B_INFINITE_TIMEOUT { u64::MAX } else { now.saturating_add(timeout) } }
    else { u64::MAX }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Sem { id: i32, n: i32 }, Read { id: i32 }, Write { id: i32 } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State { Waiting, Granted }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wait { kind: Kind, deadline: u64, state: State }

/// O que a syscall faz agora.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Termina com este valor em RAX.
    Ret(i64),
    /// Bloqueia (reexecuta ao acordar). `deadline` em µs absolutos (`u64::MAX` = sem prazo).
    Block { queue: u32, deadline: u64 },
}

/// Efeitos para o kernel aplicar: quem acordar e se a herança de prioridade mudou.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects { pub woken: Slots, pub pi_dirty: bool }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KitStats { pub sem_acquires: u64, pub sem_blocks: u64, pub sem_timeouts: u64, pub port_writes: u64, pub port_reads: u64, pub port_blocks: u64, pub port_timeouts: u64 }

/// C22.8: caminho que um processo em sandbox (`CAP_SANDBOX` sem `CAP_FS`) pode usar: dentro de `/cache/`, sem `.`/`..`
/// nem partes vazias (não dá para sair de lá).
pub fn sandbox_path_ok(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/cache/") else { return path == "/cache" };
    !rest.is_empty() && rest.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

pub struct KernelKit {
    pub sems: SemTable,
    pub ports: PortTable,
    pub areas: area::AreaTable,
    pub tsrc: timesrc::TimeSources,
    waits: [Option<Wait>; MAX_SLOTS],
    pub stats: KitStats,
}

impl Default for KernelKit { fn default() -> Self { Self::new() } }

impl KernelKit {
    /// C22.8: um processo em sandbox só mexe nos objetos do Kit do próprio team (`a` = argumentos da syscall).
    /// Objeto inexistente passa (a própria syscall devolve o erro). `SYS_FIND_PORT` é filtrado no resultado.
    pub fn sandbox_allows(&self, team: u32, nr: u64, a: &[u64; 6]) -> bool {
        use crate::syscall::*;
        let mine = |t: Result<u32, KitError>| t.map_or(true, |t| t == team);
        match nr {
            SYS_WRITE_PORT | SYS_READ_PORT | SYS_PORT_INFO | SYS_CLOSE_PORT | SYS_DELETE_PORT => mine(self.ports.get(a[0] as i32).map(|p| p.team)),
            SYS_ACQUIRE_SEM | SYS_RELEASE_SEM | SYS_GET_SEM_COUNT | SYS_DELETE_SEM => mine(self.sems.get(a[0] as i32).map(|s| s.team)),
            SYS_CLONE_AREA => mine(self.areas.get(a[2] as i32).map(|x| x.team)),
            _ => true,
        }
    }

    pub const fn new() -> Self {
        KernelKit { sems: SemTable::new(), ports: PortTable::new(), areas: area::AreaTable::new(), tsrc: timesrc::TimeSources::new(), waits: [None; MAX_SLOTS], stats: KitStats { sem_acquires: 0, sem_blocks: 0, sem_timeouts: 0, port_writes: 0, port_reads: 0, port_blocks: 0, port_timeouts: 0 } }
    }

    /// O slot está esperando algo do Kernel Kit?
    pub fn is_waiting(&self, slot: usize) -> bool { self.waits.get(slot).is_some_and(|w| w.is_some()) }

    fn mark_granted(&mut self, id: i32, woken: &Slots) {
        for s in woken.iter() {
            if let Some(w) = self.waits[s].as_mut() {
                if matches!(w.kind, Kind::Sem { id: wid, .. } if wid == id) { w.state = State::Granted; }
            }
        }
    }

    fn sem_inherit(&self, id: i32) -> bool { self.sems.get(id).is_ok_and(|s| s.is_inherit()) }

    // ───────────── semáforos ─────────────

    pub fn create_sem(&mut self, team: u32, count: i32, name: Name, flags: u32) -> i64 {
        match self.sems.create(team, count, name, flags & sem::SEM_INHERIT_PRIORITY) { Ok(id) => id as i64, Err(e) => e.code() }
    }

    pub fn delete_sem(&mut self, team: u32, id: i32, fx: &mut Effects) -> i64 {
        let inherit = self.sem_inherit(id);
        match self.sems.delete(team, id, &mut fx.woken) { Ok(()) => { fx.pi_dirty |= inherit; 0 } Err(e) => e.code() }
    }

    /// `acquire_sem_etc(id, n, flags, timeout)` para a thread no `slot`.
    pub fn acquire_sem(&mut self, slot: usize, id: i32, n: i32, flags: u32, timeout: u64, now: u64, fx: &mut Effects) -> Outcome {
        if slot >= MAX_SLOTS { return Outcome::Ret(KitError::BadValue.code()); }
        if let Some(w) = self.waits[slot] {
            if w.kind == (Kind::Sem { id, n }) {
                return match w.state {
                    State::Granted => { self.waits[slot] = None; self.stats.sem_acquires += 1; Outcome::Ret(0) }
                    State::Waiting if self.sems.get(id).is_err() => { self.waits[slot] = None; Outcome::Ret(KitError::BadSemId.code()) }
                    State::Waiting if now >= w.deadline => {
                        let inherit = self.sem_inherit(id);
                        self.sems.cancel(slot, id, &mut fx.woken);
                        self.mark_granted(id, &fx.woken.clone());
                        self.waits[slot] = None;
                        self.stats.sem_timeouts += 1;
                        fx.pi_dirty |= inherit;
                        Outcome::Ret(KitError::TimedOut.code())
                    }
                    State::Waiting => Outcome::Block { queue: QUEUE_SEM | (id as u32 & 0xFFFF), deadline: w.deadline },
                };
            }
            self.cancel_wait(slot, fx);
        }
        let inherit = self.sem_inherit(id);
        match self.sems.try_acquire(slot, id, n) {
            Err(e) => Outcome::Ret(e.code()),
            Ok(Try::Acquired) => { self.stats.sem_acquires += 1; fx.pi_dirty |= inherit; Outcome::Ret(0) }
            Ok(Try::MustWait) => {
                let dl = deadline(now, flags, timeout);
                if dl <= now { return Outcome::Ret(KitError::WouldBlock.code()); }
                if let Err(e) = self.sems.enqueue(slot, id, n) { return Outcome::Ret(e.code()); }
                self.waits[slot] = Some(Wait { kind: Kind::Sem { id, n }, deadline: dl, state: State::Waiting });
                self.stats.sem_blocks += 1;
                fx.pi_dirty |= inherit;
                Outcome::Block { queue: QUEUE_SEM | (id as u32 & 0xFFFF), deadline: dl }
            }
        }
    }

    /// `release_sem_etc(id, n, flags)`.
    pub fn release_sem(&mut self, id: i32, n: i32, fx: &mut Effects) -> i64 {
        let inherit = self.sem_inherit(id);
        let before = fx.woken.len();
        match self.sems.release(id, n, &mut fx.woken) {
            Ok(()) => {
                if fx.woken.len() > before { let w = fx.woken; self.mark_granted(id, &w); }
                fx.pi_dirty |= inherit;
                0
            }
            Err(e) => e.code(),
        }
    }

    pub fn sem_count(&self, id: i32) -> i64 { match self.sems.count(id) { Ok(c) => c as i64, Err(e) => e.code() } }

    // ───────────── portas ─────────────

    pub fn create_port(&mut self, team: u32, capacity: i32, name: Name) -> i64 {
        match self.ports.create(team, capacity, name) { Ok(id) => id as i64, Err(e) => e.code() }
    }
    pub fn delete_port(&mut self, team: u32, id: i32, fx: &mut Effects) -> i64 { match self.ports.delete(team, id, &mut fx.woken) { Ok(()) => 0, Err(e) => e.code() } }
    pub fn close_port(&mut self, team: u32, id: i32, fx: &mut Effects) -> i64 { match self.ports.close(team, id, &mut fx.woken) { Ok(()) => 0, Err(e) => e.code() } }

    fn existing(&self, slot: usize, kind: Kind) -> Option<u64> { self.waits[slot].filter(|w| w.kind == kind).map(|w| w.deadline) }

    /// `write_port_etc(id, code, data, flags, timeout)`.
    pub fn write_port(&mut self, slot: usize, id: i32, code: i32, data: &[u8], flags: u32, timeout: u64, now: u64, fx: &mut Effects) -> Outcome {
        if slot >= MAX_SLOTS { return Outcome::Ret(KitError::BadValue.code()); }
        let kind = Kind::Write { id };
        let prev = self.existing(slot, kind);
        if prev.is_none() && self.waits[slot].is_some() { self.cancel_wait(slot, fx); }
        match self.ports.write(slot, id, code, data, &mut fx.woken) {
            Err(e) => { if prev.is_some() { self.ports.cancel(slot, id, &mut fx.woken); } self.waits[slot] = None; Outcome::Ret(e.code()) }
            Ok(Io::Done) => { self.waits[slot] = None; self.stats.port_writes += 1; Outcome::Ret(0) }
            Ok(Io::MustWait) => {
                let dl = prev.unwrap_or_else(|| deadline(now, flags, timeout));
                if dl <= now {
                    if prev.is_some() { self.ports.cancel(slot, id, &mut fx.woken); self.stats.port_timeouts += 1; }
                    self.waits[slot] = None;
                    return Outcome::Ret(if prev.is_some() { KitError::TimedOut } else { KitError::WouldBlock }.code());
                }
                if let Err(e) = self.ports.wait_write(slot, id) { return Outcome::Ret(e.code()); }
                if prev.is_none() { self.stats.port_blocks += 1; }
                self.waits[slot] = Some(Wait { kind, deadline: dl, state: State::Waiting });
                Outcome::Block { queue: QUEUE_PORT_WRITE | (id as u32 & 0xFFFF), deadline: dl }
            }
        }
    }

    /// `read_port_etc(id, &code, buf, flags, timeout)` (ou `port_buffer_size_etc` com `peek`). Devolve também o código.
    pub fn read_port(&mut self, slot: usize, id: i32, out: &mut [u8], peek: bool, flags: u32, timeout: u64, now: u64, fx: &mut Effects) -> (Outcome, i32) {
        if slot >= MAX_SLOTS { return (Outcome::Ret(KitError::BadValue.code()), 0); }
        let kind = Kind::Read { id };
        let prev = self.existing(slot, kind);
        if prev.is_none() && self.waits[slot].is_some() { self.cancel_wait(slot, fx); }
        match self.ports.read(slot, id, out, peek, &mut fx.woken) {
            Err(e) => { if prev.is_some() { self.ports.cancel(slot, id, &mut fx.woken); } self.waits[slot] = None; (Outcome::Ret(e.code()), 0) }
            Ok(Ok((code, len))) => {
                if !peek { self.stats.port_reads += 1; }
                if peek && prev.is_some() { self.ports.cancel(slot, id, &mut fx.woken); }
                self.waits[slot] = None;
                (Outcome::Ret(len as i64), code)
            }
            Ok(Err(_)) => {
                let dl = prev.unwrap_or_else(|| deadline(now, flags, timeout));
                if dl <= now {
                    if prev.is_some() { self.ports.cancel(slot, id, &mut fx.woken); self.stats.port_timeouts += 1; }
                    self.waits[slot] = None;
                    return (Outcome::Ret(if prev.is_some() { KitError::TimedOut } else { KitError::WouldBlock }.code()), 0);
                }
                if let Err(e) = self.ports.wait_read(slot, id) { return (Outcome::Ret(e.code()), 0); }
                if prev.is_none() { self.stats.port_blocks += 1; }
                self.waits[slot] = Some(Wait { kind, deadline: dl, state: State::Waiting });
                (Outcome::Block { queue: QUEUE_PORT_READ | (id as u32 & 0xFFFF), deadline: dl }, 0)
            }
        }
    }

    // ───────────── ciclo de vida ─────────────

    /// Abandona a espera do slot (thread morta, ou outra syscall). Unidades já entregues voltam ao semáforo.
    pub fn cancel_wait(&mut self, slot: usize, fx: &mut Effects) {
        let Some(w) = self.waits.get_mut(slot).and_then(|w| w.take()) else { return };
        match w.kind {
            Kind::Sem { id, n } => {
                let inherit = self.sem_inherit(id);
                let before = fx.woken;
                let mut w2 = Slots::default();
                if w.state == State::Granted { let _ = self.sems.release(id, n, &mut w2); } else { self.sems.cancel(slot, id, &mut w2); }
                self.mark_granted(id, &w2);
                fx.woken = before;
                for s in w2.iter() { fx.woken.push(s); }
                fx.pi_dirty |= inherit;
            }
            Kind::Read { id } | Kind::Write { id } => self.ports.cancel(slot, id, &mut fx.woken),
        }
    }

    /// Uma thread terminou.
    pub fn thread_died(&mut self, slot: usize, fx: &mut Effects) {
        if slot >= MAX_SLOTS { return; }
        self.cancel_wait(slot, fx);
        self.sems.forget_holder(slot);
        fx.pi_dirty = true;
    }

    /// Um team (processo) terminou: apaga os objetos dele. Quem esperava neles acorda e recebe o erro do id inválido.
    pub fn team_died(&mut self, team: u32, fx: &mut Effects) -> (usize, usize, usize) {
        let s = self.sems.team_died(team, &mut fx.woken);
        let p = self.ports.team_died(team, &mut fx.woken);
        let a = self.areas.team_died(team);
        self.tsrc.team_died(team);
        if s > 0 { fx.pi_dirty = true; }
        (s, p, a)
    }

    /// Herança de prioridade (transitiva): para cada slot, a maior prioridade que ele herda de quem espera em
    /// semáforos-mutex que ele detém, inclusive em cadeia (A espera B que espera C: C herda de A). 0 = nada herdado.
    pub fn inheritance(&self, base: &[u8; MAX_SLOTS]) -> [u8; MAX_SLOTS] {
        let mut eff = *base;
        for _ in 0..4 {
            let mut changed = false;
            for s in 0..MAX_SLOTS {
                let h = self.sems.inherited_by(s, &|w| eff[w]);
                if h > eff[s] { eff[s] = h; changed = true; }
            }
            if !changed { break; }
        }
        core::array::from_fn(|s| if eff[s] > base[s] { eff[s] } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    fn kit() -> std::boxed::Box<KernelKit> {
        let mut b: std::boxed::Box<core::mem::MaybeUninit<KernelKit>> = std::boxed::Box::new_uninit();
        unsafe { b.as_mut_ptr().write(KernelKit::new()); b.assume_init() }
    }

    #[test]
    fn c228_sandbox_so_mexe_no_que_e_seu() {
        use crate::syscall::*;
        let mut k = kit();
        let gui = k.create_port(1, 8, name("gui-acorda")) as u64;
        let mine = k.create_port(30, 8, name("meu")) as u64;
        let s = k.create_sem(1, 0, name("s"), 0) as u64;
        assert!(!k.sandbox_allows(30, SYS_WRITE_PORT, &[gui, 0, 0, 0, 0, 0]), "nao escreve na porta da interface");
        assert!(k.sandbox_allows(30, SYS_WRITE_PORT, &[mine, 0, 0, 0, 0, 0]));
        assert!(!k.sandbox_allows(30, SYS_RELEASE_SEM, &[s, 1, 0, 0, 0, 0]));
        assert!(k.sandbox_allows(1, SYS_RELEASE_SEM, &[s, 1, 0, 0, 0, 0]));
        assert!(k.sandbox_allows(30, SYS_WRITE_PORT, &[9999, 0, 0, 0, 0, 0]), "inexistente: a syscall devolve o erro");
        assert!(k.sandbox_allows(30, SYS_CREATE_PORT, &[0; 6]));
    }

    #[test]
    fn sem_wait_survives_retries_keeps_its_absolute_deadline_and_times_out() {
        let mut k = kit();
        let id = k.create_sem(1, 0, name("s"), 0) as i32;
        let mut fx = Effects::default();
        assert_eq!(k.acquire_sem(3, id, 1, B_RELATIVE_TIMEOUT, 0, 100, &mut fx), Outcome::Ret(KitError::WouldBlock.code()), "prazo 0 = nao espera");
        assert_eq!(k.acquire_sem(3, id, 1, B_RELATIVE_TIMEOUT, 1000, 100, &mut fx), Outcome::Block { queue: QUEUE_SEM | (id as u32 & 0xFFFF), deadline: 1100 });
        // reexecucao antes do prazo: continua bloqueada com o MESMO prazo (o relativo nao recomeca)
        assert_eq!(k.acquire_sem(3, id, 1, B_RELATIVE_TIMEOUT, 1000, 900, &mut fx), Outcome::Block { queue: QUEUE_SEM | (id as u32 & 0xFFFF), deadline: 1100 });
        assert_eq!(k.acquire_sem(3, id, 1, B_RELATIVE_TIMEOUT, 1000, 1100, &mut fx), Outcome::Ret(KitError::TimedOut.code()));
        assert_eq!(k.sem_count(id), 0, "saiu da fila");
        assert!(!k.is_waiting(3));
    }

    #[test]
    fn released_units_are_handed_to_the_waiter_even_if_another_thread_asks_first() {
        let mut k = kit();
        let id = k.create_sem(1, 0, name("s"), 0) as i32;
        let mut fx = Effects::default();
        assert!(matches!(k.acquire_sem(3, id, 1, 0, 0, 0, &mut fx), Outcome::Block { deadline: u64::MAX, .. }), "sem flag de prazo = infinito");
        let mut fx = Effects::default();
        assert_eq!(k.release_sem(id, 1, &mut fx), 0);
        assert_eq!(fx.woken.as_slice(), &[3]);
        // antes da thread 3 reexecutar, a 5 tenta: a unidade ja e da 3
        assert_eq!(k.acquire_sem(5, id, 1, B_RELATIVE_TIMEOUT, 0, 0, &mut fx), Outcome::Ret(KitError::WouldBlock.code()));
        assert_eq!(k.acquire_sem(3, id, 1, 0, 0, 0, &mut fx), Outcome::Ret(0));
        assert_eq!(k.stats.sem_acquires, 1);
    }

    #[test]
    fn a_dying_thread_returns_units_it_was_granted_but_never_took() {
        let mut k = kit();
        let id = k.create_sem(1, 0, name("s"), 0) as i32;
        let mut fx = Effects::default();
        k.acquire_sem(3, id, 1, 0, 0, 0, &mut fx);
        k.acquire_sem(4, id, 1, 0, 0, 0, &mut fx);
        let mut fx = Effects::default();
        k.release_sem(id, 1, &mut fx);
        assert_eq!(fx.woken.as_slice(), &[3]);
        let mut fx = Effects::default();
        k.thread_died(3, &mut fx);
        assert_eq!(fx.woken.as_slice(), &[4], "a unidade da 3 vai para a 4");
        assert_eq!(k.acquire_sem(4, id, 1, 0, 0, 0, &mut fx), Outcome::Ret(0));
    }

    #[test]
    fn deleting_a_sem_fails_its_waiters_and_team_death_cleans_everything() {
        let mut k = kit();
        let id = k.create_sem(7, 0, name("s"), 0) as i32;
        let pid = k.create_port(7, 4, name("p")) as i32;
        let mut fx = Effects::default();
        k.acquire_sem(2, id, 1, 0, 0, 0, &mut fx);
        let mut buf = [0u8; 8];
        assert!(matches!(k.read_port(5, pid, &mut buf, false, 0, 0, 0, &mut fx).0, Outcome::Block { .. }));
        let mut fx = Effects::default();
        assert_eq!(k.team_died(7, &mut fx), (1, 1, 0));
        assert_eq!(fx.woken.as_slice(), &[2, 5]);
        assert_eq!(k.acquire_sem(2, id, 1, 0, 0, 0, &mut fx), Outcome::Ret(KitError::BadSemId.code()));
        assert_eq!(k.read_port(5, pid, &mut buf, false, 0, 0, 0, &mut fx).0, Outcome::Ret(KitError::BadPortId.code()));
    }

    #[test]
    fn port_round_trip_with_blocking_reader_and_timeouts() {
        let mut k = kit();
        let id = k.create_port(1, 2, name("p")) as i32;
        let mut fx = Effects::default();
        let mut buf = [0u8; 8];
        let (o, _) = k.read_port(4, id, &mut buf, false, B_RELATIVE_TIMEOUT, 500, 1000, &mut fx);
        assert_eq!(o, Outcome::Block { queue: QUEUE_PORT_READ | (id as u32 & 0xFFFF), deadline: 1500 });
        let mut fx = Effects::default();
        assert_eq!(k.write_port(2, id, 99, b"oi", 0, 0, 1200, &mut fx), Outcome::Ret(0));
        assert_eq!(fx.woken.as_slice(), &[4]);
        assert_eq!(k.read_port(4, id, &mut buf, false, B_RELATIVE_TIMEOUT, 500, 1300, &mut fx), (Outcome::Ret(2), 99));
        // fila cheia: escritor com prazo
        k.write_port(2, id, 1, b"a", 0, 0, 0, &mut fx);
        k.write_port(2, id, 2, b"b", 0, 0, 0, &mut fx);
        assert_eq!(k.write_port(2, id, 3, b"c", B_RELATIVE_TIMEOUT, 0, 0, &mut fx), Outcome::Ret(KitError::WouldBlock.code()));
        assert!(matches!(k.write_port(2, id, 3, b"c", B_RELATIVE_TIMEOUT, 100, 0, &mut fx), Outcome::Block { deadline: 100, .. }));
        assert_eq!(k.write_port(2, id, 3, b"c", B_RELATIVE_TIMEOUT, 100, 150, &mut fx), Outcome::Ret(KitError::TimedOut.code()));
        assert_eq!(k.ports.get(id).unwrap().writers_waiting(), 0);
    }

    #[test]
    fn priority_inheritance_is_transitive() {
        let mut k = kit();
        // slot 1 (prioridade 5) segura A; slot 2 (10) segura B e espera A; slot 3 (110, tempo real) espera B
        let a = k.create_sem(1, 1, name("A"), sem::SEM_INHERIT_PRIORITY) as i32;
        let b = k.create_sem(1, 1, name("B"), sem::SEM_INHERIT_PRIORITY) as i32;
        let mut fx = Effects::default();
        assert_eq!(k.acquire_sem(1, a, 1, 0, 0, 0, &mut fx), Outcome::Ret(0));
        assert_eq!(k.acquire_sem(2, b, 1, 0, 0, 0, &mut fx), Outcome::Ret(0));
        assert!(fx.pi_dirty);
        assert!(matches!(k.acquire_sem(2, a, 1, 0, 0, 0, &mut fx), Outcome::Block { .. }));
        assert!(matches!(k.acquire_sem(3, b, 1, 0, 0, 0, &mut fx), Outcome::Block { .. }));
        let mut base = [10u8; MAX_SLOTS];
        base[1] = 5; base[2] = 10; base[3] = 110;
        let inh = k.inheritance(&base);
        assert_eq!((inh[1], inh[2], inh[3]), (110, 110, 0), "o dono de A herda pela cadeia");
        assert_eq!(deadline(50, B_ABSOLUTE_TIMEOUT, 70), 70);
        assert_eq!(deadline(50, B_RELATIVE_TIMEOUT, B_INFINITE_TIMEOUT), u64::MAX);
        assert_eq!(name("muito_longo_para_caber_em_trinta_e_dois").as_str().len(), 32);
    }
}
