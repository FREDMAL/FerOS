//! C3.174 — portas do Kernel Kit (`create_port`, `write_port_etc`, `read_port_etc`, `close_port`, `delete_port`,
//! `port_count`, `port_buffer_size_etc`, `find_port`), como no BeOS/Haiku: fila de mensagens com código (i32) e dados,
//! capacidade fixa, escrita bloqueia com a fila cheia e leitura bloqueia com ela vazia, ambas com prazo.
//!
//! Melhorias sobre o BeOS:
//! * **entrega reservada:** a mensagem escrita enquanto alguém espera é reservada para o primeiro da fila de leitores
//!   (e a vaga liberada, para o primeiro escritor): ninguém "rouba" o que acordou outra thread, sem acordar-todos;
//! * memória dos dados num pool fixo do kernel (sem heap); dados grandes vão por Áreas (como o Media Kit faz).
use super::sem::Slots;
use super::{KitError, Name, MAX_SLOTS, NO_SLOT};

pub const MAX_PORTS: usize = 64;
pub const MAX_PORT_CAPACITY: usize = 64;
/// Maior mensagem por porta (bytes). O BeOS aceitava mais; acima disto, use uma Área e mande o id pela porta.
pub const MAX_MESSAGE: usize = 1024;
/// Mensagens em trânsito no sistema todo.
pub const POOL_MESSAGES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Msg { code: i32, len: u16, buf: u16, reserved_for: u8 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port {
    pub id: i32,
    pub team: u32,
    pub name: Name,
    pub capacity: u8,
    q: [Msg; MAX_PORT_CAPACITY],
    head: u8,
    len: u8,
    pub closed: bool,
    readers: [u8; MAX_SLOTS],
    nr: u8,
    writers: [u8; MAX_SLOTS],
    nwr: u8,
    /// Vagas prometidas a escritores acordados (ainda não usadas).
    space_reserved: u8,
    /// Escritores com vaga prometida.
    reserved_writers: [u8; MAX_SLOTS],
    nres: u8,
    pub total_messages: u64,
}

fn push_fifo(list: &mut [u8; MAX_SLOTS], n: &mut u8, slot: usize) -> bool {
    if *n as usize >= MAX_SLOTS || list[..*n as usize].contains(&(slot as u8)) { return false; }
    list[*n as usize] = slot as u8;
    *n += 1;
    true
}
fn remove_fifo(list: &mut [u8; MAX_SLOTS], n: &mut u8, slot: usize) -> bool {
    let Some(p) = list[..*n as usize].iter().position(|&s| s as usize == slot) else { return false };
    list.copy_within(p + 1..*n as usize, p);
    *n -= 1;
    true
}
fn pop_fifo(list: &mut [u8; MAX_SLOTS], n: &mut u8) -> Option<usize> {
    if *n == 0 { return None; }
    let s = list[0];
    list.copy_within(1..*n as usize, 0);
    *n -= 1;
    Some(s as usize)
}

impl Port {
    pub fn count(&self) -> usize { self.len as usize }
    fn at(&self, k: usize) -> &Msg { &self.q[(self.head as usize + k) % MAX_PORT_CAPACITY] }
    /// Mensagem que `slot` pode ler: a reservada para ele, senão a primeira sem reserva.
    fn readable(&self, slot: usize) -> Option<usize> {
        (0..self.len as usize).find(|&k| self.at(k).reserved_for as usize == slot)
            .or_else(|| (0..self.len as usize).find(|&k| self.at(k).reserved_for == NO_SLOT))
    }
    fn remove_at(&mut self, k: usize) -> Msg {
        let m = *self.at(k);
        for j in k..self.len as usize - 1 {
            let (a, b) = ((self.head as usize + j) % MAX_PORT_CAPACITY, (self.head as usize + j + 1) % MAX_PORT_CAPACITY);
            self.q[a] = self.q[b];
        }
        self.len -= 1;
        m
    }
    fn has_reservation(&self, slot: usize) -> bool { self.reserved_writers[..self.nres as usize].contains(&(slot as u8)) }
    pub fn readers_waiting(&self) -> usize { self.nr as usize }
    pub fn writers_waiting(&self) -> usize { self.nwr as usize }
}

/// Resultado de uma escrita/leitura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Io { Done, MustWait }

pub struct PortTable {
    ports: [Option<Port>; MAX_PORTS],
    pool: [[u8; MAX_MESSAGE]; POOL_MESSAGES],
    used: [bool; POOL_MESSAGES],
    generation: i32,
}

impl Default for PortTable { fn default() -> Self { Self::new() } }

impl PortTable {
    pub const fn new() -> Self { PortTable { ports: [None; MAX_PORTS], pool: [[0; MAX_MESSAGE]; POOL_MESSAGES], used: [false; POOL_MESSAGES], generation: 0 } }

    fn idx(&self, id: i32) -> Result<usize, KitError> {
        if id <= 0 { return Err(KitError::BadPortId); }
        let i = id as usize % MAX_PORTS;
        match &self.ports[i] { Some(p) if p.id == id => Ok(i), _ => Err(KitError::BadPortId) }
    }
    pub fn get(&self, id: i32) -> Result<&Port, KitError> { self.idx(id).map(|i| self.ports[i].as_ref().unwrap()) }
    pub fn iter(&self) -> impl Iterator<Item = &Port> { self.ports.iter().flatten() }
    pub fn pool_free(&self) -> usize { self.used.iter().filter(|u| !**u).count() }

    pub fn create(&mut self, team: u32, capacity: i32, name: Name) -> Result<i32, KitError> {
        if capacity <= 0 || capacity as usize > MAX_PORT_CAPACITY { return Err(KitError::BadValue); }
        let i = self.ports.iter().position(|p| p.is_none()).ok_or(KitError::NoMorePorts)?;
        self.generation = self.generation.wrapping_add(1).max(1);
        let id = ((self.generation as i64 % (i32::MAX as i64 / MAX_PORTS as i64)) * MAX_PORTS as i64 + i as i64) as i32;
        let id = if id <= 0 { i as i32 + MAX_PORTS as i32 } else { id };
        let m = Msg { code: 0, len: 0, buf: 0, reserved_for: NO_SLOT };
        self.ports[i] = Some(Port { id, team, name, capacity: capacity as u8, q: [m; MAX_PORT_CAPACITY], head: 0, len: 0, closed: false,
            readers: [0; MAX_SLOTS], nr: 0, writers: [0; MAX_SLOTS], nwr: 0, space_reserved: 0, reserved_writers: [0; MAX_SLOTS], nres: 0, total_messages: 0 });
        Ok(id)
    }

    pub fn find(&self, name: &Name) -> Option<i32> { self.iter().find(|p| p.name == *name).map(|p| p.id) }

    fn free_msgs(&mut self, i: usize) {
        let p = self.ports[i].as_ref().unwrap();
        let bufs: [u16; MAX_PORT_CAPACITY] = core::array::from_fn(|k| if k < p.len as usize { p.at(k).buf } else { u16::MAX });
        for b in bufs { if b != u16::MAX { self.used[b as usize] = false; } }
    }

    /// Apaga: libera as mensagens e acorda todos (leitores e escritores recebem `BadPortId`).
    pub fn delete(&mut self, team: u32, id: i32, woken: &mut Slots) -> Result<(), KitError> {
        let i = self.idx(id)?;
        let p = self.ports[i].as_ref().unwrap();
        if team != 0 && p.team != team { return Err(KitError::NotAllowed); }
        for &s in p.readers[..p.nr as usize].iter().chain(&p.writers[..p.nwr as usize]) { woken.push(s as usize); }
        self.free_msgs(i);
        self.ports[i] = None;
        Ok(())
    }

    /// Fecha: escritas passam a falhar (escritores acordam com erro); leituras esvaziam a fila e depois falham.
    pub fn close(&mut self, team: u32, id: i32, woken: &mut Slots) -> Result<(), KitError> {
        let i = self.idx(id)?;
        let p = self.ports[i].as_mut().unwrap();
        if team != 0 && p.team != team { return Err(KitError::NotAllowed); }
        p.closed = true;
        for &s in &p.writers[..p.nwr as usize] { woken.push(s as usize); }
        p.nwr = 0;
        if p.len == 0 { for &s in &p.readers[..p.nr as usize] { woken.push(s as usize); } p.nr = 0; }
        Ok(())
    }

    /// Escreve. `MustWait` = fila cheia (o chamador decide bloquear com `wait_write`).
    pub fn write(&mut self, slot: usize, id: i32, code: i32, data: &[u8], woken: &mut Slots) -> Result<Io, KitError> {
        if data.len() > MAX_MESSAGE { return Err(KitError::BadValue); }
        let i = self.idx(id)?;
        let p = self.ports[i].as_mut().unwrap();
        if p.closed { return Err(KitError::BadPortId); }
        let mine = p.has_reservation(slot);
        let room = p.len as usize + p.space_reserved as usize - mine as usize;
        if room >= p.capacity as usize { return Ok(Io::MustWait); }
        let Some(b) = self.used.iter().position(|u| !*u) else { return Err(KitError::NoMemory) };
        self.used[b] = true;
        self.pool[b][..data.len()].copy_from_slice(data);
        let p = self.ports[i].as_mut().unwrap();
        if mine { remove_fifo(&mut p.reserved_writers, &mut p.nres, slot); p.space_reserved -= 1; }
        remove_fifo(&mut p.writers, &mut p.nwr, slot);
        // ha leitor esperando: a mensagem e dele
        let reader = pop_fifo(&mut p.readers, &mut p.nr);
        let at = (p.head as usize + p.len as usize) % MAX_PORT_CAPACITY;
        p.q[at] = Msg { code, len: data.len() as u16, buf: b as u16, reserved_for: reader.map_or(NO_SLOT, |r| r as u8) };
        p.len += 1;
        p.total_messages += 1;
        if let Some(r) = reader { woken.push(r); }
        Ok(Io::Done)
    }

    /// Lê para `out`. Devolve (código, tamanho da mensagem); copia `min(tamanho, out.len())`. `peek` não retira.
    pub fn read(&mut self, slot: usize, id: i32, out: &mut [u8], peek: bool, woken: &mut Slots) -> Result<Result<(i32, usize), Io>, KitError> {
        let i = self.idx(id)?;
        let p = self.ports[i].as_mut().unwrap();
        let Some(k) = p.readable(slot) else {
            if p.closed { return Err(KitError::BadPortId); }
            return Ok(Err(Io::MustWait));
        };
        let m = *p.at(k);
        if peek { return Ok(Ok((m.code, m.len as usize))); }
        p.remove_at(k);
        remove_fifo(&mut p.readers, &mut p.nr, slot);
        // vaga livre: o primeiro escritor que espera ganha a promessa
        if let Some(w) = pop_fifo(&mut p.writers, &mut p.nwr) {
            push_fifo(&mut p.reserved_writers, &mut p.nres, w);
            p.space_reserved += 1;
            woken.push(w);
        }
        let closed_empty = p.closed && p.len == 0;
        let n = (m.len as usize).min(out.len());
        out[..n].copy_from_slice(&self.pool[m.buf as usize][..n]);
        self.used[m.buf as usize] = false;
        if closed_empty {
            let p = self.ports[i].as_mut().unwrap();
            for &s in &p.readers[..p.nr as usize] { woken.push(s as usize); }
            p.nr = 0;
        }
        Ok(Ok((m.code, m.len as usize)))
    }

    pub fn wait_read(&mut self, slot: usize, id: i32) -> Result<(), KitError> {
        let i = self.idx(id)?;
        let p = self.ports[i].as_mut().unwrap();
        if push_fifo(&mut p.readers, &mut p.nr, slot) || p.readers[..p.nr as usize].contains(&(slot as u8)) { Ok(()) } else { Err(KitError::NoMemory) }
    }
    pub fn wait_write(&mut self, slot: usize, id: i32) -> Result<(), KitError> {
        let i = self.idx(id)?;
        let p = self.ports[i].as_mut().unwrap();
        if p.has_reservation(slot) { return Ok(()); }
        if push_fifo(&mut p.writers, &mut p.nwr, slot) || p.writers[..p.nwr as usize].contains(&(slot as u8)) { Ok(()) } else { Err(KitError::NoMemory) }
    }

    /// Desiste de esperar (prazo ou morte): sai das filas; reserva não usada passa ao próximo; mensagem reservada volta a ser de todos.
    pub fn cancel(&mut self, slot: usize, id: i32, woken: &mut Slots) {
        let Ok(i) = self.idx(id) else { return };
        let p = self.ports[i].as_mut().unwrap();
        remove_fifo(&mut p.readers, &mut p.nr, slot);
        remove_fifo(&mut p.writers, &mut p.nwr, slot);
        if remove_fifo(&mut p.reserved_writers, &mut p.nres, slot) {
            p.space_reserved -= 1;
            if let Some(w) = pop_fifo(&mut p.writers, &mut p.nwr) { push_fifo(&mut p.reserved_writers, &mut p.nres, w); p.space_reserved += 1; woken.push(w); }
        }
        for k in 0..p.len as usize {
            let at = (p.head as usize + k) % MAX_PORT_CAPACITY;
            if p.q[at].reserved_for as usize == slot {
                p.q[at].reserved_for = NO_SLOT;
                if let Some(r) = pop_fifo(&mut p.readers, &mut p.nr) { p.q[at].reserved_for = r as u8; woken.push(r); }
            }
        }
    }

    pub fn team_died(&mut self, team: u32, woken: &mut Slots) -> usize {
        let ids: [i32; MAX_PORTS] = core::array::from_fn(|i| self.ports[i].as_ref().filter(|p| p.team == team).map_or(0, |p| p.id));
        ids.iter().filter(|&&id| id != 0).filter(|&&id| self.delete(0, id, woken).is_ok()).count()
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::kobj::name;

    fn table() -> std::boxed::Box<PortTable> {
        // o pool tem 256 KiB: fora da pilha dos testes
        let mut b: std::boxed::Box<core::mem::MaybeUninit<PortTable>> = std::boxed::Box::new_uninit();
        unsafe { b.as_mut_ptr().write(PortTable::new()); b.assume_init() }
    }

    #[test]
    fn messages_keep_order_codes_and_truncate_into_small_buffers() {
        let mut t = table();
        let id = t.create(1, 4, name("p")).unwrap();
        let mut w = Slots::default();
        assert_eq!(t.write(0, id, 7, b"ola", &mut w), Ok(Io::Done));
        assert_eq!(t.write(0, id, 8, b"mundo grande", &mut w), Ok(Io::Done));
        let mut out = [0u8; 16];
        assert_eq!(t.read(3, id, &mut out, true, &mut w), Ok(Ok((7, 3))), "peek nao retira");
        assert_eq!(t.read(3, id, &mut out, false, &mut w), Ok(Ok((7, 3))));
        assert_eq!(&out[..3], b"ola");
        let mut small = [0u8; 5];
        assert_eq!(t.read(3, id, &mut small, false, &mut w), Ok(Ok((8, 12))), "tamanho real devolvido");
        assert_eq!(&small, b"mundo");
        assert_eq!(t.read(3, id, &mut out, false, &mut w), Ok(Err(Io::MustWait)));
        assert_eq!(t.pool_free(), POOL_MESSAGES, "buffers devolvidos ao pool");
        assert_eq!(t.write(0, id, 0, &[0; MAX_MESSAGE + 1], &mut w), Err(KitError::BadValue));
    }

    #[test]
    fn full_port_blocks_writers_and_freed_space_is_promised_to_the_first() {
        let mut t = table();
        let id = t.create(1, 1, name("q")).unwrap();
        let mut w = Slots::default();
        assert_eq!(t.write(2, id, 1, b"a", &mut w), Ok(Io::Done));
        assert_eq!(t.write(3, id, 2, b"b", &mut w), Ok(Io::MustWait));
        t.wait_write(3, id).unwrap();
        assert_eq!(t.get(id).unwrap().writers_waiting(), 1);
        let mut out = [0u8; 4];
        t.read(9, id, &mut out, false, &mut w).unwrap().unwrap();
        assert_eq!(w.as_slice(), &[3], "o escritor que esperava acorda com a vaga prometida");
        assert_eq!(t.write(4, id, 3, b"c", &mut w), Ok(Io::MustWait), "a vaga e do 3: o 4 nao fura");
        assert_eq!(t.write(3, id, 2, b"b", &mut w), Ok(Io::Done));
        assert_eq!(t.read(9, id, &mut out, false, &mut w), Ok(Ok((2, 1))));
    }

    #[test]
    fn a_message_written_for_a_waiting_reader_is_reserved_for_it() {
        let mut t = table();
        let id = t.create(1, 8, name("r")).unwrap();
        let mut w = Slots::default();
        let mut out = [0u8; 4];
        assert_eq!(t.read(5, id, &mut out, false, &mut w), Ok(Err(Io::MustWait)));
        t.wait_read(5, id).unwrap();
        t.write(1, id, 42, b"x", &mut w).unwrap();
        assert_eq!(w.as_slice(), &[5]);
        assert_eq!(t.read(6, id, &mut out, false, &mut w), Ok(Err(Io::MustWait)), "o 6 nao rouba a mensagem do 5");
        assert_eq!(t.read(5, id, &mut out, false, &mut w), Ok(Ok((42, 1))));
        // desistir libera a reserva para o proximo leitor
        t.wait_read(6, id).unwrap();
        t.wait_read(7, id).unwrap();
        let mut w2 = Slots::default();
        t.write(1, id, 1, b"y", &mut w2).unwrap();
        assert_eq!(w2.as_slice(), &[6]);
        let mut w3 = Slots::default();
        t.cancel(6, id, &mut w3);
        assert_eq!(w3.as_slice(), &[7], "a mensagem passa ao proximo da fila");
        assert_eq!(t.read(7, id, &mut out, false, &mut w3), Ok(Ok((1, 1))));
    }

    #[test]
    fn close_drains_then_fails_and_delete_wakes_everyone() {
        let mut t = table();
        let id = t.create(1, 2, name("c")).unwrap();
        let mut w = Slots::default();
        t.write(0, id, 1, b"z", &mut w).unwrap();
        t.close(1, id, &mut w).unwrap();
        assert_eq!(t.write(0, id, 2, b"z", &mut w), Err(KitError::BadPortId));
        let mut out = [0u8; 2];
        assert_eq!(t.read(0, id, &mut out, false, &mut w), Ok(Ok((1, 1))), "o que ja estava na fila ainda e lido");
        assert_eq!(t.read(0, id, &mut out, false, &mut w), Err(KitError::BadPortId));
        let id2 = t.create(4, 1, name("d")).unwrap();
        t.wait_read(3, id2).unwrap();
        assert_eq!(t.find(&name("d")), Some(id2));
        let mut w = Slots::default();
        assert_eq!(t.team_died(4, &mut w), 1);
        assert_eq!(w.as_slice(), &[3]);
        assert_eq!(t.get(id2).err(), Some(KitError::BadPortId));
    }
}
