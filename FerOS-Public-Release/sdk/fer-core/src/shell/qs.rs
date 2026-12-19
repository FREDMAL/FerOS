//! Painel de ajustes rápidos do Fer (puxar de cima) e menu de energia, portados do shell original.
//!
//! O que TEM efeito de verdade no Fer:
//! * **Desligar / Reiniciar** — a syscall `power` (o Root Manager delegou `CAP_POWER` ao Fer);
//! * **Brilho** — escurece a imagem por software ao enviá-la ao framebuffer (não mexe no backlight);
//! * **Rotação** — gira a imagem por software em passos de 90° (e o mouse acompanha);
//! * **Bloquear** — volta à tela de bloqueio.
//!
//! O que NÃO existe ainda e por isso só mostra um aviso honesto: **Wi-Fi** e **Bluetooth** (sem drivers).
use super::*;
use core::f32::consts::{PI, TAU};

const ACCENT2: Color = rgb(0x1a, 0x5f, 0xd6);
const MIN_BRIGHTNESS: f32 = 0.1;
/// Tempo em que a mensagem "Desligando…" fica na tela antes de a syscall ser chamada.
const POWER_DELAY: f32 = 0.7;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerAction {
    Shutdown,
    Reboot,
}

#[derive(Default)]
pub(super) struct QsHits {
    pub tiles: Vec<Rect>,
    pub power: Option<Rect>,
    pub lock: Option<Rect>,
    pub slider: Option<Rect>,
    pub volume: Option<Rect>,
    pub panel: Option<Rect>,
}

pub(super) struct QsState {
    /// 0 = fechado, 1 = aberto.
    pub p: Spring,
    pub hits: QsHits,
    pub power_p: Spring,
    pub power_hits: Vec<(Rect, u8)>,
    pub power_card: Option<Rect>,
    /// C17: opção com o foco do teclado no menu Energia (0 Desligar, 1 Reiniciar, 2 Cancelar; abre em Cancelar).
    pub power_focus: u8,
    /// Ação escolhida e tempo restante da mensagem de despedida.
    pub pending: Option<(PowerAction, f32)>,
    /// Ação pronta para o laço principal executar (`take_power_action`).
    pub action: Option<PowerAction>,
    pub brightness: f32,
    pub rot: u8,
    /// O painel estava aberto quando o gesto começou (decide o som ao soltar).
    pub open0: bool,
    // ───── C3.182: rotação automática ─────
    /// A GUI tem o sensor de orientação (acelerômetro do ISH) funcionando.
    pub sensor: bool,
    /// Girar sozinho com o sensor (desligado = travado na rotação atual).
    pub auto_rot: bool,
    /// Última orientação que o sensor confirmou.
    pub sensor_rot: Option<u8>,
    /// A GUI anima a troca: o canvas de antes da troca e a rotação dele ficam guardados para ela.
    pub rot_anim: bool,
    pub rot_snap: Option<(Canvas, u8)>,
    pub auto_changed: bool,
    /// C27.6: a tela de baixo (sem escurecer) guardada enquanto o painel anda, e onde ele estava no último quadro.
    pub fundo: Option<Canvas>,
    pub fundo_p: f32,
}

impl QsState {
    pub fn new() -> QsState {
        QsState {
            p: Spring::new(0.0, 260.0, 27.0), hits: QsHits::default(), power_p: Spring::new(0.0, 230.0, 24.0), power_hits: Vec::new(),
            power_card: None, power_focus: 2, pending: None, action: None, brightness: 1.0, rot: 0, open0: false,
            sensor: false, auto_rot: true, sensor_rot: None, rot_anim: false, rot_snap: None, auto_changed: false,
            fundo: None, fundo_p: 0.0,
        }
    }
}

impl Shell {
    // ───────────── estado público ─────────────
    pub fn qs_is_open(&self) -> bool { self.qs.p.target > 0.5 }
    pub fn power_menu_open(&self) -> bool { self.qs.power_p.target > 0.5 }
    pub fn brightness(&self) -> f32 { self.qs.brightness }
    pub fn rotation(&self) -> u8 { self.qs.rot }
    /// Ação de energia confirmada pelo usuário; o laço principal deve chamá-la (não volta).
    pub fn take_power_action(&mut self) -> Option<PowerAction> { self.qs.action.take() }

    pub fn open_qs(&mut self) {
        if self.screen != Screen::Home { return; }
        if self.qs.p.target < 0.5 { self.sound(Sound::Whoosh); }
        self.qs.p.animate_motion(1.0, fluent::ACTION_CENTER);
        self.search_focus = false;
        self.dirty = true;
    }
    pub fn close_qs(&mut self) {
        if self.qs.p.target > 0.5 { self.sound(Sound::Whoosh); }
        self.qs.p.animate_motion(0.0, fluent::ACTION_CENTER);
        self.dirty = true;
    }
    /// C27.6: com o painel andando (dedo ou animação) nada muda por baixo dele além do escurecimento: o primeiro quadro
    /// desenha a tela e a guarda, os seguintes só copiam escurecendo. Cada quadro do gesto redesenhava papel de parede,
    /// ícones e janelas inteiros. `true` = o fundo já está no canvas. Não vale com vídeo no plano, app externo, janela ou
    /// página ainda se mexendo, teclado na tela, nem no redesenho de um pedaço.
    pub(super) fn qs_fundo_pronto(&mut self, inteiro: bool) -> bool {
        let anda = inteiro && self.qs.p.x > 0.001 && self.qs.p.x != self.qs.fundo_p && self.screen == Screen::Home && self.lock.settled()
            && !self.win_busy() && !self.osk_visible() && self.external_app_surfaces.is_empty() && self.video_plane().is_none();
        self.qs.fundo_p = self.qs.p.x;
        if !anda { self.qs.fundo = None; return false; }
        match &self.qs.fundo {
            Some(f) if (f.w, f.h) == (self.cv.w, self.cv.h) => { self.cv.copy_darkened_from(f, 0.65 * self.qs.p.x.clamp(0.0, 1.0)); true }
            _ => { self.qs.fundo = Some(Canvas::from_px(0, 0, Vec::new())); false }
        }
    }
    /// C27.6: a tela de baixo acabou de ser desenhada: guarda (só se `qs_fundo_pronto` pediu) e escurece.
    pub(super) fn qs_fundo_guarda(&mut self, w: f32, h: f32) {
        if let Some(f) = &mut self.qs.fundo { *f = self.cv.clone(); }
        if self.qs.p.x > 0.001 { self.cv.darken(Rect::new(0.0, 0.0, w, h), 0.65 * self.qs.p.x.clamp(0.0, 1.0)); }
    }
    /// Soltou o painel no meio do gesto: termina abrindo (367 ms) ou fechando (217 ms) com a curva Fluent, proporcional ao que falta.
    fn qs_release(&mut self, open: bool) {
        let m = fluent::ACTION_CENTER;
        let to = if open { 1.0 } else { 0.0 };
        let ms = (if open { fluent::GESTURE_MS } else { m.close_ms }) * (0.45 + 0.55 * (to - self.qs.p.x).abs().clamp(0.0, 1.0));
        self.qs.p.animate_to(to, ms, m.curve);
        if self.qs.open0 != open { self.sound(Sound::Whoosh); }
        self.dirty = true;
    }
    pub fn power_menu_show(&mut self) {
        self.close_qs();
        self.drag = None;
        self.sound(Sound::Whoosh);
        self.qs.power_p.animate_motion(1.0, fluent::FLYOUT);
        self.qs.power_focus = 2;
        self.dirty = true;
    }
    pub fn power_menu_hide(&mut self) {
        self.qs.power_p.animate_motion(0.0, fluent::FLYOUT);
        self.dirty = true;
    }

