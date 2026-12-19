//! C27.5: **som envolvente** (o "som de cinema" do Fer) e o limitador de picos.
//!
//! O alto-falante de um tablet é pequeno e os filmes são gravados baixo (a fala fica uns 20 dB abaixo do fundo de
//! escala, para sobrar espaço às explosões). Só aumentar o volume estoura os picos e a fala continua baixa. O realce,
//! ligado pelo usuário, faz nesta ordem, só na música/filme (os sons da interface passam intactos):
//!
//! 1. **nivelador**: mede a energia dos últimos segundos e traz o que está baixo para perto de −15 dBFS (até +12 dB;
//!    não mexe no silêncio e recua depressa quando o som cresce);
//! 2. **equalizador**: corta o subgrave que um alto-falante pequeno não toca e só gasta o amplificador, reforça o grave
//!    audível, a presença (fala) e o brilho;
//! 3. **abertura estéreo**: aumenta a diferença entre esquerda e direita (o centro, onde está a fala, não muda).
//!
//! O [`Limiter`] vale sempre, com ou sem realce: abaixa o ganho no instante em que um pico passaria do fundo de escala e
//! o devolve devagar. É ele que deixa o volume passar de 100 % sem virar distorção.
//!
//! Tudo é `Clone` e pequeno: o driver guarda cópias do mixer para voltar atrás (ver `driver.rs`).

const RATE: f32 = crate::player::OUT_RATE as f32;

/// Filtro de 2ª ordem (forma direta transposta II) para os dois canais.
#[derive(Clone, Copy)]
struct Biquad { b0: f32, b1: f32, b2: f32, a1: f32, a2: f32, z: [[f32; 2]; 2] }

impl Biquad {
    fn norm(b: [f32; 3], a: [f32; 3]) -> Biquad { Biquad { b0: b[0] / a[0], b1: b[1] / a[0], b2: b[2] / a[0], a1: a[1] / a[0], a2: a[2] / a[0], z: [[0.0; 2]; 2] } }
    fn w(f: f32) -> (f32, f32) { let w = 2.0 * core::f32::consts::PI * f / RATE; (libm::cosf(w), libm::sinf(w)) }
    /// Passa-altas de Butterworth.
    fn highpass(f: f32) -> Biquad {
        let (c, s) = Self::w(f);
        let al = s / core::f32::consts::SQRT_2;
        Self::norm([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al])
    }
    /// Sino: `db` em `f`.
    fn peak(f: f32, q: f32, db: f32) -> Biquad {
        let (c, s) = Self::w(f);
        let (a, al) = (libm::powf(10.0, db / 40.0), s / (2.0 * q));
        Self::norm([1.0 + al * a, -2.0 * c, 1.0 - al * a], [1.0 + al / a, -2.0 * c, 1.0 - al / a])
    }
    /// Prateleira de agudos: `db` acima de `f`.
    fn highshelf(f: f32, db: f32) -> Biquad {
        let (c, s) = Self::w(f);
        let a = libm::powf(10.0, db / 40.0);
        let k = 2.0 * libm::sqrtf(a) * s / core::f32::consts::SQRT_2;
        Self::norm([a * ((a + 1.0) + (a - 1.0) * c + k), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - k)],
                   [(a + 1.0) - (a - 1.0) * c + k, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - k])
    }
    #[inline]
    fn run(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        // o resto de um filtro depois do silêncio não pode virar número denormal (cada um custa centenas de ciclos)
        if z[0].abs() < 1e-18 { z[0] = 0.0; }
        if z[1].abs() < 1e-18 { z[1] = 0.0; }
        y
    }
}

/// Nível a que o nivelador leva o som (RMS) e quanto pode subir.
pub const ALVO_RMS: f32 = 0.18;
pub const GANHO_MAX: f32 = 4.0;
/// Abaixo disto é silêncio/ruído de fundo: o ganho fica onde está.
const SILENCIO_RMS: f32 = 0.0018;
/// O nivelador decide a cada tantos quadros (~5 ms).
const BLOCO: u32 = 240;

#[derive(Clone)]
pub struct Realce { eq: [Biquad; 4], soma: f32, n: u32, rms2: f32, ganho: f32, abertura: f32 }

impl Default for Realce { fn default() -> Self { Self::new() } }

impl Realce {
    pub fn new() -> Realce {
        Realce { eq: [Biquad::highpass(75.0), Biquad::peak(190.0, 0.8, 4.0), Biquad::peak(2900.0, 0.8, 3.0), Biquad::highshelf(8500.0, 3.0)],
                 soma: 0.0, n: 0, rms2: 0.0, ganho: 1.0, abertura: 1.35 }
    }
    /// O ganho do nivelador agora (diagnóstico e testes).
    pub fn ganho(&self) -> f32 { self.ganho }

