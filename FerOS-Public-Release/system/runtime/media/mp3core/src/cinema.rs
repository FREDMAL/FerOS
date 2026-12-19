//! C27.7: **som de filme em dois alto-falantes** (5.1, 6.1, 7.1 → estéreo).
//!
//! Até a C27.6 a mistura para estéreo seguia a receita "sem nunca saturar": `L + 0,707·C + 0,707·Ls`, tudo dividido
//! pela soma dos pesos (÷2,41 num 5.1, −7,7 dB) e depois ×1,7. Num filme isso deixa a fala, que só existe no canal
//! central e é gravada uns 27 dB abaixo do fundo de escala (para sobrar lugar às explosões), em torno de −33 dBFS: mesmo
//! com o volume em 200 % ela fica baixa no alto-falante de um tablet.
//!
//! Agora, só para fontes com mais de 2 canais (música estéreo não muda em nada):
//! 1. **fala inteira**: o central entra com peso 1 nos dois lados (+3 dB sobre a receita antiga); surround −3 dB; o
//!    LFE fica de fora, como em todo player (o alto-falante de tablet não toca subgrave);
//! 2. **sem dividir pela soma**: quem segura o pico raro é o passo 4, não um corte permanente de 7,7 dB;
//! 3. **nivelador**: mede a energia dos últimos instantes e leva o som para perto de −17 dBFS (até +12 dB). Sobe
//!    devagar (a fala não "respira"), desce depressa (uma explosão não estoura) e não mexe no silêncio;
//! 4. **joelho suave**: até 0,8 passa intacto; acima, comprime até ±1 (nada de estalo de corte).
//!
//! Resultado num filme típico (fala a −31 dBFS no central): sai a ~−20 dBFS, 9 dB acima da C27.6.
use core::f32::consts::FRAC_1_SQRT_2 as S;

/// Nível (RMS) a que o nivelador leva o som e quanto ele pode subir ou descer.
pub const ALVO_RMS: f32 = 0.14;
pub const GANHO_MAX: f32 = 4.0;
pub const GANHO_MIN: f32 = 0.5;
/// Abaixo disto é silêncio ou ruído de fundo: o ganho fica onde está.
const SILENCIO_RMS: f32 = 0.003;
/// O nivelador decide a cada tantos pares de amostras (~10 ms a 48 kHz).
const BLOCO: u32 = 480;

/// Estado da mistura de cinema de um fluxo (um por arquivo aberto; um salto não precisa zerar).
#[derive(Clone, Copy, Debug)]
pub struct Cinema { g: f32, quer: f32, rms2: f32, soma: f32, n: u32 }

impl Default for Cinema { fn default() -> Self { Self::nova() } }

impl Cinema {
    pub const fn nova() -> Cinema { Cinema { g: 1.0, quer: 1.0, rms2: 0.0, soma: 0.0, n: 0 } }
    /// O ganho do nivelador agora (diagnóstico e testes).
    pub fn ganho(&self) -> f32 { self.g }

    /// Um par já misturado (com [`pesos`] ou [`de_51`]) → amostras de 16 bits.
    #[inline]
    pub fn sai(&mut self, l: f32, r: f32) -> (i16, i16) {
        self.soma += (l * l + r * r) * 0.5;
        self.n += 1;
        if self.n >= BLOCO {
            let e = self.soma / self.n as f32;
            self.soma = 0.0;
            self.n = 0;
            // a medida sobe em ~50 ms e desce em ~2 s; um bloco de silêncio (pausa entre falas) não entra nela, senão o
            // ganho subiria durante a pausa e o ruído de fundo cresceria
            if e > SILENCIO_RMS * SILENCIO_RMS {
                self.rms2 += (e - self.rms2) * if e > self.rms2 { 0.18 } else { 0.005 };
                self.quer = (ALVO_RMS / libm::sqrtf(self.rms2)).clamp(GANHO_MIN, GANHO_MAX);
            }
        }
        // por amostra, para o ganho nunca dar degrau: desce em ~5 ms, sobe em ~0,7 s
        self.g += (self.quer - self.g) * if self.quer < self.g { 0.004 } else { 0.000_03 };
        (joelho(l * self.g), joelho(r * self.g))
    }
}

/// Até 0,8 intacto; acima, comprime até ±1.
#[inline]
pub fn joelho(v: f32) -> i16 {
    let a = v.abs();
    let y = if a <= 0.8 { a } else { 0.8 + 0.2 * libm::tanhf((a - 0.8) / 0.2) };
    libm::roundf(if v < 0.0 { -y } else { y } * 32768.0).clamp(-32768.0, 32767.0) as i16
}

