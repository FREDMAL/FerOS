//! C21: **supervisor de serviços** (auto-recuperação). A interface vigia os processos que ela lança (rede, bateria e
//! botões, mídia): se um cai (pânico, falta de página, vigia de tempo, memória acabou), ele é recriado sozinho em
//! frações de segundo, e a interface continua. Como no seL4 e no BeOS: o driver é um processo comum; cair é um evento
//! de rotina, não um travamento do sistema.
//!
//! Aqui fica só a REGRA (pura, testada no host): quando recriar e quando desistir. A interface pergunta ao kernel se o
//! processo vive (`sys::proc_alive`) e chama `died`/`due`/`started`.
//!
//! Regra: a 1ª recriação é imediata (≥ 100 ms depois da queda), a 2ª depois de 1 s, a 3ª depois de 3 s; mais de
//! `BURST` quedas em `WINDOW_MS` = desiste por `COOLDOWN_MS` (um serviço que cai sempre não vira um laço que come o
//! processador); `TOTAL` quedas desde o boot = desiste de vez e avisa.

/// Quedas toleradas dentro da janela antes de esfriar.
pub const BURST: u32 = 3;
pub const WINDOW_MS: u64 = 60_000;
/// Espera depois de estourar a janela.
pub const COOLDOWN_MS: u64 = 120_000;
/// Teto desde o boot.
pub const TOTAL: u32 = 12;
/// Espera antes da n-ésima recriação dentro da janela.
const DELAYS_MS: [u64; 3] = [100, 1_000, 3_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Vivo (ou ainda não lançado).
    Fine,
    /// Caiu: recriar quando `due` disser (já agendado).
    Scheduled { at_ms: u64 },
    /// Caiu demais em pouco tempo: espera esfriar.
    Cooling { until_ms: u64 },
    /// Desistiu (teto desde o boot).
    GaveUp,
}

#[derive(Clone, Debug)]
pub struct Supervised {
    pub name: &'static str,
    pub pid: Option<u32>,
    /// Recriações feitas desde o boot.
    pub restarts: u32,
    falls_in_window: u32,
    window_start: u64,
    next_at: Option<u64>,
    cooling_until: u64,
    gave_up: bool,
    /// Quando caiu pela última vez (para medir quanto o serviço ficou fora).
    pub fell_at: u64,
}

impl Default for Supervised { fn default() -> Self { Self::new("servico") } }

impl Supervised {
    pub const fn new(name: &'static str) -> Self {
        Self { name, pid: None, restarts: 0, falls_in_window: 0, window_start: 0, next_at: None, cooling_until: 0, gave_up: false, fell_at: 0 }
    }
    /// O serviço subiu com este pid.
    pub fn started(&mut self, pid: u32) { self.pid = Some(pid); self.next_at = None; }
    /// O processo `pid` sumiu: decide quando recriar.
    pub fn died(&mut self, now_ms: u64) -> Verdict {
        self.pid = None;
        self.fell_at = now_ms;
        if self.restarts >= TOTAL { self.gave_up = true; self.next_at = None; return Verdict::GaveUp; }
        if self.falls_in_window == 0 || now_ms.saturating_sub(self.window_start) > WINDOW_MS { self.window_start = now_ms; self.falls_in_window = 0; }
        self.falls_in_window += 1;
        if self.falls_in_window > BURST {
            self.cooling_until = now_ms + COOLDOWN_MS;
            self.falls_in_window = 0;
            self.next_at = Some(self.cooling_until);
            return Verdict::Cooling { until_ms: self.cooling_until };
        }
        let at = now_ms + DELAYS_MS[(self.falls_in_window as usize - 1).min(DELAYS_MS.len() - 1)];
        self.next_at = Some(at);
        Verdict::Scheduled { at_ms: at }
    }
    /// Hora de recriar? (se sim, conta a recriação; chame `started` com o pid novo ou `died` de novo se falhar)
    pub fn due(&mut self, now_ms: u64) -> bool {
        match self.next_at {
            Some(t) if now_ms >= t && !self.gave_up => { self.next_at = None; self.restarts += 1; true }
            _ => false,
        }
    }
    pub fn verdict(&self) -> Verdict {
        if self.gave_up { return Verdict::GaveUp; }
        match self.next_at {
            Some(t) if t == self.cooling_until && t != 0 => Verdict::Cooling { until_ms: t },
            Some(t) => Verdict::Scheduled { at_ms: t },
            None => Verdict::Fine,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_restart_is_quick_then_backs_off_then_cools_down() {
        let mut s = Supervised::new("net-svc");
        s.started(10);
        assert_eq!(s.died(1_000), Verdict::Scheduled { at_ms: 1_100 });
        assert!(!s.due(1_050));
        assert!(s.due(1_100), "100 ms depois da queda");
        s.started(11);
        assert_eq!(s.died(2_000), Verdict::Scheduled { at_ms: 3_000 });
        assert!(s.due(3_000));
        s.started(12);
        assert_eq!(s.died(4_000), Verdict::Scheduled { at_ms: 7_000 });
        assert!(s.due(7_000));
        s.started(13);
        // 4a queda no mesmo minuto: esfria 2 minutos
        assert_eq!(s.died(8_000), Verdict::Cooling { until_ms: 128_000 });
        assert!(!s.due(100_000));
        assert!(s.due(128_000));
        assert_eq!(s.restarts, 4);
    }

    #[test]
    fn falls_far_apart_always_get_the_quick_restart_and_there_is_a_total_cap() {
        let mut s = Supervised::new("acpi-svc");
        let mut now = 0;
        for k in 0..TOTAL {
            s.started(100 + k);
            now += 5 * 60_000; // uma queda a cada 5 minutos
            assert_eq!(s.died(now), Verdict::Scheduled { at_ms: now + 100 }, "queda {k}");
            assert!(s.due(now + 100));
        }
        s.started(999);
        assert_eq!(s.died(now + 10 * 60_000), Verdict::GaveUp);
        assert!(!s.due(u64::MAX));
        assert_eq!(s.verdict(), Verdict::GaveUp);
    }
}
