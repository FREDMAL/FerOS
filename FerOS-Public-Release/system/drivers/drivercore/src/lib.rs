//! **Duas filas de drivers.**
//!
//! * **Essenciais**: já validados no aparelho (tela, toque, bateria, botões, som). Nunca são desligados pelo supervisor; se ficarem lentos
//!   ou falharem, só é registrado (para a gente ver no relatório).
//! * **Experimentais**: ainda em teste (USB, Wi-Fi, mídia de pendrive). O supervisor conta **falhas** (erro) e **travadas** (uma fatia que
//!   segurou a tela mais que `SLOW_MS`). Com `STRIKES` problemas em `WINDOW_MS`, o driver entra em **quarentena**: ninguém o chama, e quem
//!   pede recebe um erro imediato em vez de congelar a tela. A quarentena dura `BASE_QUARANTINE_MS` e **dobra a cada reincidência**
//!   (até `MAX_QUARANTINE_MS`); ao sair, o primeiro problema o devolve direto à quarentena (período de prova). Depois de
//!   `CLEAN_TO_FORGIVE` execuções limpas seguidas o histórico é perdoado.
//!
//! Isto é **supervisão dentro do processo da interface**, não isolamento de processo: o kernel ainda não tem como isolar (ver CHANGELOG).
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::{format, string::String, vec::Vec};

pub const SLOW_MS: u64 = 1500;
pub const STRIKES: usize = 3;
pub const WINDOW_MS: u64 = 60_000;
pub const BASE_QUARANTINE_MS: u64 = 30_000;
pub const MAX_QUARANTINE_MS: u64 = 600_000;
pub const CLEAN_TO_FORGIVE: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier { Essential, Experimental }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health { Ok, Degraded, Quarantined }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event { Quarantined { name: &'static str, secs: u64, why: String }, Released { name: &'static str } }

struct Entry {
    name: &'static str,
    tier: Tier,
    strikes: Vec<u64>,
    until: u64,
    level: u32,
    probation: bool,
    clean: u32,
    runs: u32,
    fails: u32,
    slow: u32,
    worst_ms: u64,
    last: String,
}

pub struct Registry { entries: Vec<Entry> }

impl Registry {
    pub fn new() -> Registry { Registry { entries: Vec::new() } }

    pub fn register(&mut self, name: &'static str, tier: Tier) {
        if self.entries.iter().any(|e| e.name == name) { return; }
        self.entries.push(Entry { name, tier, strikes: Vec::new(), until: 0, level: 0, probation: false, clean: 0, runs: 0, fails: 0, slow: 0, worst_ms: 0, last: String::new() });
    }

    fn get(&self, name: &str) -> Option<&Entry> { self.entries.iter().find(|e| e.name == name) }

    pub fn tier(&self, name: &str) -> Option<Tier> { self.get(name).map(|e| e.tier) }

    pub fn health(&self, name: &str, now: u64) -> Health {
        match self.get(name) {
            None => Health::Ok,
            Some(e) if e.tier == Tier::Experimental && now < e.until => Health::Quarantined,
            Some(e) if !e.strikes.is_empty() => Health::Degraded,
            Some(_) => Health::Ok,
        }
    }

    /// Pode chamar o driver agora? (essenciais: sempre; experimentais: só fora da quarentena)
    pub fn allowed(&self, name: &str, now: u64) -> bool { self.health(name, now) != Health::Quarantined }

    /// Segundos que faltam de quarentena (0 = livre).
    pub fn quarantine_left_s(&self, name: &str, now: u64) -> u64 { self.get(name).map_or(0, |e| e.until.saturating_sub(now).div_ceil(1000)) }

    /// Registra o resultado de uma execução: `took_ms` = o quanto ela **segurou a tela** (a fatia mais longa), `ok` = terminou sem erro.
    pub fn report(&mut self, name: &'static str, now: u64, took_ms: u64, ok: bool, what: &str) -> Option<Event> {
        let e = self.entries.iter_mut().find(|e| e.name == name)?;
        e.runs += 1;
        e.worst_ms = e.worst_ms.max(took_ms);
        let slow = took_ms >= SLOW_MS;
        if slow { e.slow += 1; }
        if !ok { e.fails += 1; }
        if ok && !slow {
            e.clean += 1;
            if e.clean >= CLEAN_TO_FORGIVE { e.strikes.clear(); e.level = 0; e.probation = false; }
            return None;
        }
        e.clean = 0;
        e.last = format!("{}: {}", what, if !ok && slow { format!("falhou e travou a tela {} ms", took_ms) } else if !ok { "falhou".into() } else { format!("travou a tela {} ms", took_ms) });
        e.strikes.retain(|&t| now.saturating_sub(t) < WINDOW_MS);
        e.strikes.push(now);
        if e.tier == Tier::Essential { return None; }
        if now < e.until { return None; }
        if e.probation || e.strikes.len() >= STRIKES {
            let ms = (BASE_QUARANTINE_MS << e.level.min(10)).min(MAX_QUARANTINE_MS);
            e.level += 1;
            e.until = now + ms;
            e.probation = false;
            e.strikes.clear();
            return Some(Event::Quarantined { name, secs: ms / 1000, why: e.last.clone() });
        }
        None
    }

    /// Chamado de tempos em tempos: devolve quem saiu da quarentena (entra em período de prova).
    pub fn tick(&mut self, now: u64) -> Vec<Event> {
        let mut v = Vec::new();
        for e in self.entries.iter_mut() {
            if e.until != 0 && now >= e.until { e.until = 0; e.probation = true; v.push(Event::Released { name: e.name }); }
        }
        v
    }

    /// Relatório em texto (vai para `/downloads/drivers.txt`).
    pub fn report_text(&self, now: u64) -> String {
        let mut t = String::from("Drivers (duas filas: essenciais = conhecidos e estaveis; experimentais = em teste, com quarentena)\n");
        for tier in [Tier::Essential, Tier::Experimental] {
            t.push_str(if tier == Tier::Essential { "-- ESSENCIAIS --\n" } else { "-- EXPERIMENTAIS --\n" });
            for e in self.entries.iter().filter(|e| e.tier == tier) {
                let st = match self.health(e.name, now) { Health::Ok => "ok".into(), Health::Degraded => "com problemas recentes".into(), Health::Quarantined => format!("QUARENTENA ({} s)", self.quarantine_left_s(e.name, now)) };
                t.push_str(&format!("{}: {} | {} execucoes, {} falhas, {} travadas, pior {} ms{}\n", e.name, st, e.runs, e.fails, e.slow, e.worst_ms, if e.last.is_empty() { String::new() } else { format!(" | ultimo problema: {}", e.last) }));
            }
        }
        t
    }
}

#[cfg(test)]
mod tests;