    #[inline]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        self.soma += (l * l + r * r) * 0.5;
        self.n += 1;
        if self.n >= BLOCO {
            let e = self.soma / self.n as f32;
            self.soma = 0.0;
            self.n = 0;
            // a medida sobe em ~60 ms (uma explosão derruba o ganho logo) e desce em ~1,5 s (a fala não "respira")
            self.rms2 += (e - self.rms2) * if e > self.rms2 { 0.08 } else { 0.0035 };
            let rms = libm::sqrtf(self.rms2);
            if rms > SILENCIO_RMS {
                let quer = (ALVO_RMS / rms).clamp(1.0, GANHO_MAX);
                self.ganho += (quer - self.ganho) * if quer < self.ganho { 0.12 } else { 0.006 };
            }
        }
        let (mut l, mut r) = (l * self.ganho, r * self.ganho);
        for f in self.eq.iter_mut() { l = f.run(0, l); r = f.run(1, r); }
        let (m, s) = ((l + r) * 0.5, (l - r) * 0.5 * self.abertura);
        (m + s, m - s)
    }
}

/// Teto do limitador (−0,4 dBFS).
pub const TETO: f32 = 0.955;
const SEGURA: u32 = 480;

/// Limitador de picos: os dois canais com o mesmo ganho (a imagem estéreo não anda). O ganho cai no próprio pico, fica
/// 10 ms e volta em ~150 ms.
#[derive(Clone)]
pub struct Limiter { g: f32, segura: u32 }

impl Default for Limiter { fn default() -> Self { Limiter { g: 1.0, segura: 0 } } }

impl Limiter {
    pub fn gain(&self) -> f32 { self.g }
    #[inline]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let p = l.abs().max(r.abs());
        if p * self.g > TETO { self.g = TETO / p; self.segura = SEGURA; }
        else if self.segura > 0 { self.segura -= 1; }
        else if self.g < 1.0 { self.g = (self.g + (1.0 - self.g) * 0.00014 + 1e-7).min(1.0); }
        // o crescimento do ganho pode passar do teto por um fio numa amostra: fecha aqui
        ((l * self.g).clamp(-1.0, 1.0), (r * self.g).clamp(-1.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;

    fn tom(f: f32, a: f32, n: usize) -> std::vec::Vec<f32> { (0..n).map(|i| a * libm::sinf(2.0 * core::f32::consts::PI * f * i as f32 / RATE)).collect() }
    fn rms(v: &[f32]) -> f32 { (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt() }

    #[test]
    fn o_limitador_nunca_passa_do_teto_e_nao_mexe_no_que_cabe() {
        let mut l = Limiter::default();
        for x in tom(440.0, 0.9, 4800) { assert_eq!(l.run(x, -x), (x, -x), "cabe: passa intacto"); }
        let alto: std::vec::Vec<f32> = tom(440.0, 5.0, 48000).into_iter().map(|x| l.run(x, x * 0.5)).map(|(a, b)| { assert!(a.abs() <= TETO + 0.01 && (b - a * 0.5).abs() < 1e-5); a }).collect();
        // um seno limitado continua seno (não vira onda quadrada): RMS/pico perto de 0,707
        let p = alto[4800..].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!((rms(&alto[4800..]) / p - 0.707).abs() < 0.03, "forma da onda preservada: {}", rms(&alto[4800..]) / p);
        // acabou o pico: o ganho volta
        for _ in 0..48000 { l.run(0.1, 0.1); }
        assert!(l.gain() > 0.99, "{}", l.gain());
    }

    #[test]
    fn o_nivelador_levanta_a_fala_baixa_recua_no_alto_e_deixa_o_silencio() {
        let mut r = Realce::new();
        let baixo = tom(1000.0, 0.04, 48000 * 6);
        let out: std::vec::Vec<f32> = baixo.iter().map(|&x| r.run(x, x).0).collect();
        let ganho = rms(&out[48000 * 5..]) / rms(&baixo[48000 * 5..]);
        assert!(ganho > 3.0, "fala baixa sobe pelo menos 9 dB (veio {ganho:.2}x)");
        let g = r.ganho();
        for _ in 0..48000 * 5 { r.run(0.0, 0.0); }
        assert!((r.ganho() - g).abs() < 0.35, "o silencio nao infla o ganho: {} -> {}", g, r.ganho());
        for x in tom(1000.0, 0.8, 48000) { r.run(x, x); }
        assert!(r.ganho() < 1.1, "um trecho alto derruba o ganho em menos de 1 s: {}", r.ganho());
    }

    #[test]
    fn a_abertura_nao_muda_o_centro_e_os_filtros_sao_estaveis() {
        let mut r = Realce::new();
        for x in tom(700.0, 0.3, 4800) { let (a, b) = r.run(x, x); assert!((a - b).abs() < 1e-6, "mono continua mono"); }
        let mut r = Realce::new();
        let mut x = 12345u32;
        for _ in 0..480_000 {
            x ^= x << 13; x ^= x >> 17; x ^= x << 5;
            let v = (x as f32 / u32::MAX as f32 - 0.5) * 2.0;
            let (a, b) = r.run(v, -v);
            assert!(a.is_finite() && b.is_finite() && a.abs() < 12.0, "{a}");
        }
    }
}
