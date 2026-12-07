//! Teclado na tela (parte de baixo), aberto pelo ícone de teclado na barra da janela, ao lado do X.
//! Usa as mesmas fileiras do teclado da senha do Wi-Fi. Cada tecla vira um evento `Key` normal (o mesmo do teclado físico),
//! então funciona em qualquer app que já aceita digitação: endereço do navegador, busca, janela de senha etc.
use super::wifi::{char_keys, key_face, K};
use super::*;

#[derive(Clone, Debug, Default)]
pub(super) struct Osk { pub open: bool, pub shift: bool, pub sym: bool, /// Ultima tecla tocada (realce) e quando.
    pub lit: Option<(K, f32)>,
    /// Animação: quando abriu/fechou pela última vez e onde estava (0 = recolhido na barra, 1 = aberto) naquele instante.
    pub t0: f32, pub from: f32, pub from_op: f32,
    /// Janela (id) em que o teclado foi aberto: trocar de janela, abrir outra ou minimizar o esconde.
    pub owner: Option<u32> }

/// Mesma animação do protótipo (`demonstra_o_de_teclado_emergindo_da_barra_inferior.html`):
/// `transform 0.44s cubic-bezier(0.22, 1, 0.36, 1)`, `opacity 0.24s ease-out` e as fileiras subindo 14 px em
/// `0.38s` (mesma curva) com `opacity 0.3s ease`, escalonadas em 0,04 s + 0,02 s por fileira ao abrir.
const CURVE: crate::anim::Bezier = crate::anim::Bezier::new(0.22, 1.0, 0.36, 1.0);
const EASE_OUT: crate::anim::Bezier = crate::anim::Bezier::new(0.0, 0.0, 0.58, 1.0);
const EASE: crate::anim::Bezier = crate::anim::Bezier::new(0.25, 0.1, 0.25, 1.0);
const T_MOVE: f32 = 0.44;
const T_FADE: f32 = 0.24;
const T_ROW: f32 = 0.38;
const T_ROW_FADE: f32 = 0.30;
/// Fim da animação mais longa (última fileira: atraso 0,12 s + 0,38 s).
const T_ALL: f32 = 0.12 + T_ROW;

pub(super) struct OskGeo { pub panel: Rect, pub keys: Vec<(Rect, K)>, /// Fileira (0..5) de cada tecla, na ordem de `keys`.
    pub rows: Vec<u8> }

/// Teclado flutuante: cantos arredondados nos 4 lados, quase encostando nas laterais (24 u de cada lado, no máximo 960 u
/// de largura) e logo acima da faixa da arrinha (os 34 u de baixo continuam sendo o gesto de minimizar).
pub(super) fn geo(w: f32, h: f32, u: f32, o: &Osk) -> OskGeo {
    let gap = 8.0 * u;
    let (pad_x, pad_y) = (24.0 * u, 12.0 * u);
    let kh = (44.0 * u).min((h * 0.42 - 2.0 * pad_y) / 5.0 - gap);
    let pw = (w - 48.0 * u).min(960.0 * u);
    let ph = 5.0 * kh + 4.0 * gap + 2.0 * pad_y;
    let bottom = h - 34.0 * u - 8.0 * u;
    let panel = Rect::new((w - pw) * 0.5, bottom - ph, pw, ph);
    let (x0, top, width) = (panel.x + pad_x, panel.y + pad_y, pw - 2.0 * pad_x);
    let mut keys = char_keys(x0, top, width, kh, gap, o.shift, o.sym);
    // fileira 5: Maiúsc, ?123, espaço, Apagar, Enter, Ocultar
    let y5 = top + 4.0 * (kh + gap);
    let unit = (width - 5.0 * gap) / 9.0; // espaço = 4 unidades, as outras 1
    let mut x = x0;
    for (k, n) in [(K::Shift, 1.0), (K::Sym, 1.0), (K::Space, 4.0), (K::Back, 1.0), (K::Enter, 1.0), (K::Hide, 1.0)] {
        let wk = unit * n;
        keys.push((Rect::new(x, y5, wk, kh), k));
        x += wk + gap;
    }
    let rows = keys.iter().map(|(r, _)| (((r.y - top) / (kh + gap)) + 0.5).clamp(0.0, 4.0) as u8).collect();
    OskGeo { panel, keys, rows }
}

