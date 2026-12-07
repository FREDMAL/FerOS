//! Animações: funções de easing, molas físicas e as curvas do Fluent Motion (Windows 10X).

#[allow(unused_imports)]
use crate::fmath::F32Ext;
pub fn clamp01(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = clamp01(t);
    1.0 - (1.0 - t).powi(3)
}
pub fn ease_in_out(t: f32) -> f32 {
    let t = clamp01(t);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}
/// Passa um pouco do alvo e volta: sensação de "pop" do MeeGo.
pub fn ease_out_back(t: f32) -> f32 {
    let t = clamp01(t);
    let c1 = 1.55;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

/// Curva de Bézier cúbica estilo CSS/Composition (`cubic-bezier(x1, y1, x2, y2)`), com P0=(0,0) e P3=(1,1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bezier {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl Bezier {
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Bezier {
        Bezier { x1, y1, x2, y2 }
    }
    fn sample(a: f32, b: f32, s: f32) -> f32 {
        // B(s) = 3(1-s)^2 s a + 3(1-s) s^2 b + s^3
        let i = 1.0 - s;
        3.0 * i * i * s * a + 3.0 * i * s * s * b + s * s * s
    }
    /// Progresso (0..1) no instante `t` (0..1): resolve x(s) = t e devolve y(s).
    pub fn at(&self, t: f32) -> f32 {
        let t = clamp01(t);
        if t <= 0.0 || t >= 1.0 {
            return t;
        }
        // Newton com bissecção de reserva
        let (mut lo, mut hi, mut s) = (0.0f32, 1.0f32, t);
        for _ in 0..24 {
            let x = Self::sample(self.x1, self.x2, s);
            let err = x - t;
            if err.abs() < 1e-5 {
                break;
            }
            if err > 0.0 {
                hi = s;
            } else {
                lo = s;
            }
            let i = 1.0 - s;
            let dx = 3.0 * i * i * self.x1 + 6.0 * i * s * (self.x2 - self.x1) + 3.0 * s * s * (1.0 - self.x2);
            s = if dx.abs() > 1e-4 {
                let n = s - err / dx;
                if n > lo && n < hi {
                    n
                } else {
                    (lo + hi) * 0.5
                }
            } else {
                (lo + hi) * 0.5
            };
        }
        Self::sample(self.y1, self.y2, s)
    }
}

/// Movimentos do Fluent Motion (Windows 10X): curva e duração (ms) de abertura e de fechamento.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub curve: Bezier,
    pub open_ms: f32,
    pub close_ms: f32,
}

pub mod fluent {
    use super::{Bezier, Motion};
    /// Menu Iniciar / janelas flutuantes: StartFlyout.Show, 333 ms para abrir e 200 ms para fechar.
    pub const START_FLYOUT: Motion = Motion { curve: Bezier::new(0.1, 0.9, 0.2, 1.0), open_ms: 333.0, close_ms: 200.0 };
    /// Central de Notificações / Ajustes Rápidos: 300 ms (367 ms por gesto) e 217 ms. Curva de desaceleração.
    pub const ACTION_CENTER: Motion = Motion { curve: Bezier::new(0.0, 0.0, 0.2, 1.0), open_ms: 300.0, close_ms: 217.0 };
    /// Popups e jump lists: mola leve, 200 ms e 150 ms.
    pub const FLYOUT: Motion = Motion { curve: Bezier::new(0.13, 1.02, 0.48, 1.0), open_ms: 200.0, close_ms: 150.0 };
    /// Abrir/fechar apps (conectado ao ícone): 400 ms e 250 ms.
    pub const APP_LAUNCH: Motion = Motion { curve: Bezier::new(0.7, 0.0, 0.3, 1.0), open_ms: 400.0, close_ms: 250.0 };
    /// Duração do arraste solto no meio do caminho (por gesto): 367 ms.
    pub const GESTURE_MS: f32 = 367.0;
    /// Atraso entre linhas/itens que entram em cascata (staggering): 16 a 32 ms.
    pub const STAGGER_MS: f32 = 24.0;
}

/// Animação por tempo (curva de Bézier) em andamento.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    pub from: f32,
    pub to: f32,
    pub t: f32,
    pub dur: f32,
    pub curve: Bezier,
}

/// Mola amortecida: usada para páginas, janelas, painéis e arrastes. Também pode rodar uma animação por
/// tempo com curva de Bézier (`animate_to`), que termina exatamente no alvo na duração pedida.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub target: f32,
    pub k: f32,
    pub d: f32,
    pub tw: Option<Tween>,
}