    pub fn set_brightness(&mut self, b: f32) {
        let b = if b.is_finite() { b.clamp(MIN_BRIGHTNESS, 1.0) } else { 1.0 };
        // as pontas (piso e 100%) sempre pegam, mesmo a menos de 1e-4 do valor atual
        let end = b <= MIN_BRIGHTNESS || b >= 1.0;
        if (b - self.qs.brightness).abs() > 1e-4 || (end && b != self.qs.brightness) { self.qs.brightness = b; self.dirty = true; }
    }

    /// Gira a interface em passos de 90° (0, 1 = 90° horário, 2 = 180°, 3 = 270°). Recria o canvas.
    pub fn set_rotation(&mut self, rot: u8) {
        let rot = rot % 4;
        if rot == self.qs.rot { return; }
        // C3.182: a GUI anima a troca a partir do quadro de antes (o primeiro, se trocar de novo antes de ela pegar)
        if self.qs.rot_anim && self.qs.rot_snap.is_none() {
            let old = core::mem::replace(&mut self.cv, Canvas::new(1, 1));
            self.qs.rot_snap = Some((old, self.qs.rot));
        }
        self.qs.rot = rot;
        self.rebuild_canvas();
    }

    // ───────────── C3.182: rotação automática (sensor) e animação ─────────────
    /// A GUI anima as trocas de rotação: a partir de agora `set_rotation` guarda o quadro de antes (`take_rotation_snapshot`).
    pub fn set_rotation_animation(&mut self, on: bool) { self.qs.rot_anim = on; if !on { self.qs.rot_snap = None; } }
    /// Canvas de antes da última troca de rotação e a rotação dele (a GUI faz a animação e devolve a memória).
    pub fn take_rotation_snapshot(&mut self) -> Option<(Canvas, u8)> { self.qs.rot_snap.take() }
    /// A GUI diz se o sensor de orientação está funcionando (o botão "Rotação" do painel vira a trava da automática).
    pub fn set_rotation_sensor(&mut self, ok: bool) { if self.qs.sensor != ok { self.qs.sensor = ok; self.dirty = true; } }
    pub fn rotation_sensor(&self) -> bool { self.qs.sensor }
    /// O sensor confirmou uma orientação: gira se a rotação automática estiver ligada.
    pub fn sensor_rotation(&mut self, rot: u8) {
        let rot = rot % 4;
        self.qs.sensor_rot = Some(rot);
        if self.qs.sensor && self.qs.auto_rot && rot != self.qs.rot { self.set_rotation(rot); }
    }
    pub fn auto_rotation(&self) -> bool { self.qs.auto_rot }
    /// Liga/desliga a rotação automática (ligar já gira para onde o sensor está).
    pub fn set_auto_rotation(&mut self, on: bool) {
        if self.qs.auto_rot != on { self.qs.auto_rot = on; self.qs.auto_changed = true; self.dirty = true; }
        if on && self.qs.sensor { if let Some(r) = self.qs.sensor_rot { if r != self.qs.rot { self.set_rotation(r); } } }
    }
    /// A rotação automática mudou pelo painel (a GUI grava em `/config/rotacao.cfg`).
    pub fn take_auto_rotation_change(&mut self) -> Option<bool> { if core::mem::take(&mut self.qs.auto_changed) { Some(self.qs.auto_rot) } else { None } }

    /// Troca a resolucao INTERNA (a tela fisica continua a mesma; o laco principal escalona ao copiar). Recria o canvas.
    pub fn set_resolution(&mut self, w: usize, h: usize) {
        let (w, h) = (w.max(64), h.max(64));
        if self.phys == (w, h) { return; }
        self.phys = (w, h);
        self.rebuild_canvas();
    }

    fn rebuild_canvas(&mut self) {
        let (pw, ph) = self.phys;
        let (w, h) = if self.qs.rot % 2 == 1 { (ph, pw) } else { (pw, ph) };
        self.w = w;
        self.h = h;
        self.u = (h as f32 / 800.0).clamp(0.7, 1.8);
        self.cv = Canvas::new(w, h);
        if self.app_mode { self.wall = Canvas::new(1, 1); } else { self.wall = match &self.wall_src { Some(src) if self.wall_idx == wallpaper::COUNT => super::photos::cover(src, w, h), _ => wallpaper::render(self.wall_idx, w, h) }; }
        self.sprites.clear();
        self.ptr = (w as f32 * 0.5, h as f32 * 0.5);
        self.drag = None;
        self.pressed = None;
        self.down = false;
        self.recompute_scroll_limit();
        let s = self.scroll.x.min(self.max_scroll);
        self.scroll_to(s);
        self.dirty = true;
    }

    // ───────────── layout ─────────────
    fn qs_height(&self) -> f32 { 514.0 * self.u }
    fn qs_margin(&self) -> f32 { self.status_h() + 10.0 * self.u }
    /// Curso total do painel ao abrir (margem + altura + sombra): é a distância que o dedo percorre.
    pub(super) fn panel_h(&self) -> f32 { (self.qs_height() + self.qs_margin() + 26.0 * self.u).min(self.h as f32 * 0.92) }
    fn qs_geom(&self) -> (f32, f32) {
        let ww = self.w as f32;
        let pw = (600.0 * self.u).min(ww - 20.0 * self.u).max(40.0);
        ((ww - pw) / 2.0, pw)
    }
    fn qs_top(&self) -> f32 { self.qs_margin() - (1.0 - self.qs.p.x) * self.panel_h() }