/// Estado da animação no instante `now`: (avanço do painel 0..1, opacidade 0..1, avanço e opacidade de cada fileira).
pub(super) struct Anim { pub e: f32, pub op: f32, pub rows: [(f32, f32); 5] }
pub(super) fn anim(o: &Osk, now: f32) -> Anim {
    let t = (now - o.t0).max(0.0);
    let to = if o.open { 1.0 } else { 0.0 };
    let e = o.from + (to - o.from) * CURVE.at(t / T_MOVE);
    let op = o.from_op + (to - o.from_op) * EASE_OUT.at(t / T_FADE);
    let mut rows = [(0.0, 0.0); 5];
    for (i, r) in rows.iter_mut().enumerate() {
        // como no CSS: o atraso escalonado só vale ao abrir; ao fechar as fileiras descem juntas
        let d = if o.open { 0.04 + 0.02 * i as f32 } else { 0.0 };
        let tt = t - d;
        *r = (o.from + (to - o.from) * CURVE.at(tt / T_ROW), o.from + (to - o.from) * EASE.at(tt / T_ROW_FADE));
    }
    Anim { e, op, rows }
}
pub(super) fn animating(o: &Osk, now: f32) -> bool {
    let to = if o.open { 1.0 } else { 0.0 };
    now - o.t0 < T_ALL && (o.from != to || o.from_op != to)
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, w: f32, h: f32, u: f32, o: &Osk, now: f32) {
    let g = geo(w, h, u, o);
    let a = anim(o, now);
    if a.op <= 0.004 { return; }
    // transform-origin: bottom center; translateY(calc((1 - e) * (100% + 22px))) scaleY(0.08 → 1) scaleX(0.18 → 1)
    let f = g.panel;
    let (ox, oy) = (f.cx(), f.y + f.h);
    let (sx, sy) = (0.18 + 0.82 * a.e, 0.08 + 0.92 * a.e);
    let ty = (1.0 - a.e) * (f.h + 22.0 * u);
    let map = |r: Rect, dy: f32| Rect::new(ox + (r.x - ox) * sx, oy + (r.y + dy - oy) * sy + ty, r.w * sx, r.h * sy);
    let sc = sx.min(sy);
    // o teclado sai de trás da faixa de baixo (no protótipo a barra de gestos fica por cima dele)
    let clip = cv.get_clip();
    cv.clip_intersect(Rect::new(0.0, 0.0, w, h - 34.0 * u));
    let p = map(f, 0.0);
    let rad = 20.0 * u * sc;
    cv.shadow(p, rad, 36.0 * u * sc, 14.0 * u * sc, fade(argb(140, 0, 0, 0), a.op));
    cv.rrect(p, rad, Paint::Solid(argb(245, 0x16, 0x19, 0x1f)), a.op);
    cv.rrect_stroke(p, rad, 1.0 * u, fade(argb(41, 255, 255, 255), a.op));
    if p.w > 2.0 * rad { cv.line(p.x + rad, p.y + 1.0 * u, p.x + p.w - rad, p.y + 1.0 * u, 1.0 * u, fade(argb(31, 255, 255, 255), a.op)); }
    for ((r, k), row) in g.keys.iter().zip(&g.rows) {
        let (rp, rop) = a.rows[*row as usize];
        let alpha = (a.op * rop).clamp(0.0, 1.0);
        if alpha <= 0.004 { continue; }
        let kr = map(*r, 14.0 * u * (1.0 - rp));
        let (mut fill, label) = key_face(*k, o.shift, o.sym);
        if o.lit.is_some_and(|(lk, t)| lk == *k && now - t < 0.15) { fill = ACCENT; }
        cv.shadow(kr, 7.0 * u * sc, 1.0 * u, 2.0 * u * sc, fade(argb(90, 0, 0, 0), alpha));
        cv.rrect(kr, 7.0 * u * sc, Paint::Solid(fill), alpha);
        let size = 15.0 * u * sc;
        if size >= 5.0 { cv.text(fonts, Weight::Semi, size, &label, kr.cx(), kr.cy() - size * 0.667, Align::Center, fade(TEXT, alpha)); }
    }
    cv.set_clip_raw(clip);
}

/// Desenha o ícone de teclado (contorno + teclas) centrado em (cx, cy); aceso quando o teclado está aberto.
pub(super) fn icon(cv: &mut Canvas, cx: f32, cy: f32, u: f32, on: bool) {
    let c = if on { ACCENT } else { TEXT };
    let r = Rect::new(cx - 13.0 * u, cy - 8.5 * u, 26.0 * u, 17.0 * u);
    cv.rrect_stroke(r, 3.0 * u, 1.8 * u, c);
    for row in 0..2 {
        for i in 0..5 {
            cv.rrect(Rect::new(r.x + 3.5 * u + i as f32 * 4.0 * u, r.y + 3.5 * u + row as f32 * 4.0 * u, 2.4 * u, 2.4 * u), 0.6 * u, Paint::Solid(c), 1.0);
        }
    }
    cv.rrect(Rect::new(r.x + 7.0 * u, r.y + 12.0 * u, 12.0 * u, 2.2 * u), 1.0 * u, Paint::Solid(c), 1.0);
}

