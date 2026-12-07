//! C3.174 — semáforos contadores do Kernel Kit (`create_sem`, `acquire_sem_etc`, `release_sem_etc`, `delete_sem`,
//! `get_sem_count`), como no BeOS/Haiku, com duas melhorias:
//!
//! * **FIFO estrito sem "furar a fila":** uma aquisição só é imediata se ninguém espera; quem pede várias unidades
//!   não passa fome atrás de quem pede uma (no BeOS um `acquire_sem(1)` podia passar à frente indefinidamente);
//! * **herança de prioridade opcional** (`SEM_INHERIT_PRIORITY`): para semáforos usados como mutex (benaphore), o
//!   dono atual herda a maior prioridade de quem espera — o que o BeOS não fazia (inversão de prioridade).
//!
//! Puro e sem heap: o kernel aplica os efeitos (acordar, herdar prioridade).
use super::{KitError, Name, MAX_SLOTS, NO_SLOT};

pub const MAX_SEMS: usize = 256;
/// Flag de criação (extensão FerOS): o semáforo é um mutex com herança de prioridade.
pub const SEM_INHERIT_PRIORITY: u32 = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sem {
    pub id: i32,
    pub team: u32,
    /// Unidades disponíveis (nunca negativo; quem espera fica em `waiters`).
    pub count: i32,
    pub name: Name,
    pub flags: u32,
    /// Fila FIFO: (slot, unidades pedidas).
    waiters: [(u8, i32); MAX_SLOTS],
    nw: u8,
    /// Último a adquirir (dono do mutex, para a herança de prioridade); `NO_SLOT` = ninguém.
    pub holder: u8,
    pub acquisitions: u64,
}

impl Sem {
    pub fn waiting(&self) -> impl Iterator<Item = (usize, i32)> + '_ { self.waiters[..self.nw as usize].iter().map(|&(s, n)| (s as usize, n)) }
    pub fn waiter_count(&self) -> usize { self.nw as usize }
    fn push(&mut self, slot: usize, n: i32) -> bool {
        if self.nw as usize >= MAX_SLOTS || self.waiting().any(|(s, _)| s == slot) { return false; }
        self.waiters[self.nw as usize] = (slot as u8, n);
        self.nw += 1;
        true
    }
    fn remove(&mut self, slot: usize) -> bool {
        let Some(p) = self.waiting().position(|(s, _)| s == slot) else { return false };
        self.waiters.copy_within(p + 1..self.nw as usize, p);
        self.nw -= 1;
        true
    }
    /// Entrega unidades aos primeiros da fila enquanto couberem (FIFO estrito: para no primeiro que não cabe).
    fn grant(&mut self, out: &mut Slots) {
        while self.nw > 0 {
            let (s, n) = self.waiters[0];
            if n > self.count { break; }
            self.count -= n;
            self.acquisitions += 1;
            self.holder = s;
            self.waiters.copy_within(1..self.nw as usize, 0);
            self.nw -= 1;
            out.push(s as usize);
        }
    }
    pub fn is_inherit(&self) -> bool { self.flags & SEM_INHERIT_PRIORITY != 0 }
}

/// Lista fixa de slots (sem heap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slots { s: [u8; MAX_SLOTS], n: u8 }
impl Default for Slots { fn default() -> Self { Slots { s: [0; MAX_SLOTS], n: 0 } } }
impl Slots {
    pub fn push(&mut self, slot: usize) { if (self.n as usize) < MAX_SLOTS && !self.as_slice().contains(&(slot as u8)) { self.s[self.n as usize] = slot as u8; self.n += 1; } }
    pub fn as_slice(&self) -> &[u8] { &self.s[..self.n as usize] }
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ { self.as_slice().iter().map(|&s| s as usize) }
    pub fn is_empty(&self) -> bool { self.n == 0 }
    pub fn len(&self) -> usize { self.n as usize }
}

/// Resultado de uma tentativa de aquisição.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Try { Acquired, MustWait }

pub struct SemTable {
    sems: [Option<Sem>; MAX_SEMS],
    generation: i32,
}

impl Default for SemTable { fn default() -> Self { Self::new() } }

impl SemTable {
    pub const fn new() -> Self { SemTable { sems: [None; MAX_SEMS], generation: 0 } }