/// Mistura de L, R, C, Ls, Rs (o que faltar, 0): fala inteira nos dois lados, surround −3 dB.
#[inline]
pub fn de_51(l: f32, r: f32, c: f32, ls: f32, rs: f32) -> (f32, f32) { (l + c + S * ls, r + c + S * rs) }

/// Pesos na ordem do Vorbis/Opus (L, C, R, Ls, Rs, ...; LFE fora), os mesmos de [`de_51`]. `n` ≤ 2 não usa.
pub fn pesos(n: usize) -> ([f32; 8], [f32; 8]) {
    let (l, r): (&[f32], &[f32]) = match n {
        3 => (&[1.0, 1.0, 0.0], &[0.0, 1.0, 1.0]),
        4 => (&[1.0, 0.0, S, 0.0], &[0.0, 1.0, 0.0, S]),
        5 | 6 => (&[1.0, 1.0, 0.0, S, 0.0, 0.0], &[0.0, 1.0, 1.0, 0.0, S, 0.0]),
        7 => (&[1.0, 1.0, 0.0, S, 0.0, 0.5, 0.0], &[0.0, 1.0, 1.0, 0.0, S, 0.5, 0.0]),
        _ => (&[1.0, 1.0, 0.0, S, 0.0, S, 0.0, 0.0], &[0.0, 1.0, 1.0, 0.0, S, 0.0, S, 0.0]),
    };
    let (mut wl, mut wr) = ([0f32; 8], [0f32; 8]);
    wl[..l.len()].copy_from_slice(l);
    wr[..r.len()].copy_from_slice(r);
    (wl, wr)
}

/// Testes: a referência do ffmpeg (a mesma mistura, gravada a meia escala) passada por uma [`Cinema`] nova.
#[cfg(test)]
pub(crate) fn pela_cinema(meia: &[i16]) -> alloc::vec::Vec<i16> {
    let mut c = Cinema::nova();
    meia.chunks_exact(2).flat_map(|p| { let (l, r) = c.sai(p[0] as f32 / 16384.0, p[1] as f32 / 16384.0); [l, r] }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fala de filme só no central, a −27 dBFS: sai perto do alvo, e o silêncio continua silêncio.
    #[test]
    fn fala_baixa_sobe_e_silencio_fica() {
        let mut c = Cinema::nova();
        let amp = 0.0447 * core::f32::consts::SQRT_2; // seno de RMS 0,0447 (−27 dBFS)
        let mut soma = 0f64;
        let n = 48_000 * 8;
        for i in 0..n {
            let v = amp * libm::sinf(i as f32 * 0.0523);
            let (l, r) = de_51(0.0, 0.0, v, 0.0, 0.0);
            let (a, _) = c.sai(l, r);
            if i >= n - 48_000 { soma += (a as f64 / 32768.0).powi(2); }
        }
        let rms = (soma / 48_000.0).sqrt() as f32;
        assert!(rms > ALVO_RMS * 0.8 && rms < ALVO_RMS * 1.2, "rms {}", rms);
        let g = c.ganho();
        for _ in 0..48_000 * 3 { assert_eq!(c.sai(0.0, 0.0), (0, 0)); }
        assert!((c.ganho() - g).abs() < 0.05, "o silencio mexeu no ganho: {} -> {}", g, c.ganho());
    }

    /// Uma explosão no máximo depois de fala baixa: nunca passa do fundo de escala e o ganho cai em milissegundos.
    #[test]
    fn explosao_nao_estoura() {
        let mut c = Cinema::nova();
        for i in 0..48_000 * 6 { let v = 0.03 * libm::sinf(i as f32 * 0.05); let (l, r) = de_51(0.0, 0.0, v, 0.0, 0.0); c.sai(l, r); }
        assert!(c.ganho() > 3.0);
        let mut pior = 0i32;
        for i in 0..4_800 { let v = libm::sinf(i as f32 * 0.03); let (l, r) = de_51(v, v, v, v, v); let (a, b) = c.sai(l, r); pior = pior.max((a as i32).abs()).max((b as i32).abs()); }
        assert!(pior <= 32768);
        assert!(c.ganho() < 1.0, "ganho {}", c.ganho());
    }

    #[test]
    fn pesos_iguais_a_de_51() {
        let (wl, wr) = pesos(6);
        let f = [0.1f32, 0.2, 0.3, 0.4, 0.5, 0.9]; // L C R Ls Rs LFE
        let (l, r) = de_51(f[0], f[2], f[1], f[3], f[4]);
        let (ml, mr) = (f.iter().zip(wl).map(|(a, b)| a * b).sum::<f32>(), f.iter().zip(wr).map(|(a, b)| a * b).sum::<f32>());
        assert!((l - ml).abs() < 1e-6 && (r - mr).abs() < 1e-6);
    }
}
