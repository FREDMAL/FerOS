//! C28: **tela cheia do player de vídeo** — a animação de abrir e fechar.
//!
//! Interpolação no tempo (`progress` de 0,0 a 1,0, andando `speed` por segundo no `tick(dt)` de cada quadro) com uma curva
//! de saída suave (`ease_out_cubic`, a aproximação barata de `cubic-bezier(0.22, 1.0, 0.36, 1.0)`), e as barras (título
//! em cima, controles embaixo) recolhendo um pouco antes do fim da expansão. Tudo em `f32`, sem `std`: o retângulo e os
//! deslocamentos alimentam direto o recorte e o desenho do quadro (o plano de vídeo segue o retângulo, sem API de janela).
use crate::gfx::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FullscreenAnim {
    /// 0,0 = na janela, 1,0 = tela cheia.
    pub progress: f32,
    /// 0,0 ou 1,0.
    pub target: f32,
    /// Fração por segundo: 2,4 leva ~0,4 s.
    pub speed: f32,
    /// 0,0 = visível, -1,0 = escondida em cima.
    pub top_bar_offset: f32,
    /// 0,0 = visível, +1,0 = escondida embaixo.
    pub bot_bar_offset: f32,
}

impl Default for FullscreenAnim {
    fn default() -> Self { FullscreenAnim { progress: 0.0, target: 0.0, speed: SPEED, top_bar_offset: 0.0, bot_bar_offset: 0.0 } }
}

/// ~0,42 s de uma ponta à outra.
pub const SPEED: f32 = 2.4;

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }

#[inline]
fn abs(x: f32) -> f32 { if x < 0.0 { -x } else { x } }

impl FullscreenAnim {
    pub fn tick(&mut self, dt: f32) {
        if abs(self.progress - self.target) > 0.0001 {
            let dir = if self.target > self.progress { 1.0 } else { -1.0 };
            let p = self.progress + dir * self.speed * dt;
            // não passa do alvo (um quadro longo não faz o progresso ir e voltar)
            self.progress = if dir > 0.0 { p.min(self.target) } else { p.max(self.target) }.clamp(0.0, 1.0);
        } else {
            self.progress = self.target;
        }
        let e = ease_out_cubic(self.progress);
        // as barras recolhem um pouco antes do fim da expansão
        let bar_t = (e * 1.35).clamp(0.0, 1.0);
        self.top_bar_offset = lerp(0.0, -1.0, bar_t);
        self.bot_bar_offset = lerp(0.0, 1.0, bar_t);
    }
    /// Ainda andando (pede quadros).
    pub fn moving(&self) -> bool { abs(self.progress - self.target) > 0.0001 }
    /// Parada em tela cheia.
    pub fn full(&self) -> bool { self.target >= 1.0 && !self.moving() }
    /// Alguma parte da tela cheia aparece (entrando, inteira ou saindo).
    pub fn on(&self) -> bool { self.progress > 0.0 || self.target > 0.0 }
    pub fn set(&mut self, on: bool) { self.target = if on { 1.0 } else { 0.0 }; }
    /// Volta para a janela sem animar (o player fechou, outro app veio para a frente).
    pub fn reset(&mut self) { *self = FullscreenAnim::default(); }
}

/// Retângulo do vídeo: da área na janela (`win`) até a tela inteira.
pub fn video_rect(win: Rect, screen_w: f32, screen_h: f32, anim: &FullscreenAnim) -> Rect {
    let e = ease_out_cubic(anim.progress);
    Rect { x: lerp(win.x, 0.0, e), y: lerp(win.y, 0.0, e), w: lerp(win.w, screen_w, e), h: lerp(win.h, screen_h, e) }
}

/// Canto arredondado (em pontos; multiplicar pela escala da tela): 16 na janela, 0 na tela cheia.
pub fn corner_radius(anim: &FullscreenAnim) -> f32 {
    let e = ease_out_cubic(anim.progress);
    lerp(16.0, 0.0, e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abre_em_quatro_decimos_e_fecha_de_volta() {
        let mut a = FullscreenAnim::default();
        a.set(true);
        let mut t = 0.0;
        while a.moving() { a.tick(1.0 / 60.0); t += 1.0 / 60.0; assert!(t < 1.0); }
        assert!((0.38..0.46).contains(&t), "{t}");
        assert!(a.full() && a.top_bar_offset == -1.0 && a.bot_bar_offset == 1.0);
        let win = Rect { x: 0.0, y: 118.0, w: 1800.0, h: 900.0 };
        let r = video_rect(win, 1800.0, 1200.0, &a);
        assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 1800.0, 1200.0));
        assert_eq!(corner_radius(&a), 0.0);
        a.set(false);
        while a.moving() { a.tick(1.0 / 60.0); }
        assert_eq!(a.progress, 0.0);
        assert_eq!(video_rect(win, 1800.0, 1200.0, &a).y, 118.0);
        assert_eq!(corner_radius(&a), 16.0);
        assert!(!a.on());
    }

    #[test]
    fn curva_suave_e_barras_somem_antes_do_fim() {
        // a curva sai rápido e chega devagar, sem passar do fim
        let mut prev = 0.0;
        let mut prev_d = 1.0;
        for i in 1..=100 {
            let e = ease_out_cubic(i as f32 / 100.0);
            assert!(e >= prev && e <= 1.0);
            assert!(e - prev <= prev_d + 1e-6, "desacelera");
            prev_d = e - prev;
            prev = e;
        }
        let mut a = FullscreenAnim::default();
        a.set(true);
        // a ~60% do tempo, as barras já sumiram e o vídeo ainda cresce
        for _ in 0..15 { a.tick(1.0 / 60.0); }
        assert!(a.top_bar_offset == -1.0 && a.moving(), "{a:?}");
        // um quadro longo não passa do alvo
        let mut b = FullscreenAnim::default();
        b.set(true);
        b.tick(2.0);
        assert_eq!(b.progress, 1.0);
    }
}