    fn idx(&self, id: i32) -> Result<usize, KitError> {
        if id <= 0 { return Err(KitError::BadSemId); }
        let i = id as usize % MAX_SEMS;
        match &self.sems[i] { Some(s) if s.id == id => Ok(i), _ => Err(KitError::BadSemId) }
    }
    pub fn get(&self, id: i32) -> Result<&Sem, KitError> { self.idx(id).map(|i| self.sems[i].as_ref().unwrap()) }
    fn get_mut(&mut self, id: i32) -> Result<&mut Sem, KitError> { let i = self.idx(id)?; Ok(self.sems[i].as_mut().unwrap()) }
    pub fn iter(&self) -> impl Iterator<Item = &Sem> { self.sems.iter().flatten() }
    pub fn used(&self) -> usize { self.iter().count() }

    pub fn create(&mut self, team: u32, count: i32, name: Name, flags: u32) -> Result<i32, KitError> {
        if count < 0 { return Err(KitError::BadValue); }
        let i = self.sems.iter().position(|s| s.is_none()).ok_or(KitError::NoMoreSems)?;
        // id = geracao * MAX + indice: um id apagado nunca volta a valer para outro semaforo
        self.generation = self.generation.wrapping_add(1).max(1);
        let id = ((self.generation as i64 % (i32::MAX as i64 / MAX_SEMS as i64)) * MAX_SEMS as i64 + i as i64) as i32;
        let id = if id <= 0 { i as i32 + MAX_SEMS as i32 } else { id };
        self.sems[i] = Some(Sem { id, team, count, name, flags, waiters: [(0, 0); MAX_SLOTS], nw: 0, holder: NO_SLOT, acquisitions: 0 });
        Ok(id)
    }

    /// Apaga; devolve quem esperava (acordam com `BadSemId`). Só o team dono (ou o kernel, `team = 0`).
    pub fn delete(&mut self, team: u32, id: i32, woken: &mut Slots) -> Result<(), KitError> {
        let i = self.idx(id)?;
        let s = self.sems[i].as_ref().unwrap();
        if team != 0 && s.team != team { return Err(KitError::NotAllowed); }
        for (slot, _) in s.waiting() { woken.push(slot); }
        self.sems[i] = None;
        Ok(())
    }

    /// Tenta adquirir agora. Imediato só se ninguém espera e há unidades (FIFO estrito).
    pub fn try_acquire(&mut self, slot: usize, id: i32, n: i32) -> Result<Try, KitError> {
        if n <= 0 { return Err(KitError::BadValue); }
        let s = self.get_mut(id)?;
        if s.nw == 0 && s.count >= n {
            s.count -= n;
            s.acquisitions += 1;
            s.holder = slot as u8;
            Ok(Try::Acquired)
        } else { Ok(Try::MustWait) }
    }

    pub fn enqueue(&mut self, slot: usize, id: i32, n: i32) -> Result<(), KitError> {
        let s = self.get_mut(id)?;
        if s.push(slot, n) { Ok(()) } else { Err(KitError::NoMemory) }
    }

    /// Devolve `n` unidades e entrega a quem couber na fila; `woken` recebe quem ganhou.
    pub fn release(&mut self, id: i32, n: i32, woken: &mut Slots) -> Result<(), KitError> {
        if n <= 0 { return Err(KitError::BadValue); }
        let s = self.get_mut(id)?;
        s.count = s.count.checked_add(n).ok_or(KitError::BadValue)?;
        if s.holder != NO_SLOT && s.nw == 0 && s.is_inherit() { s.holder = NO_SLOT; }
        s.grant(woken);
        Ok(())
    }

    /// Desiste de esperar (prazo vencido ou thread morta). Pode liberar quem estava atrás (FIFO estrito).
    pub fn cancel(&mut self, slot: usize, id: i32, woken: &mut Slots) -> bool {
        let Ok(s) = self.get_mut(id) else { return false };
        let r = s.remove(slot);
        if r { s.grant(woken); }
        r
    }

    /// `get_sem_count`: unidades livres menos as pedidas por quem espera (negativo = há fila), como no BeOS.
    pub fn count(&self, id: i32) -> Result<i32, KitError> {
        let s = self.get(id)?;
        Ok(s.count - s.waiting().map(|(_, n)| n).sum::<i32>())
    }

