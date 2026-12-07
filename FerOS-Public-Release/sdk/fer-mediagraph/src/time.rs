//! Relógio de mídia (`BTimeSource`): liga o **tempo de apresentação** (µs, o dos carimbos) ao **tempo real** do
//! sistema (`system_time`, µs). `perf = perf_anchor + (real - real_anchor) * drift`.
//!
//! [`DriftEstimator`] transforma observações ruidosas ("o áudio está em t no instante real r", a cada ~100 ms) num
//! relógio suave: estima a velocidade relativa (drift) por mínimos quadrados e detecta saltos (seek, pausa) para
//! reancorar. O resultado é publicado na fonte de tempo do kernel e todo nó lê o mesmo relógio.

/// Drift 1,0 em ponto fixo 16.16.
pub const DRIFT_ONE: u32 = 1 << 16;
/// Faixa aceita para o drift (relógios de áudio reais ficam a centenas de ppm de 1,0).
pub const DRIFT_MIN: u32 = DRIFT_ONE - DRIFT_ONE / 20;
pub const DRIFT_MAX: u32 = DRIFT_ONE + DRIFT_ONE / 20;
/// Diferença entre o previsto e o observado acima da qual é um salto (seek, pausa, troca de faixa), não drift.
pub const JUMP_US: i64 = 250_000;

/// Visão de um relógio de mídia (o kernel ou um [`MediaClock`] local).
pub trait ClockView {
    fn perf_at(&mut self, real: u64) -> i64;
    /// Instante real do tempo de apresentação `perf` (`None` = relógio parado).
    fn real_for(&mut self, perf: i64) -> Option<u64>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaClock { pub real_anchor: u64, pub perf_anchor: i64, pub drift: u32, pub running: bool }

impl Default for MediaClock { fn default() -> Self { MediaClock::stopped(0) } }

impl MediaClock {
    pub const fn stopped(perf: i64) -> MediaClock { MediaClock { real_anchor: 0, perf_anchor: perf, drift: DRIFT_ONE, running: false } }
    pub const fn running(real: u64, perf: i64) -> MediaClock { MediaClock { real_anchor: real, perf_anchor: perf, drift: DRIFT_ONE, running: true } }
    pub fn perf(&self, real: u64) -> i64 {
        if !self.running { return self.perf_anchor; }
        (self.perf_anchor as i128 + (real as i128 - self.real_anchor as i128) * self.drift as i128 / DRIFT_ONE as i128) as i64
    }
    pub fn real(&self, perf: i64) -> Option<u64> {
        if !self.running || self.drift == 0 { return None; }
        let r = self.real_anchor as i128 + (perf as i128 - self.perf_anchor as i128) * DRIFT_ONE as i128 / self.drift as i128;
        Some(r.clamp(0, u64::MAX as i128) as u64)
    }
}

impl ClockView for MediaClock {
    fn perf_at(&mut self, real: u64) -> i64 { self.perf(real) }
    fn real_for(&mut self, perf: i64) -> Option<u64> { self.real(perf) }
}

const WINDOW: usize = 16;

/// Estimador de drift por mínimos quadrados sobre as últimas observações.
#[derive(Clone, Debug, Default)]
pub struct DriftEstimator {
    samples: [(u64, i64); WINDOW],
    n: usize,
    head: usize,
    clock: MediaClock,
    pub jumps: u32,
}

impl DriftEstimator {
    pub fn new() -> DriftEstimator { DriftEstimator::default() }
    pub fn clock(&self) -> MediaClock { self.clock }

    /// Para o relógio (pausa): mantém o tempo de apresentação atual.
    pub fn pause(&mut self, real: u64) -> MediaClock {
        self.clock = MediaClock::stopped(self.clock.perf(real));
        self.n = 0;
        self.clock
    }

    /// Recomeça do zero em `perf` agora (seek).
    pub fn reset(&mut self, real: u64, perf: i64) -> MediaClock {
        self.n = 0;
        self.head = 0;
        self.push(real, perf);
        self.clock = MediaClock::running(real, perf);
        self.clock
    }

    fn push(&mut self, real: u64, perf: i64) {
        self.samples[self.head] = (real, perf);
        self.head = (self.head + 1) % WINDOW;
        self.n = (self.n + 1).min(WINDOW);
    }