    // ───────────── entrada ─────────────
    /// Toque/pressão com o painel ou o menu de energia abertos. Devolve `true` se consumiu o evento.
    pub(super) fn qs_pointer_down(&mut self, x: f32, y: f32) -> bool {
        if self.power_menu_open() || self.volume_warning_open() {
            self.drag = Some(Drag::PowerTap);
            return true;
        }
        if self.qs.p.x > 0.01 || self.qs.p.target > 0.5 {
            if let Some(sl) = self.qs.hits.slider.filter(|r| r.inset(-16.0 * self.u).contains(x, y)) {
                self.set_brightness((x - sl.x) / sl.w);
                self.drag = Some(Drag::Slider);
            } else if self.som_ui.chips.iter().any(|r| r.w > 0.0 && r.contains(x, y)) {
                self.drag = Some(Drag::Qs { y0: y, moved: false }); // C27.5: botões colados na barra de volume
            } else if let Some(sl) = self.qs.hits.volume.filter(|r| r.inset(-16.0 * self.u).contains(x, y)) {
                self.set_vol_frac((x - sl.x) / sl.w);
                self.drag = Some(Drag::VolSlider);
            } else {
                self.drag = Some(Drag::Qs { y0: y, moved: false });
            }
            return true;
        }
        false
    }

    pub(super) fn qs_pointer_move(&mut self, x: f32, y: f32) {
        match self.drag {
            Some(Drag::Slider) => {
                if let Some(sl) = self.qs.hits.slider { self.set_brightness((x - sl.x) / sl.w); }
            }
            Some(Drag::VolSlider) => {
                if let Some(sl) = self.qs.hits.volume { self.set_vol_frac((x - sl.x) / sl.w); }
            }
            Some(Drag::Qs { y0, moved }) => {
                let moved = moved || (y - y0).abs() > TAP_SLOP * self.u;
                self.drag = Some(Drag::Qs { y0, moved });
                // o painel acompanha o dedo ao ser empurrado para cima
                if moved && y < y0 {
                    let p = (1.0 + (y - y0) / self.panel_h() * 1.12).clamp(0.0, 1.0);
                    self.qs.p.snap(p);
                }
            }
            Some(Drag::Top { y0 }) => {
                if (y - y0).abs() > 3.0 * self.u || self.qs.p.x > 0.0 {
                    let p = ((y - y0) / self.panel_h() * 1.12).clamp(0.0, 1.0);
                    self.qs.p.snap(p);
                }
            }
            _ => {}
        }
    }

    pub(super) fn qs_pointer_up(&mut self, x: f32, y: f32, drag: Drag) {
        match drag {
            Drag::PowerTap => self.power_tap(x, y),
            Drag::Slider | Drag::VolSlider => {}
            Drag::Qs { moved, .. } => {
                if moved {
                    let (_, vy) = trail_velocity(&self.trail);
                    let open = self.qs.p.x > 0.65 && vy > -500.0 * self.u;
                    self.qs_release(open);
                } else { self.qs_tap(x, y); }
            }
            Drag::Top { y0 } => {
                let tap = (y - y0).abs() < TAP_SLOP * self.u && self.qs.p.x < 0.05;
                let (_, vy) = trail_velocity(&self.trail);
                if tap { self.open_qs(); }
                else {
                    let open = (self.qs.p.x > 0.3 || vy > 500.0 * self.u) && vy > -500.0 * self.u;
                    self.qs_release(open);
                }
            }
            _ => {}
        }
    }

    fn qs_tap(&mut self, x: f32, y: f32) {
        if self.som_chip_tap(x, y) { return; }
        if self.qs.hits.power.is_some_and(|r| r.contains(x, y)) { self.power_menu_show(); return; }
        if self.qs.hits.lock.is_some_and(|r| r.contains(x, y)) { self.lock_now(); return; }
        if let Some(i) = self.qs.hits.tiles.iter().position(|r| r.contains(x, y)) {
            match i {
                0 => self.wifi_toggle(),
                1 => { self.sound(Sound::Error); self.say("Bluetooth: o Fer ainda não tem driver".into()) }
                2 => {
                    self.sound(Sound::Click);
                    if self.qs.sensor {
                        // C3.182: com o sensor, o botão é a trava da rotação automática
                        let on = !self.qs.auto_rot;
                        self.set_auto_rotation(on);
                        let msg = if on { "Rotação automática ligada".into() } else { alloc::format!("Rotação travada em {}°", self.qs.rot as u32 * 90) };
                        self.say(msg);
                    } else { let r = (self.qs.rot + 1) % 4; self.set_rotation(r); }
                }
                3 => { self.lock_now(); }
                _ => self.power_menu_show(),
            }
            return;
        }
        // toque fora do cartão fecha o painel
        if !self.qs.hits.panel.is_some_and(|r| r.contains(x, y)) { self.close_qs(); }
    }

