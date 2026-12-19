//! C27.5: o som na interface: **som envolvente** (liga/desliga) e o **volume acima de 100 %**, que só é liberado depois
//! de um aviso sobre a audição. O som em si é feito no `audio-svc` (`hdacore::realce`); aqui ficam a escolha, o aviso,
//! a barra (que passa a ir até 200 %) e os botões do painel de ajustes rápidos.
//!
//! Regras:
//! * a barra normal vai a 100 %. Para ir além é preciso ligar "Até 200 %" e confirmar o aviso;
//! * cada vez que o volume passa de 100 % aparece um aviso na tela, e ele fica nas notificações;
//! * o aparelho nunca liga acima de 100 % (`prefs`): a escolha fica guardada, o volume volta a 100 %.
use super::*;

/// Até onde a barra vai com o reforço liberado (o mesmo `hdacore::mix::BAR_MAX`).
pub const VOL_BOOST_MAX: f32 = 2.0;
pub(super) const ALERTA: Color = rgb(0xff, 0x7a, 0x50);
pub(super) const AVISO_TXT: &str = "Volume acima de 100%: pode causar problemas na audição";

#[derive(Default)]
pub(super) struct SomUi {
    pub envolvente: bool,
    pub boost: bool,
    /// O aviso "pode causar problemas na audição" está aberto, esperando a resposta.
    pub warn: bool,
    /// Botões do aviso (0 = cancelar, 1 = liberar) e o cartão; os dois botões do painel (0 envolvente, 1 até 200 %).
    pub warn_hits: [Rect; 2],
    pub warn_card: Rect,
    pub chips: [Rect; 2],
}

impl Shell {
    pub fn envolvente(&self) -> bool { self.som_ui.envolvente }
    pub fn set_envolvente(&mut self, on: bool) { if on != self.som_ui.envolvente { self.som_ui.envolvente = on; self.dirty = true; } }
    /// O volume pode passar de 100 %.
    pub fn volume_boost(&self) -> bool { self.som_ui.boost }
    /// Libera ou recolhe o reforço, sem perguntar (as preferências gravadas; quem pergunta é [`Shell::ask_volume_boost`]).
    pub fn set_volume_boost(&mut self, on: bool) {
        self.som_ui.boost = on;
        self.som_ui.warn = false;
        if !on && self.volume > 1.0 { self.volume = 1.0; }
        self.dirty = true;
    }
    pub fn volume_max(&self) -> f32 { if self.som_ui.boost { VOL_BOOST_MAX } else { 1.0 } }
    /// Quanto da barra está cheia (0..1), qualquer que seja o máximo.
    pub(super) fn vol_frac(&self) -> f32 { (self.volume / self.volume_max()).clamp(0.0, 1.0) }
    /// Barra de volume arrastada até `frac` (0..1). Com o reforço, 100 % (o meio) prende um pouco: não se passa sem querer.
    pub(super) fn set_vol_frac(&mut self, frac: f32) {
        let v = frac.clamp(0.0, 1.0) * self.volume_max();
        self.set_volume(if self.som_ui.boost && (v - 1.0).abs() < 0.05 { 1.0 } else { v });
        self.volume_tick(self.volume);
    }
    /// O volume acabou de passar de 100 %.
    pub(super) fn vol_crossed(&mut self) {
        self.say(AVISO_TXT.into());
        // uma notificação só, sempre a mais nova (não uma por arrasto)
        self.notices.retain(|n| n.title != "Volume alto");
        self.push_notice("Volume alto", "Ouvir por muito tempo acima de 100% pode causar problemas na audição. Com fones, abaixe.");
    }
    pub(super) fn toggle_envolvente(&mut self) {
        let on = !self.som_ui.envolvente;
        self.set_envolvente(on);
        self.sound(if on { Sound::ToggleOn } else { Sound::ToggleOff });
        self.say(if on { "Som envolvente ligado: fala mais alta, graves e som mais aberto".into() } else { "Som envolvente desligado".into() });
    }
    /// Liga (com o aviso antes) ou desliga o volume acima de 100 %.
    pub fn ask_volume_boost(&mut self) {
        if self.som_ui.boost { self.set_volume_boost(false); self.sound(Sound::ToggleOff); self.say("Volume limitado a 100%".into()); }
        else { self.som_ui.warn = true; self.sound(Sound::Notify); self.dirty = true; }
    }
    pub fn volume_warning_open(&self) -> bool { self.som_ui.warn }
    pub(super) fn vol_warn_answer(&mut self, yes: bool) {
        if !self.som_ui.warn { return; }
        self.som_ui.warn = false;
        self.dirty = true;
        if yes { self.set_volume_boost(true); self.sound(Sound::ToggleOn); self.say("Liberado: a barra de volume agora vai até 200%".into()); }
        else { self.sound(Sound::Click); }
    }
    pub(super) fn vol_warn_tap(&mut self, x: f32, y: f32) {
        if self.som_ui.warn_hits[1].contains(x, y) { self.vol_warn_answer(true); }
        else if self.som_ui.warn_hits[0].contains(x, y) || !self.som_ui.warn_card.contains(x, y) { self.vol_warn_answer(false); }
    }
    /// Toque num dos dois botões de som do painel de ajustes rápidos.
    pub(super) fn som_chip_tap(&mut self, x: f32, y: f32) -> bool {
        match self.som_ui.chips.iter().position(|r| r.w > 0.0 && r.inset(-4.0 * self.u).contains(x, y)) {
            Some(0) => self.toggle_envolvente(),
            Some(_) => self.ask_volume_boost(),
            None => return false,
        }
        true
    }