    /// "O tempo de apresentação era `perf` no instante real `real`". Devolve o relógio para publicar.
    pub fn observe(&mut self, real: u64, perf: i64) -> MediaClock {
        if self.n == 0 || !self.clock.running { self.jumps += (self.n != 0) as u32; return self.reset(real, perf); }
        let predicted = self.clock.perf(real);
        if (predicted - perf).abs() > JUMP_US { self.jumps += 1; return self.reset(real, perf); }
        self.push(real, perf);
        // regressao perf ~ real (centrada para nao estourar), em i128
        let k = self.n;
        let idx = |i: usize| self.samples[(self.head + WINDOW - k + i) % WINDOW];
        let (r0, p0) = idx(0);
        let (mut sx, mut sy) = (0i128, 0i128);
        for i in 0..k { let (r, p) = idx(i); sx += (r - r0) as i128; sy += (p - p0) as i128; }
        let (mx, my) = (sx / k as i128, sy / k as i128);
        let (mut sxx, mut sxy) = (0i128, 0i128);
        for i in 0..k {
            let (r, p) = idx(i);
            let (dx, dy) = ((r - r0) as i128 - mx, (p - p0) as i128 - my);
            sxx += dx * dx;
            sxy += dx * dy;
        }
        let drift = if k >= 3 && sxx > 0 { ((sxy * DRIFT_ONE as i128) / sxx).clamp(DRIFT_MIN as i128, DRIFT_MAX as i128) as u32 } else { self.clock.drift };
        // ancora na reta ajustada no instante mais recente (suaviza o ruido da observacao)
        let fit = p0 as i128 + my + ((real - r0) as i128 - mx) * drift as i128 / DRIFT_ONE as i128;
        self.clock = MediaClock { real_anchor: real, perf_anchor: fit as i64, drift, running: true };
        self.clock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_maps_both_ways_and_stops() {
        let c = MediaClock { real_anchor: 1_000_000, perf_anchor: 0, drift: DRIFT_ONE + DRIFT_ONE / 100, running: true };
        assert!((c.perf(2_000_000) - 1_010_000).abs() <= 10, "drift 655/65536 ~ 1 %");
        assert!(c.real(c.perf(2_000_000)).unwrap().abs_diff(2_000_000) <= 1);
        assert_eq!(MediaClock::stopped(5).perf(99), 5);
        assert_eq!(MediaClock::stopped(5).real(5), None);
    }

    #[test]
    fn estimator_converges_on_a_fast_audio_clock_despite_jitter() {
        let mut e = DriftEstimator::new();
        // relogio de audio 0,2 % mais rapido, observado a cada 100 ms com +-3 ms de ruido
        let jitter = [0i64, 3000, -2000, 1000, -3000, 2500, -1500, 500];
        let mut last = MediaClock::default();
        for k in 0..40u64 {
            let real = 10_000_000 + k * 100_000;
            let perf = (k * 100_000 * 1002 / 1000) as i64 + jitter[k as usize % 8];
            last = e.observe(real, perf);
        }
        let ppm = (last.drift as i64 - DRIFT_ONE as i64) * 1_000_000 / DRIFT_ONE as i64;
        assert!((ppm - 2000).abs() < 400, "drift estimado {ppm} ppm");
        // previsao 1 s a frente com erro de poucos ms
        let real = 10_000_000 + 40 * 100_000 + 1_000_000;
        let truth = ((40u64 * 100_000 + 1_000_000) * 1002 / 1000) as i64;
        assert!((last.perf(real) - truth).abs() < 5_000, "{} vs {}", last.perf(real), truth);
        assert_eq!(e.jumps, 0);
    }

    #[test]
    fn a_seek_is_a_jump_not_drift() {
        let mut e = DriftEstimator::new();
        for k in 0..10u64 { e.observe(k * 100_000, (k * 100_000) as i64); }
        let c = e.observe(1_000_000, 30_000_000);
        assert_eq!(e.jumps, 1);
        assert_eq!((c.perf(1_000_000), c.drift), (30_000_000, DRIFT_ONE));
        let p = e.pause(1_500_000);
        assert!(!p.running && p.perf(9_000_000) == 30_500_000);
    }
}