    fn power_tap(&mut self, x: f32, y: f32) {
        if self.volume_warning_open() { self.vol_warn_tap(x, y); return; }
        let hit = self.qs.power_hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a);
        self.power_choose(hit, x, y);
    }
    fn power_choose(&mut self, hit: Option<u8>, x: f32, y: f32) {
        match hit {
            Some(0) => { self.qs.pending = Some((PowerAction::Shutdown, POWER_DELAY)); self.power_menu_hide(); }
            Some(1) => { self.qs.pending = Some((PowerAction::Reboot, POWER_DELAY)); self.power_menu_hide(); }
            Some(_) => self.power_menu_hide(),
            None => {
                if !self.qs.power_card.is_some_and(|r| r.contains(x, y)) { self.power_menu_hide(); }
            }
        }
    }

    /// Teclas com painel/menu abertos. Devolve `true` se consumiu a tecla.
    pub(super) fn qs_key(&mut self, k: Key) -> bool {
        if self.qs.pending.is_some() { return true; }
        // C27.5: o aviso do volume só libera com o toque no botão (Enter sozinho não)
        if self.volume_warning_open() { if matches!(k, Key::Escape) { self.vol_warn_answer(false); } return true; }
        if self.power_menu_open() {
            // C17: teclado: setas escolhem, Enter confirma (abre em Cancelar: Enter sozinho nunca desliga)
            match k {
                Key::Escape => self.power_menu_hide(),
                Key::Down | Key::Tab => { self.qs.power_focus = (self.qs.power_focus + 1) % 3; self.dirty = true; }
                Key::Up => { self.qs.power_focus = (self.qs.power_focus + 2) % 3; self.dirty = true; }
                Key::Enter | Key::Char(' ') => { let f = self.qs.power_focus; self.sound(Sound::Click); self.power_choose(Some(f), 0.0, 0.0); }
                _ => {}
            }
            return true;
        }
        if self.qs.p.target > 0.5 {
            if matches!(k, Key::Escape | Key::Tab) { self.close_qs(); }
            // C17: com o painel aberto, Enter abre o menu Energia (o botão do canto do painel)
            if matches!(k, Key::Enter) { self.power_menu_show(); }
            return true;
        }
        if self.screen == Screen::Home && matches!(k, Key::Tab) { self.open_qs(); return true; }
        false
    }

    // ───────────── tempo ─────────────
    pub(super) fn qs_update(&mut self, dt: f32) -> bool {
        let mut moving = self.qs.p.update(dt);
        moving |= self.qs.power_p.update(dt);
        if let Some((a, t)) = self.qs.pending.as_mut() {
            *t -= dt;
            moving = true;
            if *t <= 0.0 { self.qs.action = Some(*a); self.qs.pending = None; }
        }
        if self.qs.pending.is_none() && self.qs.p.x < 0.001 && self.drag.is_none() { /* nada a manter */ }
        moving
    }
    pub(super) fn qs_busy(&self) -> bool {
        !self.qs.p.settled() || !self.qs.power_p.settled() || self.qs.pending.is_some()
    }

    // ───────────── desenho ─────────────
    pub(super) fn draw_qs(&mut self) {
        self.qs.hits = QsHits::default();
        if self.qs.p.x < 0.001 { return; }
        let u = self.u;
        let (px0, w) = self.qs_geom();
        let ptop = self.qs_top();
        let y0 = ptop - 20.0 * u;
        let qh = self.qs_height();
        let panel = Rect::new(px0, ptop, w, qh);
        self.qs.hits.panel = Some(panel);
        let cv = &mut self.cv;
        cv.shadow(panel, 28.0 * u, 18.0 * u, 4.0 * u, argb(200, 0, 0, 0));
        cv.rrect(panel, 28.0 * u, Paint::VGrad(rgb(0x14, 0x14, 0x1a), rgb(0x0a, 0x0a, 0x0e)), 1.0);
        cv.rrect_stroke(panel, 28.0 * u, 1.0, argb(36, 255, 255, 255));
        let t = self.civil.hhmm();
        cv.text(&mut self.fonts, Weight::Light, 56.0 * u, &t, px0 + 26.0 * u, y0 + 44.0 * u, Align::Left, TEXT);
        let d = format!("{}, {}", WEEKDAYS[self.civil.wday % 7], self.civil.date_long());
        cv.text(&mut self.fonts, Weight::Regular, 16.0 * u, &d, px0 + 28.0 * u, y0 + 112.0 * u, Align::Left, DIM);
        // botão de energia
        let pb = Rect::new(px0 + w - 22.0 * u - 42.0 * u, y0 + 52.0 * u, 42.0 * u, 42.0 * u);
        self.qs.hits.power = Some(pb);
        cv.circle(pb.cx(), pb.cy(), 21.0 * u, Paint::VGrad(rgb(0x2c, 0x2c, 0x34), rgb(0x20, 0x20, 0x26)), 1.0);
        cv.ring(pb.cx(), pb.cy(), 21.0 * u, 1.0, argb(40, 255, 255, 255));
        power_glyph(cv, pb.cx(), pb.cy(), u, rgb(0xff, 0x8a, 0x7a));
        // botão "bloquear agora" (cadeado), ao lado do de energia
        let lb = Rect::new(pb.x - 52.0 * u, pb.y, 42.0 * u, 42.0 * u);
        self.qs.hits.lock = Some(lb);
        cv.circle(lb.cx(), lb.cy(), 21.0 * u, Paint::VGrad(rgb(0x2c, 0x2c, 0x34), rgb(0x20, 0x20, 0x26)), 1.0);
        cv.ring(lb.cx(), lb.cy(), 21.0 * u, 1.0, argb(40, 255, 255, 255));
        cv.rrect(Rect::new(lb.cx() - 7.0 * u, lb.cy() - 1.0 * u, 14.0 * u, 11.0 * u), 2.5 * u, Paint::Solid(TEXT), 1.0);
        cv.arc(lb.cx(), lb.cy() - 1.0 * u, 5.5 * u, PI, TAU, 2.4 * u, TEXT);

        let gap = 12.0 * u;
        let m = 22.0 * u;
        let tw = (w - m * 2.0 - gap * 2.0) / 3.0;
        let th = 92.0 * u;
        let labels = ["Wi-Fi", "Bluetooth", "Rotação", "Bloquear", "Reiniciar", "Desligar"];
        // C3.182: com o sensor, o botão mostra a rotação automática ou onde ela está travada
        let rot_label: String = if self.qs.sensor { if self.qs.auto_rot { "automática".into() } else { format!("travada {}°", self.qs.rot as u32 * 90) } } else { ["0°", "90°", "180°", "270°"][(self.qs.rot % 4) as usize].into() };
        let wifi_sub: String = match self.settings.wifi.state {
            Some(netcore::proto::wifi::S_NO_CHIP) | None => "indisponível".into(),
            Some(netcore::proto::wifi::S_LINK | netcore::proto::wifi::S_ONLINE) => self.settings.wifi.ssid.chars().take(14).collect(),
            Some(netcore::proto::wifi::S_STARTING) => "ligando…".into(),
            Some(netcore::proto::wifi::S_CONNECTING) => "conectando…".into(),
            _ if self.settings.wifi.on() => "ligado".into(),
            _ => "desligado".into(),
        };
        let subs: [&str; 6] = [&wifi_sub, "indisponível", &rot_label, "", "", ""];
        let top = y0 + 152.0 * u;
        for i in 0..6 {
            let (col, row) = ((i % 3) as f32, (i / 3) as f32);
            // entrada em cascata: cada tile sobe um pouco depois do anterior
            let sp = ((self.qs.p.x - 0.05 * i as f32) / 0.7).clamp(0.0, 1.0);
            let off = (1.0 - sp) * 14.0 * u;
            let r = Rect::new(px0 + m + col * (tw + gap), top + row * (th + gap) + off, tw, th);
            self.qs.hits.tiles.push(r);
            let unavailable = i == 1 || (i == 0 && matches!(self.settings.wifi.state, None | Some(netcore::proto::wifi::S_NO_CHIP)));
            let lit = (i == 2 && if self.qs.sensor { self.qs.auto_rot } else { self.qs.rot != 0 }) || (i == 0 && self.settings.wifi.on());
            let k = if lit { 1.0 } else { 0.0 };
            let fill_a = lerp_color(rgb(0x26, 0x26, 0x2d), ACCENT, k);
            let fill_b = lerp_color(rgb(0x1e, 0x1e, 0x24), ACCENT2, k);
            cv.rrect(r, 22.0 * u, Paint::VGrad(fill_a, fill_b), 1.0);
            cv.rrect(Rect::new(r.x + 1.5, r.y + 1.5, r.w - 3.0, r.h * 0.45), 20.0 * u, Paint::VGrad(argb(34, 255, 255, 255), argb(0, 255, 255, 255)), 1.0);
            let base = if unavailable { rgb(0x6c, 0x6c, 0x76) } else if i == 5 { rgb(0xff, 0x8a, 0x7a) } else { rgb(0xc0, 0xc0, 0xc8) };
            let c = lerp_color(base, WHITE, k);
            qs_glyph(cv, i, r.cx(), r.y + 34.0 * u, u, c);
            let ty = if subs[i].is_empty() { r.y + 62.0 * u } else { r.y + 56.0 * u };
            cv.text(&mut self.fonts, Weight::Semi, 13.0 * u, labels[i], r.cx(), ty, Align::Center, c);
            if !subs[i].is_empty() {
                cv.text(&mut self.fonts, Weight::Regular, 10.5 * u, subs[i], r.cx(), r.y + 73.0 * u, Align::Center, if lit { WHITE } else { rgb(0x80, 0x80, 0x8c) });
            }
        }
        // brilho
        let tiles_end = top + 2.0 * th + gap;
        let sy = tiles_end + 44.0 * u;
        let sl = Rect::new(px0 + m + 42.0 * u, sy, w - m * 2.0 - 52.0 * u, 10.0 * u);
        self.qs.hits.slider = Some(sl);
        let b = self.qs.brightness;
        let pct = format!("Brilho {}%", (b * 100.0 + 0.5) as u32);
        cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, &pct, px0 + m, sl.y - 28.0 * u, Align::Left, DIM);
        cv.circle(px0 + m + 14.0 * u, sl.cy(), 5.0 * u, Paint::Solid(DIM), 1.0);
        for k in 0..8 {
            let a = k as f32 / 8.0 * TAU;
            let (cx, cy) = (px0 + m + 14.0 * u, sl.cy());
            cv.line(cx + a.cos() * 8.0 * u, cy + a.sin() * 8.0 * u, cx + a.cos() * 11.0 * u, cy + a.sin() * 11.0 * u, 1.6 * u, DIM);
        }
        let kx = sl.x + sl.w * b;
        if crate::theme::ferstyle() {
            super::stylekit::ferstyle_track(cv, sl, b, crate::theme::fs::BLUE);
            super::stylekit::glow_knob(cv, kx, sl.cy(), 13.0 * u, crate::theme::fs::BLUE, u);
        } else {
        cv.rrect(sl, 5.0 * u, Paint::Solid(rgb(0x30, 0x30, 0x38)), 1.0);
        cv.rrect(Rect::new(sl.x, sl.y, sl.w * b, sl.h), 5.0 * u, Paint::VGrad(ACCENT, ACCENT2), 1.0);
        cv.circle(kx, sl.cy() + 1.0, 14.0 * u, Paint::Solid(argb(90, 0, 0, 0)), 1.0);
        cv.circle(kx, sl.cy(), 13.0 * u, Paint::Solid(WHITE), 1.0);
        }
        // volume (mesmo desenho do brilho)
        let vy = sy + 70.0 * u; // C27.5: espaço para os botões do som
        let vs = Rect::new(px0 + m + 42.0 * u, vy, w - m * 2.0 - 52.0 * u, 10.0 * u);
        self.qs.hits.volume = Some(vs);
        let (vol, alto) = (self.vol_frac(), self.volume > 1.0);
        let cv = &mut self.cv;
        cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, &format!("Volume {}%{}", (self.volume * 100.0 + 0.5) as u32, if alto { " · cuidado com a audição" } else { "" }), px0 + m, vs.y - 28.0 * u, Align::Left, if alto { super::somui::ALERTA } else { DIM });
        let (sx, sy2) = (px0 + m + 14.0 * u, vs.cy());
        cv.rrect(Rect::new(sx - 9.0 * u, sy2 - 3.5 * u, 5.0 * u, 7.0 * u), 1.0 * u, Paint::Solid(DIM), 1.0);
        cv.tri((sx - 5.0 * u, sy2 - 3.5 * u), (sx + 1.0 * u, sy2 - 8.0 * u, ), (sx + 1.0 * u, sy2 + 8.0 * u), DIM);
        cv.tri((sx - 5.0 * u, sy2 + 3.5 * u), (sx + 1.0 * u, sy2 - 8.0 * u), (sx + 1.0 * u, sy2 + 8.0 * u), DIM);
        cv.arc(sx + 1.0 * u, sy2, 6.0 * u, -0.9, 0.9, 1.6 * u, DIM);
        if crate::theme::ferstyle() { super::stylekit::ferstyle_track(cv, vs, vol, super::stylekit::FS_VOLUME); } else {
        cv.rrect(vs, 5.0 * u, Paint::Solid(rgb(0x30, 0x30, 0x38)), 1.0);
        cv.rrect(Rect::new(vs.x, vs.y, (vs.w * vol).max(1.0), vs.h), 5.0 * u, Paint::VGrad(ACCENT, ACCENT2), 1.0);
        }
        self.draw_vol_mark(vs);
        self.draw_som_chips(px0 + w - m, vs.y - 24.0 * u);
        let cv = &mut self.cv;
        let vk = vs.x + vs.w * vol;
        if crate::theme::ferstyle() { super::stylekit::glow_knob(cv, vk, vs.cy(), 13.0 * u, super::stylekit::FS_VOLUME, u); } else {
        cv.circle(vk, vs.cy() + 1.0, 14.0 * u, Paint::Solid(argb(90, 0, 0, 0)), 1.0);
        cv.circle(vk, vs.cy(), 13.0 * u, Paint::Solid(WHITE), 1.0);
        }
        // alça
        cv.rrect(Rect::new(px0 + w * 0.5 - 22.0 * u, ptop + qh - 16.0 * u, 44.0 * u, 5.0 * u), 2.5 * u, Paint::Solid(argb(110, 255, 255, 255)), 1.0);
    }

    pub(super) fn draw_power_menu(&mut self) {
        self.qs.power_hits.clear();
        self.qs.power_card = None;
        let p = self.qs.power_p.x.clamp(0.0, 1.0);
        if p < 0.01 { return; }
        let u = self.u;
        let (w, h) = (self.w as f32, self.h as f32);
        let cv = &mut self.cv;
        cv.darken(Rect::new(0.0, 0.0, w, h), 0.62 * p);
        let (cw, row) = ((320.0 * u).min(w - 32.0 * u), 62.0 * u);
        let ch = 70.0 * u + row * 3.0;
        let off = (1.0 - p) * 30.0 * u;
        let r = Rect::new((w - cw) * 0.5, (h - ch) * 0.5 + off, cw, ch);
        cv.shadow(r, 24.0 * u, 20.0 * u, 6.0 * u, argb((210.0 * p) as u8, 0, 0, 0));
        cv.rrect(r, 24.0 * u, Paint::Solid(rgb(0x1e, 0x1e, 0x26)), p);
        cv.rrect_stroke(r, 24.0 * u, 1.0, argb((60.0 * p) as u8, 255, 255, 255));
        cv.text(&mut self.fonts, Weight::Semi, 17.0 * u, "Energia", r.cx(), r.y + 22.0 * u, Align::Center, fade(TEXT, p));
        let items: [(&str, Color); 3] = [("Desligar", rgb(0xff, 0x6a, 0x5a)), ("Reiniciar", rgb(0xff, 0xb0, 0x40)), ("Cancelar", TEXT)];
        for (i, (label, col)) in items.iter().enumerate() {
            let b = Rect::new(r.x + 14.0 * u, r.y + 58.0 * u + i as f32 * row, r.w - 28.0 * u, row - 8.0 * u);
            cv.rrect(b, 14.0 * u, Paint::Solid(rgb(0x2a, 0x2a, 0x34)), p);
            cv.text(&mut self.fonts, Weight::Regular, 17.0 * u, label, b.cx(), b.y + (b.h - 22.0 * u) * 0.5, Align::Center, fade(*col, p));
            if i as u8 == self.qs.power_focus { cv.rrect_stroke(b.inset(-2.0 * u), 15.0 * u, 2.0 * u, fade(ACCENT, p)); }
            if p > 0.9 { self.qs.power_hits.push((b, i as u8)); }
        }
        if p > 0.9 { self.qs.power_card = Some(r); }
    }

    /// Tela de despedida enquanto o kernel não corta a energia.
    pub(super) fn draw_power_pending(&mut self) {
        let Some((a, t)) = self.qs.pending else { return };
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        let k = (1.0 - t / POWER_DELAY).clamp(0.0, 1.0);
        self.cv.darken(Rect::new(0.0, 0.0, w, h), 0.55 + 0.4 * k);
        let msg = if a == PowerAction::Shutdown { "Desligando…" } else { "Reiniciando…" };
        self.cv.text(&mut self.fonts, Weight::Light, 34.0 * u, msg, w * 0.5, h * 0.5 - 20.0 * u, Align::Center, TEXT);
    }
}