    /// Os dois botões, à direita do texto "Volume N%" (`right` = borda direita, `cy` = meio da linha).
    pub(super) fn draw_som_chips(&mut self, right: f32, cy: f32) {
        let u = self.u;
        let h = 30.0 * u;
        let (w0, w1, gap) = (126.0 * u, 84.0 * u, 8.0 * u);
        let b = Rect::new(right - w1, cy - h * 0.5, w1, h);
        let a = Rect::new(b.x - gap - w0, b.y, w0, h);
        self.som_ui.chips = [a, b];
        for (r, t, on, col) in [(a, "Som envolvente", self.som_ui.envolvente, ACCENT), (b, "Até 200%", self.som_ui.boost, ALERTA)] {
            self.cv.rrect(r, h * 0.5, Paint::Solid(if on { col } else { rgb(0x2a, 0x2a, 0x32) }), 1.0);
            if !on { self.cv.rrect_stroke(r, h * 0.5, 1.0, argb(50, 255, 255, 255)); }
            self.cv.text(&mut self.fonts, Weight::Semi, 12.0 * u, t, r.cx(), r.cy() - 8.5 * u, Align::Center, if on { WHITE } else { rgb(0xb4, 0xb4, 0xbe) });
        }
    }

    /// A marca de 100 % e a parte de cima (laranja) da barra, quando ela vai até 200 %.
    pub(super) fn draw_vol_mark(&mut self, bar: Rect) {
        if !self.som_ui.boost { return; }
        let u = self.u;
        let mid = bar.x + bar.w / VOL_BOOST_MAX;
        let end = bar.x + bar.w * self.vol_frac();
        if end > mid { self.cv.rrect(Rect::new(mid, bar.y, end - mid, bar.h), bar.h * 0.5, Paint::Solid(ALERTA), 1.0); }
        self.cv.rrect(Rect::new(mid - 1.0 * u, bar.y - 4.0 * u, 2.0 * u, bar.h + 8.0 * u), 1.0 * u, Paint::Solid(argb(200, 255, 255, 255)), 1.0);
    }