impl Spring {
    pub fn new(x: f32, k: f32, d: f32) -> Spring {
        Spring { x, v: 0.0, target: x, k, d, tw: None }
    }
    /// Suave, sem quase nenhum overshoot.
    pub fn soft(x: f32) -> Spring {
        Spring::new(x, 190.0, 27.0)
    }
    /// Um pouco elástica.
    pub fn bouncy(x: f32) -> Spring {
        Spring::new(x, 240.0, 19.0)
    }
    pub fn snap(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
        self.target = x;
        self.tw = None;
    }
    /// Anima até `to` em `ms` milissegundos com a curva dada (substitui a mola enquanto durar).
    pub fn animate_to(&mut self, to: f32, ms: f32, curve: Bezier) {
        self.target = to;
        self.v = 0.0;
        if ms <= 1.0 || (self.x - to).abs() < 1e-4 {
            self.x = to;
            self.tw = None;
            return;
        }
        self.tw = Some(Tween { from: self.x, to, t: 0.0, dur: ms / 1000.0, curve });
    }
    /// Abre/fecha com um movimento Fluent: `to > x` usa a duração de abertura, senão a de fechamento.
    /// A duração é proporcional à distância que falta (de 45% a 100% do tempo total).
    pub fn animate_motion(&mut self, to: f32, m: Motion) {
        let base = if to >= self.x { m.open_ms } else { m.close_ms };
        let frac = (to - self.x).abs().clamp(0.0, 1.0);
        self.animate_to(to, base * (0.45 + 0.55 * frac), m.curve);
    }
    pub fn settled(&self) -> bool {
        self.tw.is_none() && (self.x - self.target).abs() < 0.0005 && self.v.abs() < 0.01
    }
    /// Retorna true enquanto ainda está se movendo.
    pub fn update(&mut self, dt: f32) -> bool {
        if let Some(mut tw) = self.tw {
            // alguém mudou o alvo à mão: a mola assume
            if (tw.to - self.target).abs() > 1e-6 {
                self.tw = None;
            } else {
                tw.t += dt.min(0.1);
                let p = (tw.t / tw.dur).min(1.0);
                let nx = tw.from + (tw.to - tw.from) * tw.curve.at(p);
                self.v = if dt > 1e-5 { (nx - self.x) / dt } else { self.v };
                self.x = nx;
                if p >= 1.0 {
                    self.x = tw.to;
                    self.v = 0.0;
                    self.tw = None;
                } else {
                    self.tw = Some(tw);
                }
                return true;
            }
        }
        if self.settled() {
            self.x = self.target;
            self.v = 0.0;
            return false;
        }
        // Runge-Kutta de 4ª ordem com passo adaptativo: o passo máximo acompanha a rigidez (ω = √k), então a mola
        // continua estável e sem ganhar/perder energia mesmo com k alto ou com quadros longos (dt grande).
        let dt = dt.min(1.0 / 20.0);
        let omega = self.k.max(0.0).sqrt();
        let hmax = if omega > 0.0 { (1.0 / 240.0f32).min(0.35 / omega) } else { 1.0 / 240.0 };
        let n = ((dt / hmax).ceil() as usize).clamp(1, 96);
        let h = dt / n as f32;
        let (k, d, target) = (self.k, self.d, self.target);
        let acc = move |x: f32, v: f32| k * (target - x) - d * v;
        for _ in 0..n {
            let (x, v) = (self.x, self.v);
            let (k1x, k1v) = (v, acc(x, v));
            let (k2x, k2v) = (v + 0.5 * h * k1v, acc(x + 0.5 * h * k1x, v + 0.5 * h * k1v));
            let (k3x, k3v) = (v + 0.5 * h * k2v, acc(x + 0.5 * h * k2x, v + 0.5 * h * k2v));
            let (k4x, k4v) = (v + h * k3v, acc(x + h * k3x, v + h * k3v));
            self.x += h / 6.0 * (k1x + 2.0 * k2x + 2.0 * k3x + k4x);
            self.v += h / 6.0 * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_extremos_e_forma() {
        for m in [fluent::START_FLYOUT, fluent::ACTION_CENTER, fluent::FLYOUT, fluent::APP_LAUNCH] {
            assert!((m.curve.at(0.0)).abs() < 1e-6 && (m.curve.at(1.0) - 1.0).abs() < 1e-6);
        }
        // Fast-Out Slow-In: anda muito no começo (0.1, 0.9, 0.2, 1.0)
        let c = fluent::START_FLYOUT.curve;
        assert!(c.at(0.2) > 0.6, "{}", c.at(0.2));
        assert!(c.at(0.5) > 0.9, "{}", c.at(0.5));
        // desaceleração (0,0,0.2,1): também rápida no começo, sem passar de 1
        let d = fluent::ACTION_CENTER.curve;
        assert!(d.at(0.3) > 0.4 && d.at(0.3) > d.at(0.2) && d.at(0.9) > 0.95 && d.at(0.9) <= 1.0, "{} {}", d.at(0.3), d.at(0.9));
        // entrada padrão (0.7,0,0.3,1): devagar no começo, rápida no meio
        let e = fluent::APP_LAUNCH.curve;
        assert!(e.at(0.2) < 0.15 && e.at(0.5) > 0.4 && e.at(0.5) < 0.6, "{} {}", e.at(0.2), e.at(0.5));
        // mola leve passa um pouquinho de 1 e volta
        let f = fluent::FLYOUT.curve;
        assert!((0..=100).any(|i| f.at(i as f32 / 100.0) > 1.0), "tem leve overshoot");
        // monótona para as curvas sem overshoot
        for b in [c, d, e] {
            let mut prev = 0.0;
            for i in 0..=200 {
                let v = b.at(i as f32 / 200.0);
                assert!(v + 1e-4 >= prev, "monótona");
                prev = v;
            }
        }
        // curva linear (1/3,1/3,2/3,2/3) ≈ identidade
        let lin = Bezier::new(1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
        assert!((lin.at(0.37) - 0.37).abs() < 0.002);
    }

    #[test]
    fn animacao_por_tempo_termina_exatamente_na_duracao() {
        let mut s = Spring::soft(0.0);
        s.animate_to(1.0, 333.0, fluent::START_FLYOUT.curve);
        assert!(!s.settled());
        let mut t = 0.0f32;
        let mut mid = None;
        while s.update(1.0 / 120.0) {
            t += 1.0 / 120.0;
            if mid.is_none() && t >= 0.1 {
                mid = Some(s.x);
            }
            assert!(t < 0.5);
        }
        assert!((t - 0.333).abs() < 0.02, "terminou em {t}");
        assert_eq!(s.x, 1.0);
        assert!(s.settled());
        assert!(mid.unwrap() > 0.5, "aos 100 ms já passou da metade");
    }

    #[test]
    fn snap_e_mudanca_de_alvo_cancelam_a_animacao() {
        let mut s = Spring::soft(0.0);
        s.animate_to(1.0, 400.0, fluent::APP_LAUNCH.curve);
        s.update(0.05);
        s.snap(0.3);
        assert!(s.settled() && s.x == 0.3);
        s.animate_to(1.0, 400.0, fluent::APP_LAUNCH.curve);
        s.target = 0.0; // quem escreve o alvo direto devolve o controle à mola
        for _ in 0..600 {
            s.update(1.0 / 120.0);
        }
        assert!(s.x.abs() < 0.01, "a mola levou a 0: {}", s.x);
    }

    #[test]
    fn duracao_proporcional_a_distancia() {
        let mut a = Spring::soft(0.0);
        a.animate_motion(1.0, fluent::START_FLYOUT);
        let full = a.tw.unwrap().dur;
        let mut b = Spring::soft(0.8);
        b.animate_motion(1.0, fluent::START_FLYOUT);
        assert!(b.tw.unwrap().dur < full * 0.7, "perto do alvo dura menos");
        assert!((full - 0.333).abs() < 1e-3);
        let mut c = Spring::soft(1.0);
        c.animate_motion(0.0, fluent::START_FLYOUT);
        assert!((c.tw.unwrap().dur - 0.200).abs() < 1e-3, "fechar: 200 ms");
    }
}

#[cfg(test)]
mod dt_zero_tests {
    use super::*;

    #[test]
    fn dt_zero_nao_gera_pico_de_velocidade() {
        let mut sp = Spring::new(0.0, 200.0, 20.0);
        sp.animate_to(1.0, 400.0, Bezier::new(0.1, 0.9, 0.2, 1.0));
        for _ in 0..5 {
            sp.update(1.0 / 60.0);
        }
        let v = sp.v;
        sp.update(0.0);
        assert!(sp.v.is_finite() && (sp.v - v).abs() < 1e-3 * v.abs().max(1.0), "velocidade preservada: {v} -> {}", sp.v);
    }
}

#[cfg(test)]
mod rk4_tests {
    use super::*;

    #[test]
    fn mola_rigida_e_quadros_longos_continuam_estaveis() {
        // k alto (ω = 200 rad/s) com quadros de 50 ms: o Euler explícito com 4 passos explodia
        let mut sp = Spring::new(0.0, 40_000.0, 400.0);
        sp.target = 1.0;
        for _ in 0..60 {
            sp.update(0.05);
            assert!(sp.x.is_finite() && sp.x.abs() < 2.0, "estável: x = {}", sp.x);
        }
        assert!((sp.x - 1.0).abs() < 1e-3, "chegou ao alvo: {}", sp.x);
    }

    #[test]
    fn sem_amortecimento_a_energia_se_conserva() {
        let mut sp = Spring::new(1.0, 100.0, 0.0);
        sp.target = 0.0;
        // 10 s a 60 quadros/s; energia = ½v² + ½k x²
        let e0 = 0.5 * 100.0;
        for _ in 0..600 {
            sp.update(1.0 / 60.0);
        }
        let e = 0.5 * sp.v * sp.v + 0.5 * 100.0 * sp.x * sp.x;
        assert!((e - e0).abs() / e0 < 0.01, "energia: {e} vs {e0}");
    }

    #[test]
    fn mesmo_resultado_com_quadros_curtos_ou_longos() {
        let run = |dt: f32| {
            let mut sp = Spring::new(0.0, 170.0, 26.0);
            sp.target = 1.0;
            let mut t = 0.0;
            while t < 0.5 {
                sp.update(dt);
                t += dt;
            }
            sp.x
        };
        let (a, b) = (run(1.0 / 240.0), run(1.0 / 30.0));
        assert!((a - b).abs() < 0.005, "independe do tamanho do quadro: {a} vs {b}");
    }
}
