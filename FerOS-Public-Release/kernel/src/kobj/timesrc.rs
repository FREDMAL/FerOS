//! C3.174 — fontes de tempo (o relógio de mídia do Media Kit, `BTimeSource`), mantidas pelo kernel.
//!
//! Uma fonte de tempo liga o **tempo de apresentação** ("performance time", em µs, o tempo dos carimbos dos quadros e
//! amostras) ao **tempo real** do sistema (`system_time`, µs desde o boot): `perf = perf_anchor + (real - real_anchor) *
//! drift`. Quem toca o áudio publica âncoras e o desvio do relógio da placa (drift); o decodificador de vídeo e a saída
//! de vídeo leem a mesma fonte e calculam QUANDO (em tempo real) cada quadro tem de aparecer — a sincronia A/V vem daí,
//! mesmo que um estágio atrase. A fonte 0 é o próprio relógio do sistema (perf = real).
//!
//! Melhoria sobre o BeOS: a fonte vive no kernel, então qualquer team a lê com uma syscall barata e uma publicação é
//! atômica para todos (no BeOS cada nó consultava o servidor de mídia por mensagens).
use super::{KitError, Name};

pub const MAX_TIME_SOURCES: usize = 16;
/// Drift 1.0 em ponto fixo 16.16.
pub const DRIFT_ONE: u32 = 1 << 16;
/// Id da fonte do sistema (sempre existe; não pode ser publicada).
pub const SYSTEM_TIME_SOURCE: i32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeSource {
    pub id: i32,
    pub team: u32,
    pub name: Name,
    pub running: bool,
    pub real_anchor: u64,
    pub perf_anchor: i64,
    /// Velocidade do tempo de apresentação relativa ao real (16.16): 1.0 = 65536.
    pub drift: u32,
    /// Conta publicações (quem lê pode detectar uma troca de âncora).
    pub generation: u32,
}

impl TimeSource {
    /// Tempo de apresentação no instante real `real`.
    pub fn perf_at(&self, real: u64) -> i64 {
        if !self.running { return self.perf_anchor; }
        let d = real as i128 - self.real_anchor as i128;
        (self.perf_anchor as i128 + d * self.drift as i128 / DRIFT_ONE as i128) as i64
    }
    /// Instante real em que o tempo de apresentação `perf` acontece (`None` se a fonte está parada).
    pub fn real_for(&self, perf: i64) -> Option<u64> {
        if !self.running || self.drift == 0 { return None; }
        let d = perf as i128 - self.perf_anchor as i128;
        let r = self.real_anchor as i128 + d * DRIFT_ONE as i128 / self.drift as i128;
        Some(r.clamp(0, u64::MAX as i128) as u64)
    }
}

pub struct TimeSources { t: [Option<TimeSource>; MAX_TIME_SOURCES], generation: i32 }

impl Default for TimeSources { fn default() -> Self { Self::new() } }

impl TimeSources {
    pub const fn new() -> Self { TimeSources { t: [None; MAX_TIME_SOURCES], generation: 0 } }

    fn idx(&self, id: i32) -> Result<usize, KitError> {
        if id <= 0 { return Err(KitError::BadValue); }
        let i = id as usize % MAX_TIME_SOURCES;
        match &self.t[i] { Some(s) if s.id == id => Ok(i), _ => Err(KitError::BadValue) }
    }

    /// A fonte `id` (0 = relógio do sistema).
    pub fn get(&self, id: i32) -> Result<TimeSource, KitError> {
        if id == SYSTEM_TIME_SOURCE {
            return Ok(TimeSource { id: 0, team: 0, name: super::name("system"), running: true, real_anchor: 0, perf_anchor: 0, drift: DRIFT_ONE, generation: 0 });
        }
        self.idx(id).map(|i| self.t[i].unwrap())
    }

    /// Cria parada, com âncora (0, `now`).
    pub fn create(&mut self, team: u32, name: Name, now: u64) -> Result<i32, KitError> {
        let i = self.t.iter().enumerate().skip(1).find(|(_, s)| s.is_none()).map(|(i, _)| i).ok_or(KitError::NoMemory)?;
        self.generation = self.generation.wrapping_add(1).max(1);
        let id = ((self.generation as i64 % (i32::MAX as i64 / MAX_TIME_SOURCES as i64)) * MAX_TIME_SOURCES as i64 + i as i64) as i32;
        let id = if id <= 0 { i as i32 + MAX_TIME_SOURCES as i32 } else { id };
        self.t[i] = Some(TimeSource { id, team, name, running: false, real_anchor: now, perf_anchor: 0, drift: DRIFT_ONE, generation: 0 });
        Ok(id)
    }

    /// Publica âncora e drift (só o team dono). Drift aceito entre 0,5x e 2x (relógios de áudio reais ficam a ppm de 1,0).
    pub fn publish(&mut self, team: u32, id: i32, perf: i64, real: u64, drift: u32, running: bool) -> Result<(), KitError> {
        if id == SYSTEM_TIME_SOURCE { return Err(KitError::NotAllowed); }
        if !(DRIFT_ONE / 2..=DRIFT_ONE * 2).contains(&drift) { return Err(KitError::BadValue); }
        let i = self.idx(id)?;
        let s = self.t[i].as_mut().unwrap();
        if s.team != team { return Err(KitError::NotAllowed); }
        s.perf_anchor = perf; s.real_anchor = real; s.drift = drift; s.running = running;
        s.generation = s.generation.wrapping_add(1);
        Ok(())
    }

    pub fn delete(&mut self, team: u32, id: i32) -> Result<(), KitError> {
        let i = self.idx(id)?;
        if team != 0 && self.t[i].unwrap().team != team { return Err(KitError::NotAllowed); }
        self.t[i] = None;
        Ok(())
    }

    pub fn team_died(&mut self, team: u32) -> usize {
        let mut n = 0;
        for s in self.t.iter_mut() { if s.is_some_and(|x| x.team == team) { *s = None; n += 1; } }
        n
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::kobj::name;

    #[test]
    fn perf_and_real_time_map_both_ways_with_drift() {
        let mut t = TimeSources::new();
        let id = t.create(3, name("audio"), 1_000).unwrap();
        assert_eq!(t.get(id).unwrap().real_for(0), None, "parada: sem instante real");
        // a placa de audio anda 0,1 % mais rapido que o relogio do sistema
        let drift = DRIFT_ONE + DRIFT_ONE / 1000;
        t.publish(3, id, 500_000, 2_000_000, drift, true).unwrap();
        let s = t.get(id).unwrap();
        assert_eq!(s.perf_at(2_000_000), 500_000);
        let p = s.perf_at(3_000_000);
        assert!((p - 1_501_000).abs() <= 10, "1 s real = ~1,001 s de midia: {p}");
        let r = s.real_for(p).unwrap();
        assert!(r.abs_diff(3_000_000) <= 1, "ida e volta: {r}");
        assert_eq!(t.publish(4, id, 0, 0, DRIFT_ONE, true), Err(KitError::NotAllowed), "so o dono publica");
        assert_eq!(t.publish(3, id, 0, 0, DRIFT_ONE * 3, true), Err(KitError::BadValue));
        assert_eq!(t.get(0).unwrap().perf_at(1234), 1234, "fonte do sistema");
        assert_eq!(t.publish(3, 0, 0, 0, DRIFT_ONE, true), Err(KitError::NotAllowed));
        assert_eq!(t.team_died(3), 1);
        assert!(t.get(id).is_err());
    }
}