impl Shell {
    pub fn osk_open(&self) -> bool { self.osk.open }
    /// Ícone da barra: abre/fecha.
    pub(super) fn osk_toggle(&mut self) {
        self.osk_set(!self.osk.open);
        self.osk.shift = false;
        self.sound(Sound::Click);
        self.dirty = true;
    }
    /// Abre ou fecha animando a partir de onde o teclado está agora (tocar no meio da animação inverte sem salto).
    pub(super) fn osk_set(&mut self, open: bool) {
        // C3.184: dentro do processo do navegador o teclado é da interface: o pedido vai para ela
        if self.app_mode { if self.app_osk != Some(open) { self.app_osk = Some(open); } return; }
        if open == self.osk.open { return; }
        if open { self.osk.owner = self.win.fg; }
        let a = anim(&self.osk, self.time);
        self.osk.from = a.e;
        self.osk.from_op = a.op;
        self.osk.t0 = self.time;
        self.osk.open = open;
        self.dirty = true;
    }
    /// Outra janela foi para a frente (aberta, trocada pelo alternador) ou o app foi minimizado: o teclado some na hora,
    /// sem animação, e fica oculto até o ícone ser tocado de novo naquela janela.
    pub(super) fn osk_follow_window(&mut self) {
        if self.osk.open && (self.win.fg != self.osk.owner || (self.osk.owner.is_none() && !self.search_focus)) {
            self.osk.open = false;
            self.osk.shift = false;
            self.osk.from = 0.0;
            self.osk.from_op = 0.0;
            self.osk.t0 = self.time;
            self.dirty = true;
        }
    }
    /// Ainda animando (abrindo ou recolhendo para dentro da barra de baixo): o shell precisa redesenhar.
    pub(super) fn osk_animating(&self) -> bool { animating(&self.osk, self.time) && self.win_app_active() }
    /// O teclado está na tela agora (aberto, com um app em primeiro plano e sem a janela de senha do Wi-Fi, que tem o dela).
    pub(super) fn osk_visible(&self) -> bool { self.osk.open && self.osk_place_ok() }
    /// Onde o teclado pode aparecer: dentro de um app (sem a janela de senha do Wi-Fi, que tem o dela) ou na tela
    /// inicial com a busca focada.
    fn osk_place_ok(&self) -> bool { self.settings.prompt.is_none() && (self.win_app_active() || self.osk_home_search()) }
    fn osk_home_search(&self) -> bool { self.win.fg.is_none() && self.screen == Screen::Home && self.search_focus }
    /// Uma barra de pesquisa ou campo de texto recebeu o foco pelo toque: o teclado aparece sozinho (sem clique).
    pub(super) fn osk_auto(&mut self) { if !self.osk.open { self.osk_set(true); } }

    /// Toque: se caiu no painel do teclado, consome (tecla ou não). `true` = era do teclado.
    pub(super) fn osk_pointer_down(&mut self, x: f32, y: f32) -> bool {
        if !self.osk_visible() { return false; }
        let g = geo(self.w as f32, self.h as f32, self.u, &self.osk);
        if !g.panel.contains(x, y) { return false; }
        let Some(k) = g.keys.iter().find(|(r, _)| r.inset(-3.0 * self.u).contains(x, y)).map(|(_, k)| *k) else { return true };
        self.osk.lit = Some((k, self.time));
        self.sound(Sound::Click);
        match k {
            K::Ch(c) => { self.key(Key::Char(c)); if self.osk.shift { self.osk.shift = false; } }
            K::Space => self.key(Key::Char(' ')),
            K::Back => self.key(Key::Backspace),
            // Enter depois de digitar (endereço, busca, senha…): envia e o teclado se recolhe sozinho
            K::Enter => { self.key(Key::Enter); self.osk_set(false); }
            K::Shift => self.osk.shift = !self.osk.shift,
            K::Sym => self.osk.sym = !self.osk.sym,
            K::Hide => self.osk_set(false),
            K::Show | K::Cancel | K::Ok => {}
        }
        self.dirty = true;
        true
    }