    pub(super) fn draw_vol_warn(&mut self) {
        if !self.som_ui.warn { return; }
        let u = self.u;
        let (w, h) = (self.w as f32, self.h as f32);
        self.cv.darken(Rect::new(0.0, 0.0, w, h), 0.62);
        let cw = (430.0 * u).min(w - 32.0 * u);
        let body = "Acima de 100% o alto-falante e, principalmente, os fones ficam muito altos. Ouvir assim por muito tempo pode causar problemas na audição, até perda permanente.";
        let tip = "Aumente aos poucos e faça pausas. Ao ligar o aparelho, o volume volta a 100%.";
        let lines = |s: &mut Shell, t: &str| -> Vec<String> { wrap_words(&mut s.fonts, t, 14.5 * u, cw - 48.0 * u) };
        let (l1, l2) = (lines(self, body), lines(self, tip));
        let lh = 21.0 * u;
        let ch = 96.0 * u + (l1.len() + l2.len()) as f32 * lh + 12.0 * u + 74.0 * u;
        let r = Rect::new((w - cw) * 0.5, (h - ch) * 0.5, cw, ch);
        self.som_ui.warn_card = r;
        let cv = &mut self.cv;
        cv.shadow(r, 24.0 * u, 20.0 * u, 6.0 * u, argb(210, 0, 0, 0));
        cv.rrect(r, 24.0 * u, Paint::Solid(rgb(0x1e, 0x1e, 0x26)), 1.0);
        cv.rrect_stroke(r, 24.0 * u, 1.0, argb(60, 255, 255, 255));
        // triângulo de atenção
        let (tx, ty) = (r.x + 42.0 * u, r.y + 44.0 * u);
        cv.tri((tx, ty - 17.0 * u), (tx - 19.0 * u, ty + 15.0 * u), (tx + 19.0 * u, ty + 15.0 * u), ALERTA);
        cv.rrect(Rect::new(tx - 1.8 * u, ty - 6.0 * u, 3.6 * u, 11.0 * u), 1.6 * u, Paint::Solid(rgb(0x1e, 0x1e, 0x26)), 1.0);
        cv.circle(tx, ty + 9.5 * u, 2.2 * u, Paint::Solid(rgb(0x1e, 0x1e, 0x26)), 1.0);
        cv.text(&mut self.fonts, Weight::Semi, 18.0 * u, "Cuidado com a audição", r.x + 74.0 * u, r.y + 32.0 * u, Align::Left, TEXT);
        let mut y = r.y + 84.0 * u;
        for (ls, col) in [(&l1, TEXT), (&l2, DIM)] {
            for l in ls { cv.text(&mut self.fonts, Weight::Regular, 14.5 * u, l, r.x + 24.0 * u, y, Align::Left, col); y += lh; }
            y += 12.0 * u;
        }
        let bw = (cw - 60.0 * u) * 0.5;
        let by = r.y + ch - 64.0 * u;
        let no = Rect::new(r.x + 24.0 * u, by, bw, 46.0 * u);
        let yes = Rect::new(no.x + bw + 12.0 * u, by, bw, 46.0 * u);
        for (b, t, bg, fg) in [(no, "Cancelar", rgb(0x2a, 0x2a, 0x34), TEXT), (yes, "Entendi, liberar", ALERTA, WHITE)] {
            cv.rrect(b, 14.0 * u, Paint::Solid(bg), 1.0);
            cv.text(&mut self.fonts, Weight::Semi, 15.0 * u, t, b.cx(), b.cy() - 10.0 * u, Align::Center, fg);
        }
        self.som_ui.warn_hits = [no, yes];
    }
}

