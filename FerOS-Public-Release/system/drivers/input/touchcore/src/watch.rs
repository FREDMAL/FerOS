/// **Vigia do toque mudo.** Defeito visto no aparelho: o painel para de mandar relatorios *sem dar erro* (leituras vazias para
/// sempre, quadros subindo, tela sem resposta ao toque), entao a recuperacao por erro de barramento nunca dispara.
/// Silencio sozinho nao prova nada (ninguem tocando tambem e silencio); a prova e **outra entrada depois do ultimo toque**
/// (botao, teclado, mouse): se o sistema recebeu entrada ha pouco e o ultimo relatorio do painel e bem mais antigo, o painel travou.
/// Entao reabre o painel (reset I2C-HID), com espera crescente (15 s, 30 s ... 10 min) para nao incomodar quem usa so o teclado.
pub struct Silence { seen_ms: u64, next_ms: u64, gap_ms: u64, wake_next_ms: u64, blank_next_ms: u64, pub rearms: u32, pub wake_rearms: u32, pub blank_rearms: u32 }

impl Silence {
    pub const FIRST_GAP_MS: u64 = 15_000;
    pub const MAX_GAP_MS: u64 = 600_000;
    /// a outra entrada tem que ser pelo menos 10 s mais nova que o ultimo relatorio do painel
    pub const MARGIN_S: f32 = 10.0;
    /// ao acordar por botao, painel calado ha mais que isso = reabrir. C24: 3 s (antes 30 s). Reabrir custa ~50 ms do
    /// barramento e e inofensivo; quem acorda pelo botao quase sempre vai tocar em seguida, e o painel mudo e justamente
    /// o caso em que o ultimo relatorio pode ter so alguns segundos (a pessoa tocou, nada aconteceu, apertou o botao).
    pub const WAKE_SILENCE_MS: u64 = 3_000;
    pub fn new(now: u64) -> Self { Silence { seen_ms: now, next_ms: 0, gap_ms: Self::FIRST_GAP_MS, wake_next_ms: 0, blank_next_ms: 0, rearms: 0, wake_rearms: 0, blank_rearms: 0 } }
    /// Chegou um relatorio de toque: o painel esta vivo.
    pub fn report(&mut self, now: u64) { self.seen_ms = now; self.next_ms = 0; self.gap_ms = Self::FIRST_GAP_MS; }
    pub fn silent_s(&self, now: u64) -> f32 { now.saturating_sub(self.seen_ms) as f32 / 1000.0 }
    /// `idle_s`: segundos desde a ultima entrada de qualquer tipo. `Some(silencio_em_s)` = reabrir o painel agora.
    pub fn check(&mut self, now: u64, idle_s: f32, finger_down: bool) -> Option<f32> {
        if finger_down || now < self.next_ms { return None; }
        let silent = self.silent_s(now);
        if silent <= idle_s + Self::MARGIN_S { return None; }
        self.rearms += 1;
        self.next_ms = now + self.gap_ms;
        self.gap_ms = (self.gap_ms * 2).min(Self::MAX_GAP_MS);
        Some(silent)
    }
    /// A tela acordou. Se foi por toque, o relatorio e recente; se foi pelo botao e o painel esta calado ha muito, reabre (no maximo a cada 10 s).
    pub fn on_wake(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.seen_ms) < Self::WAKE_SILENCE_MS || now < self.wake_next_ms { return false; }
        self.wake_rearms += 1;
        self.wake_next_ms = now + 2_000;
        true
    }
    /// C24: a tela apagou (ninguem esta tocando): reabre o painel ja, no escuro, para ele estar novo quando a pessoa
    /// acordar. No maximo a cada 10 s (apagar/acender seguidos pelo botao).
    pub fn on_blank(&mut self, now: u64) -> bool {
        if now < self.blank_next_ms { return false; }
        self.blank_next_ms = now + 10_000;
        self.blank_rearms += 1;
        true
    }
}

#[cfg(test)]
mod silence_tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    #[test]
    fn nobody_touching_is_not_a_dead_panel() {
        let mut s = Silence::new(0);
        // 10 min sem nenhuma entrada: silencio == ocioso
        assert_eq!(s.check(600_000, 600.0, false), None);
        assert_eq!(s.rearms, 0);
    }

    #[test]
    fn the_real_failure_other_input_after_the_last_touch_rearms() {
        // foto do aparelho: ultimo toque aos 559 s, agora 1227 s, ocioso ha 32 s (alguem apertou o botao)
        let mut s = Silence::new(0);
        s.report(559_000);
        let r = s.check(1_227_000, 32.0, false).expect("deve reabrir");
        assert!((r - 668.0).abs() < 0.1);
    }

    #[test]
    fn a_finger_down_or_a_recent_touch_never_rearms() {
        let mut s = Silence::new(0);
        s.report(100_000);
        assert_eq!(s.check(200_000, 1.0, true), None, "dedo no vidro");
        assert_eq!(s.check(105_000, 0.5, false), None, "toque ha 5 s");
    }

    #[test]
    fn backoff_doubles_up_to_ten_minutes_and_a_report_resets_it() {
        let mut s = Silence::new(0);
        s.report(0);
        let mut now = 100_000u64;
        let mut gaps = Vec::new();
        for _ in 0..9 {
            assert!(s.check(now, 0.0, false).is_some());
            let g = s.next_ms - now;
            gaps.push(g);
            assert_eq!(s.check(now + g - 1, 0.0, false), None, "dentro da espera nao repete");
            now += g;
        }
        assert_eq!(gaps, vec![15_000, 30_000, 60_000, 120_000, 240_000, 480_000, 600_000, 600_000, 600_000]);
        s.report(now);
        let n2 = now + 100_000;
        assert!(s.check(n2, 0.0, false).is_some());
        assert_eq!(s.next_ms - n2, 15_000, "voltou ao primeiro intervalo");
    }

    #[test]
    fn waking_by_button_after_a_long_silence_rearms_but_waking_by_touch_does_not() {
        let mut s = Silence::new(0);
        s.report(100_000);
        assert!(!s.on_wake(100_050), "acordou pelo proprio toque");
        assert!(s.on_wake(104_000), "C24: acordou pelo botao, painel calado ha 4 s (tocou, nada aconteceu, apertou)");
        assert!(!s.on_wake(105_000), "no maximo a cada 2 s");
        assert!(s.on_wake(200_000));
        assert_eq!(s.wake_rearms, 2);
        assert!(s.on_blank(200_100) && !s.on_blank(205_000) && s.on_blank(211_000), "ao apagar: no maximo a cada 10 s");
    }
}