    pub(super) fn draw_osk(&mut self) {
        self.osk_follow_window();
        // aberto, ou ainda recolhendo para dentro da barra de baixo depois de fechar
        let showing = self.osk.open || animating(&self.osk, self.time);
        if !showing || !self.osk_place_ok() { return; }
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        draw(&mut self.cv, &mut self.fonts, w, h, u, &self.osk, self.time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_browser() -> Shell {
        let mut s = Shell::new(1024, 768);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "naveg".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert!(s.browser_active());
        s
    }
    fn tap(s: &mut Shell, x: f32, y: f32) { s.pointer_down(x, y); s.pointer_up(x, y); s.render(); }
    fn press(s: &mut Shell, k: K) {
        let g = geo(s.w as f32, s.h as f32, s.u, &s.osk);
        let r = g.keys.iter().find(|(_, kk)| *kk == k).unwrap_or_else(|| panic!("tecla {:?}", k)).0;
        tap(s, r.cx(), r.cy());
    }

    #[test]
    fn header_icon_opens_a_docked_keyboard_that_types_into_the_browser() {
        let mut s = with_browser();
        let c = super::super::win::chrome_rects(s.w as f32, s.u);
        assert!(c.1.x + c.1.w <= c.2.x + 0.5, "ícone do teclado à esquerda do X");
        tap(&mut s, c.1.cx(), c.1.cy());
        assert!(s.osk_open() && s.osk_visible());
        assert!(s.browser_active(), "o ícone não fecha nem minimiza o app");
        let g = geo(s.w as f32, s.h as f32, s.u, &s.osk);
        assert!(g.panel.y + g.panel.h <= s.h as f32 - 34.0 * s.u + 0.5, "a faixa de minimizar continua livre");
        for k in [K::Shift, K::Ch('A'), K::Ch('b'), K::Sym, K::Ch('!'), K::Space, K::Back] { press(&mut s, k); }
        assert_eq!(s.browser.input, "Ab!", "as teclas viram digitação no endereço do navegador");
        press(&mut s, K::Hide);
        assert!(!s.osk_open());
        assert!(s.browser_active());
        // aberto de novo, o X ainda fecha o app e o teclado some junto
        tap(&mut s, c.1.cx(), c.1.cy());
        tap(&mut s, c.2.cx(), c.2.cy());
        for _ in 0..120 { s.update(1.0 / 60.0); }
        assert!(!s.osk_visible(), "sem app em primeiro plano o teclado não aparece");
    }

    #[test]
    fn enter_hides_the_keyboard_and_other_windows_always_start_with_it_hidden() {
        let mut s = with_browser();
        let c = super::super::win::chrome_rects(s.w as f32, s.u);
        tap(&mut s, c.1.cx(), c.1.cy());
        for k in [K::Ch('a'), K::Ch('b')] { press(&mut s, k); }
        assert!(s.osk_open());
        press(&mut s, K::Enter);
        assert!(!s.osk_open(), "Enter envia e recolhe o teclado");
        for _ in 0..40 { s.update(1.0 / 60.0); s.render(); }
        assert!(!osk_drawn(&s));
        // aberto no navegador; abrir outro app (pela home) chega com ele oculto
        tap(&mut s, c.1.cx(), c.1.cy());
        assert!(s.osk_open());
        let from = Rect::new(500.0, 400.0, 10.0, 10.0);
        s.win_open(AppId::Notes, from);
        s.update(1.0 / 60.0);
        assert!(!s.osk_open(), "outra janela: oculto");
        // voltar ao navegador não reabre sozinho
        s.win_open(AppId::Web, from);
        s.update(1.0 / 60.0);
        assert!(!s.osk_open());
    }
    fn osk_drawn(s: &Shell) -> bool { animating(&s.osk, s.time) || s.osk.open }

    #[test]
    fn tapping_a_search_bar_opens_the_keyboard_by_itself() {
        let mut s = with_browser();
        assert!(!s.osk_open());
        // barra de endereço do navegador
        let body = super::super::win::body_rect(s.w as f32, s.h as f32, s.u);
        let pill = super::super::browser::pill_rect(s.u, body, &s.browser);
        tap(&mut s, pill.cx(), pill.cy());
        assert!(s.browser.editing && s.osk_open(), "endereço focado: teclado aberto");
        for k in [K::Ch('a'), K::Ch('b')] { press(&mut s, k); }
        press(&mut s, K::Enter);
        assert!(!s.osk_open());
        // busca da tela inicial
        let u = s.u;
        tap(&mut s, 30.0 * u, 34.0 * u + 24.0 * u); // voltar: minimiza o navegador
        for _ in 0..120 { s.update(1.0 / 60.0); }
        s.render();
        let r = s.hit_search.expect("busca da tela inicial");
        tap(&mut s, r.cx(), r.cy());
        assert!(s.search_focus && s.osk_open() && s.osk_visible(), "busca da home focada: teclado aberto");
        press(&mut s, K::Ch('m'));
        assert!(s.search.ends_with('m'), "digita na busca: {}", s.search);
        // tocar fora da busca tira o foco e o teclado some
        s.key(Key::Escape);
        s.key(Key::Escape);
        s.update(1.0 / 60.0);
        assert!(!s.osk_open());
    }
}