/// Quebra `t` em linhas de até `max` pixels, por palavras.
fn wrap_words(fonts: &mut Fonts, t: &str, px: f32, max: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in t.split(' ') {
        let cand = if cur.is_empty() { String::from(w) } else { format!("{cur} {w}") };
        if !cur.is_empty() && fonts.width(Weight::Regular, px, &cand) > max { out.push(core::mem::replace(&mut cur, String::from(w))); } else { cur = cand; }
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> Shell { let mut s = Shell::new(1800, 1200); s.key(Key::Enter); for _ in 0..200 { s.update(1.0 / 60.0); } s.open_qs(); for _ in 0..120 { s.update(1.0 / 60.0); } s.render(); s }
    fn tap(s: &mut Shell, r: Rect) { s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); s.render(); }

    #[test]
    fn c275_passar_de_100_pede_confirmacao_e_avisa_sobre_a_audicao() {
        let mut s = shell();
        s.set_volume(1.5);
        assert_eq!(s.volume(), 1.0, "sem liberar, 100% é o teto");
        { let r = s.som_ui.chips[1]; tap(&mut s, r); }
        assert!(s.volume_warning_open() && !s.volume_boost(), "o primeiro toque só mostra o aviso");
        // tocar no fundo não passa para o painel de baixo e cancela
        s.pointer_down(5.0, 900.0); s.pointer_up(5.0, 900.0); s.render();
        assert!(!s.volume_warning_open() && !s.volume_boost() && s.qs_is_open());
        { let r = s.som_ui.chips[1]; tap(&mut s, r); }
        { let r = s.som_ui.warn_hits[1]; tap(&mut s, r); }
        assert!(s.volume_boost() && !s.volume_warning_open());
        // a barra agora vai até 200% e, ao passar de 100%, avisa
        let sl = s.qs.hits.volume.unwrap();
        s.pointer_down(sl.x + sl.w * 0.25, sl.cy()); s.pointer_up(sl.x + sl.w * 0.25, sl.cy());
        assert!((s.volume() - 0.5).abs() < 0.02, "{}", s.volume());
        assert!(s.notices().is_empty());
        s.pointer_down(sl.x + sl.w * 0.25, sl.cy());
        s.pointer_move(sl.x + sl.w * 0.51, sl.cy());
        assert_eq!(s.volume(), 1.0, "100% prende um pouco");
        s.pointer_move(sl.x + sl.w * 0.9, sl.cy());
        s.pointer_up(sl.x + sl.w * 0.9, sl.cy());
        assert!((s.volume() - 1.8).abs() < 0.02, "{}", s.volume());
        assert_eq!(s.toast_text(), Some(AVISO_TXT));
        assert_eq!(s.notices().iter().filter(|n| n.title == "Volume alto").count(), 1);
        s.set_volume(0.5); s.set_volume(1.4);
        assert_eq!(s.notices().iter().filter(|n| n.title == "Volume alto").count(), 1, "não acumula");
        s.render();
        // desligar volta a 100%
        { let r = s.som_ui.chips[1]; tap(&mut s, r); }
        assert!(!s.volume_boost() && s.volume() == 1.0);
    }

    #[test]
    fn c275_envolvente_liga_no_painel_e_em_ajustes_e_as_teclas_respondem_ao_aviso() {
        let mut s = shell();
        assert!(!s.envolvente());
        { let r = s.som_ui.chips[0]; tap(&mut s, r); }
        assert!(s.envolvente());
        s.ask_volume_boost();
        s.key(Key::Escape);
        assert!(!s.volume_warning_open() && !s.volume_boost(), "Esc cancela");
        s.ask_volume_boost();
        s.key(Key::Enter);
        assert!(!s.volume_boost(), "Enter sozinho não libera");
        // botões de volume: com o reforço, passam de 100%
        s.set_volume_boost(true);
        s.set_volume(1.0);
        s.hw_button(1);
        assert!(s.volume() > 1.05);
        s.set_volume_boost(false);
        s.hw_button(1);
        assert_eq!(s.volume(), 1.0);
        assert!(s.toast_text().is_some_and(|t| t.contains("200%")), "no máximo, o botão diz onde liberar mais");
    }
}