fn power_glyph(cv: &mut Canvas, cx: f32, cy: f32, u: f32, c: Color) {
    cv.arc(cx, cy + 1.0 * u, 8.0 * u, -PI * 0.3, PI * 1.3, 2.2 * u, c);
    cv.line(cx, cy - 10.0 * u, cx, cy - 1.0 * u, 2.4 * u, c);
}

fn qs_glyph(cv: &mut Canvas, i: usize, cx: f32, cy: f32, u: f32, c: Color) {
    match i {
        0 => {
            cv.circle(cx, cy + 10.0 * u, 2.8 * u, Paint::Solid(c), 1.0);
            for r in [9.0f32, 16.0, 23.0] {
                cv.arc(cx, cy + 10.0 * u, r * u, -PI * 0.75, -PI * 0.25, 3.0 * u, c);
            }
        }
        1 => {
            let a = 11.0 * u;
            let pts = [(-0.6, -0.5), (0.6, 0.5), (0.0, 1.0), (0.0, -1.0), (0.6, -0.5), (-0.6, 0.5)];
            let v: Vec<(f32, f32)> = pts.iter().map(|(x, y)| (cx + x * a, cy + y * a)).collect();
            cv.polyline(&v, 2.6 * u, c);
        }
        2 => {
            // aparelho (retângulo em pé) com seta de giro
            cv.rrect_stroke(Rect::new(cx - 7.0 * u, cy - 12.0 * u, 14.0 * u, 24.0 * u), 3.0 * u, 2.2 * u, c);
            cv.arc(cx, cy, 17.0 * u, -PI * 0.25, PI * 0.25, 2.4 * u, c);
            cv.tri((cx + 17.0 * u, cy + 8.0 * u), (cx + 10.0 * u, cy + 8.0 * u), (cx + 15.0 * u, cy + 1.0 * u), c);
        }
        3 => {
            cv.rrect(Rect::new(cx - 7.0 * u, cy - 1.0 * u, 14.0 * u, 11.0 * u), 2.5 * u, Paint::Solid(c), 1.0);
            cv.arc(cx, cy - 1.0 * u, 5.5 * u, PI, TAU, 2.4 * u, c);
        }
        4 => {
            cv.arc(cx, cy, 11.0 * u, -PI * 0.15, PI * 1.3, 3.0 * u, c);
            cv.tri((cx + 14.0 * u, cy - 4.0 * u), (cx + 6.0 * u, cy - 5.0 * u), (cx + 12.0 * u, cy + 4.0 * u), c);
        }
        _ => power_glyph(cv, cx, cy + 1.0 * u, u * 1.3, c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::rotate_point;

    fn home() -> Shell {
        let mut s = Shell::new(320, 480);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        settle(&mut s);
        s.render();
        s
    }
    fn settle(s: &mut Shell) { for _ in 0..400 { s.update(1.0 / 60.0); } }
    fn tap(s: &mut Shell, r: Rect) { s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); }
    fn opened() -> Shell {
        let mut s = home();
        s.open_qs();
        settle(&mut s);
        s.render();
        s
    }

    #[test]
    fn pulling_from_the_status_bar_opens_the_panel_and_a_short_pull_does_not() {
        let mut s = home();
        s.pointer_down(100.0, 4.0);
        s.pointer_move(100.0, 20.0);
        s.pointer_up(100.0, 40.0);
        settle(&mut s);
        assert!(!s.qs_is_open(), "puxada curta volta");
        s.pointer_down(100.0, 4.0);
        s.pointer_move(100.0, 150.0);
        assert!(s.qs.p.x > 0.0, "o painel acompanha o dedo");
        s.pointer_up(100.0, 250.0);
        settle(&mut s);
        assert!(s.qs_is_open() && s.qs.p.x > 0.99);
        // tocar na barra de status tambem abre
        let mut t = home();
        t.pointer_down(100.0, 4.0);
        t.pointer_up(100.0, 4.0);
        settle(&mut t);
        assert!(t.qs_is_open());
    }

    #[test]
    fn c276_painel_andando_com_o_fundo_guardado_desenha_os_mesmos_pixels() {
        for app in [None, Some(AppId::Settings)] {
            let mut s = home();
            if let Some(a) = app { s.open_app(a); settle(&mut s); }
            s.render();
            s.open_qs();
            let mut usados = 0;
            for k in 1..=12 {
                s.update(1.0 / 60.0);
                let com = s.render().px.clone();
                usados += s.qs.fundo.is_some() as u32;
                // o mesmo quadro, desenhando tudo
                s.qs.fundo = None;
                let p = core::mem::replace(&mut s.qs.fundo_p, s.qs.p.x);
                s.dirty = true;
                let sem = s.render().px.clone();
                assert!(com == sem, "app {app:?}, passo {k}: {} pixels diferentes", com.iter().zip(&sem).filter(|(a, b)| a != b).count());
                // volta ao estado do gesto, com o fundo de antes
                s.qs.fundo_p = p - 1.0;
                s.dirty = true;
                s.render();
            }
            assert!(usados > 8, "app {app:?}: o fundo guardado foi usado ({usados})");
            settle(&mut s);
            for _ in 0..2 { s.dirty = true; s.render(); }
            assert!(s.qs.fundo.is_none(), "parado não guarda a tela de baixo");
        }
    }

    #[test]
    fn tab_toggles_and_escape_closes_before_it_ever_locks() {
        let mut s = home();
        s.key(Key::Tab);
        settle(&mut s);
        assert!(s.qs_is_open());
        s.key(Key::Escape);
        settle(&mut s);
        assert!(!s.qs_is_open());
        assert_eq!(s.screen(), Screen::Home, "o Esc que fecha o painel nao bloqueia");
        s.key(Key::Escape);
        assert_eq!(s.screen(), Screen::Lock);
    }

    #[test]
    fn tapping_outside_the_card_or_dragging_it_up_closes_it() {
        let mut s = opened();
        let below = s.qs.hits.panel.unwrap();
        s.pointer_down(10.0, below.y + below.h + 20.0);
        s.pointer_up(10.0, below.y + below.h + 20.0);
        settle(&mut s);
        assert!(!s.qs_is_open());
        let mut s = opened();
        // o painel acompanha o dedo: soltar com ele abaixo de 65% aberto fecha (regra do original)
        let pn = s.qs.hits.panel.unwrap();
        let y0 = pn.y + pn.h - 6.0; // borda de baixo do cartão: longe dos controles
        s.pointer_down(160.0, y0);
        s.pointer_move(160.0, y0 - 220.0);
        s.pointer_up(160.0, y0 - 220.0);
        settle(&mut s);
        assert!(!s.qs_is_open(), "arrastar o painel para cima fecha");
        let mut s = opened();
        s.pointer_down(160.0, 200.0);
        s.pointer_move(160.0, 170.0);
        s.pointer_up(160.0, 170.0);
        settle(&mut s);
        assert!(s.qs_is_open(), "arrastar so um pouco devolve o painel (volta a abrir)");
    }

    #[test]
    fn wifi_tile_toggles_through_the_service_and_bluetooth_stays_honest() {
        let mut s = opened();
        let r = s.qs.hits.tiles[1];
        tap(&mut s, r);
        let t = s.toast_text().unwrap_or("");
        assert!(t.starts_with("Bluetooth") && t.contains("ainda não tem driver"), "{t}");
        s.wifi_state(netcore::proto::wifi::State { state: netcore::proto::wifi::S_OFF, ..Default::default() });
        let r = s.qs.hits.tiles[0];
        tap(&mut s, r);
        assert_eq!(s.take_wifi_request(), Some(crate::shell::WifiRequest::Enable));
        assert!(s.qs_is_open(), "o painel continua aberto");
    }

    #[test]
    fn brightness_slider_follows_the_pointer_and_never_goes_fully_dark() {
        let mut s = opened();
        let sl = s.qs.hits.slider.unwrap();
        s.pointer_down(sl.x + sl.w * 0.5, sl.cy());
        assert!((s.brightness() - 0.5).abs() < 0.01);
        s.pointer_move(sl.x - 500.0, sl.cy());
        assert_eq!(s.brightness(), MIN_BRIGHTNESS, "piso de 10%: a tela nunca apaga");
        s.pointer_move(sl.x + sl.w * 3.0, sl.cy() + 300.0);
        assert_eq!(s.brightness(), 1.0);
        s.pointer_up(sl.x + sl.w * 3.0, sl.cy());
        s.set_brightness(f32::NAN);
        assert_eq!(s.brightness(), 1.0);
        s.set_brightness(-3.0);
        assert_eq!(s.brightness(), MIN_BRIGHTNESS);
    }

    #[test]
    fn c3182_the_sensor_rotates_only_with_auto_on_and_the_tile_locks_it() {
        let mut s = opened();
        // sem sensor: o sensor nem é ouvido e o botão continua girando à mão
        s.sensor_rotation(1);
        assert_eq!(s.rotation(), 0, "sem sensor confirmado pela GUI, nada gira sozinho");
        s.set_rotation_sensor(true);
        assert!(s.auto_rotation(), "automática ligada por padrão");
        s.sensor_rotation(3);
        assert_eq!((s.rotation(), s.w, s.h), (3, 480, 320), "o sensor girou a tela");
        // o botão do painel trava (e mostra onde)
        s.render();
        let r = s.qs.hits.tiles[2];
        tap(&mut s, r);
        assert!(!s.auto_rotation());
        assert_eq!(s.take_auto_rotation_change(), Some(false), "a GUI grava a trava");
        assert_eq!(s.take_auto_rotation_change(), None);
        s.sensor_rotation(0);
        assert_eq!(s.rotation(), 3, "travada: o sensor não gira");
        // destravar vai direto para onde o sensor está
        s.render();
        let r = s.qs.hits.tiles[2];
        tap(&mut s, r);
        assert!(s.auto_rotation());
        assert_eq!(s.rotation(), 0, "destravou: girou para a orientação do sensor");
    }

    #[test]
    fn c3182_with_animation_on_the_shell_keeps_the_frame_from_before_the_turn() {
        let mut s = opened();
        s.render();
        assert!(s.take_rotation_snapshot().is_none());
        s.set_rotation(1);
        assert!(s.take_rotation_snapshot().is_none(), "sem animação: nada guardado (sem gastar memória)");
        s.set_rotation_animation(true);
        s.render();
        let before = s.canvas().px.clone();
        let (w0, h0) = (s.w, s.h);
        s.set_rotation(2);
        s.set_rotation(3);
        let (cv, rot) = s.take_rotation_snapshot().expect("quadro de antes");
        assert_eq!((cv.w, cv.h, rot), (w0, h0, 1), "o primeiro quadro de antes, com a rotação dele");
        assert_eq!(cv.px, before);
        assert!(s.take_rotation_snapshot().is_none());
        assert_eq!((s.w, s.h), (w0, h0), "rotação 3 tem o mesmo tamanho da 1");
        assert_eq!(s.render().px.len(), s.w * s.h);
    }

    #[test]
    fn rotation_tile_cycles_swaps_the_canvas_and_rotates_the_mouse() {
        let mut s = opened();
        assert_eq!((s.w, s.h, s.rotation()), (320, 480, 0));
        let r = s.qs.hits.tiles[2];
        tap(&mut s, r);
        s.render();
        assert_eq!((s.w, s.h, s.rotation()), (480, 320, 1), "90 graus troca largura e altura");
        assert_eq!(s.render().w, 480);
        // o mouse acompanha: para a direita na tela FISICA e para baixo... na logica, so conferimos o mapa
        s.ptr = (240.0, 160.0);
        s.pointer_move_rel(10.0, 0.0);
        assert_eq!(s.pointer(), (240.0, 150.0), "direita fisica = cima logico em 90");
        s.pointer_move_rel(0.0, 10.0);
        assert_eq!(s.pointer(), (250.0, 150.0), "baixo fisico = direita logica em 90");
        s.set_rotation(2);
        s.ptr = (100.0, 100.0);
        s.pointer_move_rel(5.0, 7.0);
        assert_eq!(s.pointer(), (95.0, 93.0));
        s.set_rotation(3);
        s.ptr = (100.0, 100.0);
        s.pointer_move_rel(5.0, 0.0);
        assert_eq!(s.pointer(), (100.0, 105.0), "270: direita fisica = baixo logico");
        s.set_rotation(7);
        assert_eq!(s.rotation(), 3);
        s.set_rotation(0);
        assert_eq!((s.w, s.h), (320, 480));
        // o mapa do mouse e o da imagem sao inversos: um ponto andando "para a direita" na tela fisica
        // tem de andar na mesma direcao fisica depois de passar por rotate_point
        let (pw, ph) = (320usize, 480usize);
        for rot in 1..4u8 {
            let (lw, lh) = if rot % 2 == 1 { (ph, pw) } else { (pw, ph) };
            let (x0, y0) = rotate_point(rot, 10, 10, pw, ph);
            // anda +1 logico no eixo que o mapa do mouse associa a "direita fisica"
            let (dx, dy): (i32, i32) = match rot { 1 => (0, -1), 2 => (-1, 0), _ => (0, 1) };
            let (x1, y1) = rotate_point(rot, (10 + dx) as usize, (10 + dy) as usize, pw, ph);
            assert_eq!((x1 as i32 - x0 as i32, y1 as i32 - y0 as i32), (1, 0), "rot {rot} (canvas {lw}x{lh})");
        }
    }

    #[test]
    fn round_lock_button_locks_and_closes_the_panel() {
        let mut s = opened();
        let r = s.qs.hits.lock.unwrap();
        tap(&mut s, r);
        assert_eq!(s.screen(), Screen::Lock);
        assert!(!s.qs_is_open());
    }

    #[test]
    fn lock_tile_locks_and_closes_the_panel() {
        let mut s = opened();
        let r = s.qs.hits.tiles[3];
        tap(&mut s, r);
        assert_eq!(s.screen(), Screen::Lock);
        assert!(!s.qs_is_open());
        settle(&mut s); // o painel recolhe animado, junto com a tela de bloqueio descendo
        s.render();
        assert!(s.qs.hits.tiles.is_empty(), "painel fechado nao deixa areas de toque");
    }

    #[test]
    fn power_menu_works_from_the_keyboard_and_enter_alone_never_shuts_down() {
        let mut s = home();
        s.key(Key::Tab);
        settle(&mut s);
        assert!(s.qs_is_open());
        s.key(Key::Enter);
        settle(&mut s);
        assert!(s.power_menu_open() && !s.qs_is_open(), "Enter no painel abre o menu Energia");
        s.render();
        s.key(Key::Enter); // foco em Cancelar
        settle(&mut s);
        assert!(!s.power_menu_open());
        assert_eq!(s.take_power_action(), None, "Enter sozinho so cancela");
        s.power_menu_show();
        settle(&mut s);
        s.key(Key::Down); // Cancelar -> Desligar
        s.key(Key::Down); // -> Reiniciar
        s.key(Key::Enter);
        for _ in 0..4 { settle(&mut s); }
        assert_eq!(s.take_power_action(), Some(PowerAction::Reboot));
    }

    #[test]
    fn power_menu_confirms_before_acting_and_cancel_does_nothing() {
        let mut s = opened();
        let r = s.qs.hits.tiles[5];
        tap(&mut s, r); // tile Desligar
        settle(&mut s);
        s.render();
        assert!(s.power_menu_open() && !s.qs_is_open(), "pede confirmacao em vez de desligar direto");
        assert_eq!(s.take_power_action(), None);
        let cancel = s.qs.power_hits.iter().find(|(_, a)| *a == 2).unwrap().0;
        tap(&mut s, cancel);
        settle(&mut s);
        assert!(!s.power_menu_open());
        assert_eq!(s.take_power_action(), None, "cancelar nao faz nada");

        for (idx, want) in [(0u8, PowerAction::Shutdown), (1, PowerAction::Reboot)] {
            let mut s = opened();
            let pb = s.qs.hits.power.unwrap();
            tap(&mut s, pb); // botao de energia do cabecalho
            settle(&mut s);
            s.render();
            let b = s.qs.power_hits.iter().find(|(_, a)| *a == idx).unwrap().0;
            tap(&mut s, b);
            assert_eq!(s.take_power_action(), None, "ainda mostra a despedida");
            for _ in 0..6 { s.update(0.05); } // 0,3 s (o dt de cada update e limitado a 0,1 s)
            assert_eq!(s.take_power_action(), None);
            s.render(); // a despedida desenha sem panico
            for _ in 0..12 { s.update(0.05); }
            assert_eq!(s.take_power_action(), Some(want));
            assert_eq!(s.take_power_action(), None, "a acao e entregue uma vez so");
        }
    }

    #[test]
    fn tapping_outside_the_power_card_dismisses_it_and_keys_are_swallowed_while_leaving() {
        let mut s = opened();
        let pb = s.qs.hits.power.unwrap();
        tap(&mut s, pb);
        settle(&mut s);
        s.render();
        s.pointer_down(2.0, 2.0);
        s.pointer_up(2.0, 2.0);
        settle(&mut s);
        assert!(!s.power_menu_open());
        // durante a despedida nenhuma tecla muda o estado
        let mut s = opened();
        s.qs.pending = Some((PowerAction::Reboot, 0.5));
        s.key(Key::Escape);
        assert_eq!(s.screen(), Screen::Home);
        assert!(s.qs.pending.is_some());
    }

    #[test]
    fn rendering_the_panel_is_safe_at_every_rotation_and_size() {
        for (w, h) in [(64, 64), (200, 120), (320, 480), (1024, 768)] {
            for rot in 0..4u8 {
                let mut s = Shell::new(w, h);
                s.set_unix_time(1_793_795_415);
                s.key(Key::Enter);
                settle(&mut s);
                s.set_rotation(rot);
                s.open_qs();
                for _ in 0..30 { s.update(1.0 / 60.0); s.render(); }
                s.key(Key::Escape);
                s.power_menu_show();
                for _ in 0..30 { s.update(1.0 / 60.0); s.render(); }
                s.qs.pending = Some((PowerAction::Shutdown, 0.4));
                s.render();
            }
        }
    }

    #[test]
    fn panel_pixels_actually_change_the_frame() {
        // o padrão agora é o fundo preto (não dá para escurecer): usa um papel de parede colorido
        let mut s = home();
        s.set_wallpaper(0);
        let closed: u64 = s.render().px.iter().map(|&p| p as u64).sum();
        s.open_qs();
        settle(&mut s);
        let open: u64 = s.render().px.iter().map(|&p| p as u64).sum();
        assert_ne!(closed, open);
        // o painel escurece o fundo (0,65 de escuridao)
        let (w, h) = (s.w, s.h);
        let corner = s.render().px[(h - 1) * w + w - 1];
        let mut t = home();
        t.set_wallpaper(0);
        let base = t.render().px[(h - 1) * w + w - 1];
        assert!(((corner >> 8) & 255) < ((base >> 8) & 255), "fundo escurecido pelo painel");
    }
}