    /// Apaga todos os semáforos de um team que terminou; `woken` recebe quem esperava neles.
    pub fn team_died(&mut self, team: u32, woken: &mut Slots) -> usize {
        let mut n = 0;
        for s in self.sems.iter_mut() {
            if s.as_ref().is_some_and(|x| x.team == team) {
                for (slot, _) in s.as_ref().unwrap().waiting() { woken.push(slot); }
                *s = None;
                n += 1;
            }
        }
        n
    }

    /// Um slot morreu: deixa de ser dono de mutex com herança.
    pub fn forget_holder(&mut self, slot: usize) {
        for s in self.sems.iter_mut().flatten() { if s.holder as usize == slot { s.holder = NO_SLOT; } }
    }

    /// Maior prioridade que `slot` herda: a dos que esperam em semáforos com herança dos quais ele é dono.
    pub fn inherited_by(&self, slot: usize, prio: &dyn Fn(usize) -> u8) -> u8 {
        self.iter().filter(|s| s.is_inherit() && s.holder as usize == slot).flat_map(|s| s.waiting().map(|(w, _)| prio(w))).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::kobj::name;

    #[test]
    fn fifo_is_strict_and_multi_unit_waiters_do_not_starve() {
        let mut t = SemTable::new();
        let id = t.create(1, 1, name("s"), 0).unwrap();
        assert_eq!(t.try_acquire(3, id, 1), Ok(Try::Acquired));
        assert_eq!(t.try_acquire(4, id, 2), Ok(Try::MustWait));
        t.enqueue(4, id, 2).unwrap();
        // 1 unidade livre depois do release, mas a cabeca quer 2: o pedido de 1 do slot 5 NAO fura a fila
        let mut w = Slots::default();
        t.release(id, 1, &mut w).unwrap();
        assert!(w.is_empty());
        assert_eq!(t.try_acquire(5, id, 1), Ok(Try::MustWait), "sem furar a fila");
        t.enqueue(5, id, 1).unwrap();
        assert_eq!(t.count(id), Ok(1 - 3), "negativo = ha fila (como get_sem_count do BeOS)");
        t.release(id, 2, &mut w).unwrap();
        assert_eq!(w.as_slice(), &[4, 5], "3 unidades: a cabeca leva 2, o proximo 1");
        assert_eq!(t.count(id), Ok(0));
    }

    #[test]
    fn delete_wakes_waiters_and_old_ids_stay_invalid() {
        let mut t = SemTable::new();
        let id = t.create(7, 0, name("x"), 0).unwrap();
        t.enqueue(2, id, 1).unwrap();
        t.enqueue(9, id, 1).unwrap();
        let mut w = Slots::default();
        assert_eq!(t.delete(8, id, &mut w), Err(KitError::NotAllowed), "outro team nao apaga");
        t.delete(7, id, &mut w).unwrap();
        assert_eq!(w.as_slice(), &[2, 9]);
        assert_eq!(t.count(id), Err(KitError::BadSemId));
        let id2 = t.create(7, 0, name("y"), 0).unwrap();
        assert_ne!(id, id2, "o indice e reaproveitado, o id nao");
        assert_eq!(t.count(id), Err(KitError::BadSemId));
    }

    #[test]
    fn cancel_lets_the_next_waiter_through_and_inheritance_follows_waiters() {
        let mut t = SemTable::new();
        let id = t.create(1, 1, name("m"), SEM_INHERIT_PRIORITY).unwrap();
        assert_eq!(t.try_acquire(1, id, 1), Ok(Try::Acquired));
        t.enqueue(2, id, 1).unwrap();
        t.enqueue(3, id, 1).unwrap();
        let prio = |s: usize| [0u8, 10, 100, 20][s];
        assert_eq!(t.inherited_by(1, &prio), 100, "o dono herda a prioridade de tempo real de quem espera");
        let mut w = Slots::default();
        assert!(t.cancel(2, id, &mut w));
        assert_eq!(t.inherited_by(1, &prio), 20);
        t.release(id, 1, &mut w).unwrap();
        assert_eq!(w.as_slice(), &[3]);
        assert_eq!(t.inherited_by(1, &prio), 0);
        assert_eq!(t.get(id).unwrap().holder, 3);
    }
}
