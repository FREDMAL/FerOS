//! Janelas dos apps, abas da tela inicial e seletor de apps abertos, portados do shell original.
//!
//! * Tocar num ícone abre o app em uma janela que CRESCE do ícone até a tela cheia (curva `APP_LAUNCH`);
//!   minimizar/fechar faz o caminho inverso.
//! * Dentro do app: cabeçalho com **voltar** (minimiza) e **X** (fecha); **arrinha** embaixo — puxar para cima
//!   minimiza com o dedo arrastando a janela; puxar da borda esquerda também volta.
//! * Tela inicial em 3 abas (deslizar para os lados): **esquerda** = Hoje, **meio** = apps, **direita** = apps
//!   abertos (cartões com X e "Fechar todos").
//! * O CONTEÚDO dos apps ainda é um aviso honesto (só o Relógio mostra algo de verdade): os apps do shell original
//!   não foram portados para o Fer.
use super::*;

/// Teto de segurança (o seletor de apps abertos mostra até isto). O limite de verdade é a carga do sistema:
/// ver `Shell::win_room`.
pub(super) const MAX_WINS: usize = 24;
/// Memória que se reserva para cada app novo (estado do app, imagens, prévias), em KiB.
pub(super) const APP_RESERVE_KIB: u32 = 8 * 1024;
/// Trabalho por volta do laço principal (sem a espera) acima do qual o sistema está pesado, em ms (~22 quadros/s).
pub(super) const BUSY_LIMIT_MS: f32 = 45.0;

/// Por que não dá para abrir mais um app agora.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinRoom { Ok, Memory, Cpu, Cap }

pub(super) struct Win {
    pub id: u32,
    pub app: AppId,
    /// 0 = minimizada (ícone), 1 = tela cheia.
    pub t: Spring,
    /// De onde a janela cresce (ícone ou cartão).
    pub from: Rect,
    pub closing: bool,
    /// Ordem de foco mais recente; usada pelo seletor sem alterar sua apresentação.
    pub focus_order: u64,
    /// Miniatura renderizada do conteúdo real da janela; é atualizada quando o app volta ao primeiro plano.
    pub preview: Option<Canvas>,
}

/// Transição entre duas janelas abertas. `direction` é o sentido do dedo (+1 direita, -1 esquerda).
pub(super) struct WindowSwipe {
    pub from: u32,
    pub to: u32,
    pub direction: i8,
    pub offset: Spring,
    pub committing: bool,
    pub released: bool,
    /// C3.157: ao fechar pelo X, a janela de origem sai pela lateral e e removida ao fim da transicao.
    pub close_from: bool,
}

pub(super) struct WinState {
    pub wins: Vec<Win>,
    pub fg: Option<u32>,
    next_id: u32,
    next_focus_order: u64,
    /// 0 = Hoje (esquerda), 1 = apps (meio), 2 = apps abertos (direita).
    pub pane: Spring,
    scratch: Option<Canvas>,
    /// (cartão, botão X, id) e botão "Fechar todos" — só valem quando a aba do seletor está parada.
    pub cards: Vec<(Rect, Rect, u32)>,
    pub close_all: Option<Rect>,
    /// C3.122: rolagem vertical da lista de aplicativos abertos (px), velocidade do arremesso e limite do último desenho.
    pub sw_scroll: f32,
    pub sw_v: f32,
    pub sw_max: f32,
    /// Janela que estava em primeiro plano antes do bloqueio; restaurada ao desbloquear.
    pub resume_after_unlock: Option<u32>,
    /// Aba de origem da janela antes do bloqueio (1 = apps, 2 = apps abertos).
    pub resume_pane: u8,
    /// C3.154: transição horizontal entre duas janelas existentes.
    pub swipe: Option<WindowSwipe>,
    pub swipe_a: Option<Canvas>,
    pub swipe_b: Option<Canvas>,
    /// C3.157: fila sequencial acionada pelo comando Fechar todos.
    pub close_all_pending: bool,
}

impl WinState {
    pub fn new() -> WinState {
        WinState { wins: Vec::new(), fg: None, next_id: 1, next_focus_order: 1, pane: Spring::new(1.0, 230.0, 26.0), scratch: None, cards: Vec::new(), close_all: None, sw_scroll: 0.0, sw_v: 0.0, sw_max: 0.0, resume_after_unlock: None, resume_pane: 1, swipe: None, swipe_a: None, swipe_b: None, close_all_pending: false }
    }
}

/// Retângulos fixos do app em tela cheia (para a escala `u`).
struct Chrome { header: Rect, back: Rect, close: Rect, kbd: Rect }
/// (cabeçalho, ícone do teclado, X) — para testes de outros módulos.
#[cfg(test)]
pub(super) fn chrome_rects(w: f32, u: f32) -> (Rect, Rect, Rect) { let c = chrome(w, u); (c.header, c.kbd, c.close) }
pub(super) fn body_rect(w: f32, h: f32, u: f32) -> Rect {
    let c = chrome(w, u);
    let top = c.header.y + c.header.h + 1.0;
    Rect::new(0.0, top, w, h - top)
}
fn chrome(w: f32, u: f32) -> Chrome {
    let sh = 34.0 * u;
    Chrome { header: Rect::new(0.0, sh, w, 48.0 * u), back: Rect::new(0.0, sh, 70.0 * u, 48.0 * u), close: Rect::new(w - 70.0 * u, sh, 70.0 * u, 48.0 * u), kbd: Rect::new(w - 132.0 * u, sh, 62.0 * u, 48.0 * u) }
}

/// Desenha o app inteiro (cabeçalho, conteúdo e arrinha) em `cv`, que tem o tamanho da tela.
fn draw_app(cv: &mut Canvas, fonts: &mut Fonts, civil: &Civil, u: f32, kbd_on: bool, app: AppId, st: &SettingsState, lv: &settings::Live, fs: &FilesState, br: &BrowserState, pf: &PerfData, tx: &TextState, alarm: bool, mu: &MusicState, volume: f32, ph: &super::photos::PhotoState, vs: &super::video::VideoState, vd: &super::vids::VidsState, time: f32, installed_apps: &[InstalledApp], ins: &super::installer::InstallerUi, calc: &super::calc::CalcState) {
    let (w, h) = (cv.w as f32, cv.h as f32);
    cv.set_clip(None);
    cv.fill(rgb(0x0b, 0x0b, 0x0e));
    let c = chrome(w, u);
    let sh = c.header.y;
    cv.rrect(Rect::new(0.0, 0.0, w, sh + c.header.h), 0.0, Paint::VGrad(rgb(0x14, 0x14, 0x18), rgb(0x1c, 0x1c, 0x22)), 1.0);
    if crate::theme::ferstyle() {
        // C32: FerStyle: botões redondos (cinza volta, vermelho fecha) e a faixa de arco-íris embaixo do cabeçalho
        super::rainbow_line(cv, Rect::new(0.0, sh + c.header.h - 1.0 * u, w, 2.0 * u));
        super::round_button(cv, 30.0 * u, c.header.cy(), 13.0 * u, crate::theme::fs::MID_GRAY, 2, u);
        super::round_button(cv, w - 32.0 * u, c.header.cy(), 13.0 * u, crate::theme::fs::RED, 1, u);
    } else {
    cv.line(0.0, sh + c.header.h, w, sh + c.header.h, 1.0, argb(40, 255, 255, 255));
    let (bx, by) = (30.0 * u, c.header.cy());
    cv.polyline(&[(bx + 5.0 * u, by - 9.0 * u), (bx - 4.0 * u, by), (bx + 5.0 * u, by + 9.0 * u)], 2.6 * u, TEXT);
    let (cx, cy, k) = (w - 32.0 * u, c.header.cy(), 7.0 * u);
    cv.line(cx - k, cy - k, cx + k, cy + k, 2.4 * u, TEXT);
    cv.line(cx + k, cy - k, cx - k, cy + k, 2.4 * u, TEXT);
    }
    super::osk::icon(cv, c.kbd.cx(), c.kbd.cy(), u, kbd_on);
    cv.text(fonts, Weight::Semi, 18.0 * u, info(app).name, w * 0.5, c.header.y + 13.0 * u, Align::Center, TEXT);
    let body = Rect::new(0.0, sh + c.header.h + 1.0, w, h - sh - c.header.h - 1.0);
    cv.clip_intersect(body);
    let mid = body.y + body.h * 0.38;
    if app == AppId::Settings {
        settings::draw(cv, fonts, u, body, st, lv);
    } else if app == AppId::Files && fs.remote.on {
        super::filesremote::draw(cv, fonts, u, body, &fs.remote);
    } else if app == AppId::Files {
        files::draw(cv, fonts, u, body, fs);
    } else if app == AppId::Music {
        music::draw(cv, fonts, u, body, mu, volume);
    } else if app == AppId::Gallery && ph.remote.on {
        super::mediaremote::draw_photos(cv, fonts, u, body, &ph.remote);
    } else if app == AppId::Gallery {
        super::photos::draw(cv, fonts, u, body, ph);
    } else if app == AppId::Notes {
        text::draw(cv, fonts, u, body, tx);
    } else if app == AppId::Web {
        browser::draw(cv, fonts, u, body, br, mu, vs);
    } else if app == AppId::Tasks {
        perf::draw(cv, fonts, u, body, pf);
    } else if app == AppId::Clock {
        clock::draw(cv, fonts, u, body, civil, alarm);
    } else if app == AppId::Calc {
        super::calc::draw(cv, fonts, u, body, calc);
    } else if app == AppId::Videos && vd.remote.on && !vd.player {
        super::mediaremote::draw_vids(cv, fonts, u, body, &vd.remote);
    } else if app == AppId::Videos {
        super::vids::draw(cv, fonts, u, body, vd, vs, volume, time);
    } else if app == AppId::Installer {
        // C17: Instalador (Instalar no modo live, Atualizar sempre); a lista de pacotes .fer (C3.160) fica na aba
        // Atualizar, pelo draw_installed_apps
        super::installer::draw(cv, fonts, u, body, ins, installed_apps, time);
    } else {
        let ic = IconCtx { hour: civil.hour as f32, min: civil.min as f32, sec: civil.sec as f32, day: civil.day, wday: WD_ABBR[civil.wday % 7] };
        let s = 96.0 * u;
        draw_icon(cv, fonts, app, Rect::new(w * 0.5 - s * 0.5, mid - s, s, s), 1.0, 0.0, &ic);
        cv.text(fonts, Weight::Light, 30.0 * u, info(app).name, w * 0.5, mid + 24.0 * u, Align::Center, TEXT);
        cv.text(fonts, Weight::Regular, 16.0 * u, "Este app ainda não foi portado para o Fer.", w * 0.5, mid + 72.0 * u, Align::Center, DIM);
        cv.text(fonts, Weight::Regular, 14.0 * u, "A janela, o voltar, o X e a arrinha já funcionam.", w * 0.5, mid + 98.0 * u, Align::Center, rgb(0x6c, 0x6c, 0x78));
    }
    cv.set_clip(None);
    cv.rrect(Rect::new(w * 0.5 - 52.0 * u, h - 12.0 * u, 104.0 * u, 4.5 * u), 2.25 * u, Paint::Solid(WHITE), 0.55);
}

pub(super) fn draw_installed_apps(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, apps: &[InstalledApp]) {
    cv.text(fonts, Weight::Light, 25.0 * u, "Gerenciador de aplicativos", body.x + 20.0 * u, body.y + 28.0 * u, Align::Left, TEXT);
    cv.text(fonts, Weight::Regular, 13.0 * u, &alloc::format!("{} pacote(s) instalados em /apps", apps.len()), body.x + 20.0 * u, body.y + 58.0 * u, Align::Left, DIM);
    let top = body.y + 82.0 * u;
    let row_h = 62.0 * u;
    let visible = ((body.h - 94.0 * u).max(0.0) / row_h).floor() as usize;
    for (i, app) in apps.iter().take(visible).enumerate() {
        let y = top + i as f32 * row_h;
        let r = Rect::new(body.x + 14.0 * u, y, body.w - 28.0 * u, 54.0 * u);
        cv.rrect(r, 12.0 * u, Paint::Solid(rgb(0x1b, 0x1d, 0x25)), 1.0);
        cv.rrect_stroke(r, 12.0 * u, 1.0, argb(35, 255, 255, 255));
        cv.text(fonts, Weight::Semi, 18.0 * u, &app.icon, r.x + 24.0 * u, r.y + 14.0 * u, Align::Left, TEXT);
        let name = fonts.fit(Weight::Semi, 14.0 * u, &app.name, r.w - 115.0 * u);
        cv.text(fonts, Weight::Semi, 14.0 * u, &name, r.x + 52.0 * u, r.y + 8.0 * u, Align::Left, TEXT);
        let meta = alloc::format!("v{} · {}", app.version, if app.running { "Em execução" } else { "Instalado" });
        cv.text(fonts, Weight::Regular, 11.0 * u, &meta, r.x + 52.0 * u, r.y + 27.0 * u, Align::Left, if app.running { rgb(0x74, 0xd9, 0xa8) } else { DIM });
        if let Some(title) = app.runtime_title.as_ref() {
            let title = fonts.fit(Weight::Regular, 9.0 * u, title, r.w - 128.0 * u);
            cv.text(fonts, Weight::Regular, 9.0 * u, &title, r.x + 52.0 * u, r.y + 43.0 * u, Align::Left, rgb(0xa9, 0xb9, 0xd2));
        }
        cv.text(fonts, Weight::Regular, 11.0 * u, "Abrir ›", r.x + r.w - 14.0 * u, r.y + 20.0 * u, Align::Right, ACCENT);
    }
    if apps.is_empty() {
        cv.text(fonts, Weight::Regular, 15.0 * u, "Nenhum pacote .fer encontrado em /apps", body.cx(), top + 36.0 * u, Align::Center, DIM);
        cv.text(fonts, Weight::Regular, 12.0 * u, "Copie os pacotes para /apps e reinicie a lista", body.cx(), top + 62.0 * u, Align::Center, DIM);
    } else if apps.len() > visible {
        cv.text(fonts, Weight::Regular, 11.0 * u, &alloc::format!("Mostrando {} de {} — lista completa em /downloads/apps.txt", visible, apps.len()), body.cx(), body.y + body.h - 12.0 * u, Align::Center, DIM);
    }
}

impl Shell {
    // ───────────── estado público ─────────────
    pub fn windows_open(&self) -> usize { self.win.wins.iter().filter(|w| !w.closing).count() }

    /// Dá para abrir mais um app? Decide pela carga REAL que o laço principal mede (`set_perf`): memória livre no heap
    /// (reserva `APP_RESERVE_KIB` + folga de 1/16 do total) e trabalho por volta (`BUSY_LIMIT_MS`), com o teto de
    /// segurança `MAX_WINS`. Sem medições ainda (logo no boot), só o teto vale.
    pub fn win_room(&self) -> WinRoom {
        let n = self.win.wins.iter().filter(|w| !w.closing).count();
        if n >= MAX_WINS { return WinRoom::Cap; }
        let p = &self.perf;
        if p.heap_limit_kib > 0 {
            let free = p.heap_limit_kib.saturating_sub(p.heap_kib);
            if free < APP_RESERVE_KIB + p.heap_limit_kib / 16 { return WinRoom::Memory; }
        }
        // C3.108: o vídeo tocando ocupa de propósito o tempo livre de cada volta; não é motivo para recusar um app
        let busy = (p.cycle_ms - p.sleep_ms - p.video_ms).max(0.0);
        if n >= 2 && p.cycle_ms > 0.0 && busy > BUSY_LIMIT_MS { return WinRoom::Cpu; }
        WinRoom::Ok
    }
    /// Quantos apps ainda cabem pela memória (estimativa) e pelo teto; não altera o shell.
    pub fn window_capacity_remaining(&self) -> usize {
        let n = self.win.wins.iter().filter(|w| !w.closing).count();
        let cap = MAX_WINS.saturating_sub(n);
        if self.win_room() != WinRoom::Ok { return 0; }
        let p = &self.perf;
        if p.heap_limit_kib == 0 { return cap; }
        let free = p.heap_limit_kib.saturating_sub(p.heap_kib).saturating_sub(p.heap_limit_kib / 16);
        cap.min((free / APP_RESERVE_KIB) as usize)
    }

    /// Informa se o sistema não aceita mais um app agora; não altera o shell.
    pub fn window_limit_reached(&self) -> bool {
        self.win_room() != WinRoom::Ok
    }
    fn room_text(r: WinRoom) -> &'static str {
        match r {
            WinRoom::Memory => "Pouca memória livre: feche um app para abrir outro",
            WinRoom::Cpu => "O sistema está pesado: feche um app para abrir outro",
            WinRoom::Cap => "Limite de segurança de apps abertos: feche um para abrir outro",
            WinRoom::Ok => "",
        }
    }
    pub fn foreground(&self) -> Option<AppId> { self.win_fg_index().map(|i| self.win.wins[i].app) }

    /// Lista os aplicativos com janela aberta, do mais recente para o mais antigo.
    /// Não altera a ordem visual da tela inicial nem cria uma barra de tarefas nova.
    pub fn open_windows(&self) -> Vec<AppId> {
        let mut windows: Vec<&Win> = self.win.wins.iter().filter(|w| !w.closing).collect();
        windows.sort_by_key(|w| core::cmp::Reverse(w.focus_order));
        windows.into_iter().map(|w| w.app).collect()
    }

    /// Alterna o foco entre janelas existentes, em ordem de uso recente.
    /// `direction` negativo volta para a janela anterior; positivo avança.
    /// Não cria componentes visuais nem altera o layout do shell.
    pub fn cycle_window(&mut self, direction: i8) -> bool {
        let mut order: Vec<(u64, AppId)> = self.win.wins.iter()
            .filter(|w| !w.closing)
            .map(|w| (w.focus_order, w.app)).collect();
        if order.len() < 2 { return false; }
        order.sort_by_key(|entry| entry.0);
        let current = self.foreground();
        let current_index = current.and_then(|app| order.iter().position(|entry| entry.1 == app));
        let next_index = match current_index {
            Some(i) if direction < 0 => (i + order.len() - 1) % order.len(),
            Some(i) => (i + 1) % order.len(),
            None if direction < 0 => order.len() - 1,
            None => 0,
        };
        self.activate_window(order[next_index].1)
    }

    /// Restaura a janela minimizada usada mais recentemente.
    pub fn restore_last_window(&mut self) -> bool {
        if self.foreground().is_some() { return false; }
        let app = self.win.wins.iter().filter(|w| !w.closing && w.t.target < 0.5)
            .max_by_key(|w| w.focus_order).map(|w| w.app);
        app.is_some_and(|app| self.activate_window(app))
    }

    /// Ativa uma janela existente pelo aplicativo. As demais são minimizadas
    /// pela mesma regra do shell Fer; o estado interno do app é preservado.
    /// Abre um app (como tocar no ícone): a janela cresce do meio da tela.
    pub fn open_app(&mut self, app: AppId) {
        let (w, h) = (self.w as f32, self.h as f32);
        self.win_open(app, Rect::new(w * 0.5 - 30.0, h * 0.5 - 30.0, 60.0, 60.0));
    }
    pub fn activate_window(&mut self, app: AppId) -> bool {
        let Some(i) = self.win.wins.iter().position(|w| w.app == app && !w.closing) else { return false };
        let id = self.win.wins[i].id;
        let order = self.win.next_focus_order;
        self.win.next_focus_order = self.win.next_focus_order.wrapping_add(1).max(1);
        self.win.wins[i].focus_order = order;
        self.win.wins[i].t.animate_motion(1.0, fluent::APP_LAUNCH);
        for w in self.win.wins.iter_mut().filter(|w| w.id != id && !w.closing && w.t.target > 0.5) {
            w.t.animate_motion(0.0, fluent::APP_LAUNCH);
        }
        self.win.fg = Some(id);
        // Não force a aba central: se a ativação veio do seletor de abertos (pane 2),
        // mantenha-a atrás da janela. Ao minimizar/voltar, o usuário continua no seletor.
        self.dirty = true;
        true
    }

    /// Minimiza uma janela sem encerrá-la nem alterar seus dados.
    pub fn minimize_window(&mut self, app: AppId) -> bool {
        let Some(i) = self.win.wins.iter().position(|w| w.app == app && !w.closing) else { return false };
        let id = self.win.wins[i].id;
        self.win.wins[i].t.animate_motion(0.0, fluent::APP_LAUNCH);
        if self.win.fg == Some(id) { self.win.fg = None; }
        self.dirty = true;
        true
    }

    /// Fecha uma janela existente usando a rotina normal de fechamento do shell.
    pub fn close_window(&mut self, app: AppId) -> bool {
        let Some(id) = self.win.wins.iter().find(|w| w.app == app && !w.closing).map(|w| w.id) else { return false };
        self.win_close(id);
        true
    }

    /// Snapshot compacto e versionado da sessão do desktop. Persiste apenas a estrutura
    /// das janelas (apps abertos, foco e aba), nunca ponteiros, previews ou estado transitório.
    pub fn desktop_session_snapshot(&self) -> alloc::string::String {
        use alloc::string::String;
        let mut out = String::from("FERDESK/1\n");
        let pane = if self.screen == Screen::Lock { self.win.resume_pane } else { self.pane() };
        out.push_str(&alloc::format!("pane={}\n", pane));
        let active = self.foreground().or_else(|| self.win.resume_after_unlock.and_then(|id| self.win.wins.iter().find(|w| w.id == id).map(|w| w.app)));
        let fg = active.and_then(|app| crate::icons::APPS.iter().position(|a| a.id == app));
        out.push_str(&alloc::format!("foreground={}\n", fg.map_or(-1i32, |i| i as i32)));
        out.push_str("windows=");
        let mut ordered: Vec<&Win> = self.win.wins.iter().filter(|w| !w.closing).collect();
        ordered.sort_by_key(|w| w.focus_order);
        let mut first = true;
        for w in ordered {
            let Some(index) = crate::icons::APPS.iter().position(|a| a.id == w.app) else { continue };
            if !first { out.push(','); }
            first = false;
            out.push_str(&alloc::format!("{}", index));
        }
        out.push('\n');
        out
    }

    /// Restaura uma sessão validada enquanto a tela de bloqueio permanece visível.
    /// Os apps são recriados minimizados; o app em primeiro plano e a aba são retomados
    /// somente no desbloqueio, evitando exibir conteúdo antes da autenticação.
    pub fn restore_desktop_session(&mut self, data: &str) -> bool {
        let mut lines = data.lines();
        if lines.next() != Some("FERDESK/1") { return false; }
        let mut pane = 1u8;
        let mut foreground: Option<usize> = None;
        let mut windows: Vec<usize> = Vec::new();
        for line in lines {
            if let Some(v) = line.strip_prefix("pane=") {
                if let Ok(n) = v.parse::<u8>() { if n <= 2 { pane = n; } }
            } else if let Some(v) = line.strip_prefix("foreground=") {
                foreground = v.parse::<i32>().ok().filter(|n| *n >= 0).map(|n| n as usize);
            } else if let Some(v) = line.strip_prefix("windows=") {
                for part in v.split(',').take(MAX_WINS) {
                    if let Ok(n) = part.parse::<usize>() {
                        if n < crate::icons::APPS.len() && !windows.contains(&n) { windows.push(n); }
                    }
                }
            }
        }
        if windows.is_empty() {
            self.win.resume_pane = pane;
            self.win.pane.snap(pane as f32);
            return true;
        }
        let (w, h) = (self.w as f32, self.h as f32);
        let from = Rect::new(w * 0.5 - 30.0, h * 0.5 - 30.0, 60.0, 60.0);
        for index in windows {
            let app = crate::icons::APPS[index].id;
            self.win_open(app, from);
            if let Some(win) = self.win.wins.iter_mut().find(|win| win.app == app && !win.closing) { win.t.snap(0.0); }
        }
        let active = foreground.and_then(|index| crate::icons::APPS.get(index).map(|a| a.id))
            .and_then(|app| self.win.wins.iter().find(|win| win.app == app && !win.closing).map(|win| win.id));
        self.win.fg = active;
        self.win.resume_after_unlock = active;
        self.win.resume_pane = pane;
        self.win.pane.snap(pane as f32);
        self.dirty = true;
        true
    }

    /// 0 = Hoje, 1 = apps, 2 = apps abertos (valor alvo da aba).
    pub fn pane(&self) -> u8 { self.win.pane.target.round().clamp(0.0, 2.0) as u8 }
    pub(super) fn win_busy(&self) -> bool { !self.win.pane.settled() || self.win.wins.iter().any(|w| !w.t.settled()) }

    pub(super) fn win_fg_index(&self) -> Option<usize> {
        let id = self.win.fg?;
        self.win.wins.iter().position(|w| w.id == id && !w.closing)
    }
    pub(super) fn win_app_active(&self) -> bool { self.win.fg.is_some() }
    /// C22.9: a janela da frente está aberta em tela cheia e parada: ela cobre a tela inteira (o `draw_app` pinta tudo).
    pub(super) fn win_covers_screen(&self) -> bool {
        if self.win.swipe.is_some() { return false; }
        let Some(i) = self.win_fg_index() else { return false };
        let wn = &self.win.wins[i];
        (wn.t.x.clamp(0.0, 1.05) - 1.0).abs() < 0.002 && wn.t.target >= 0.5
    }

    // ───────────── ações ─────────────
    pub(super) fn win_open(&mut self, app: AppId, from: Rect) {
        // C30: ícone de um pacote .fer (GRID8): o processo é iniciado pelo laço principal; a janela é a dele
        if let Some(path) = crate::icons::fer_package(app) {
            let _ = from;
            self.app_launch_request = Some(path.into());
            self.sound(Sound::AppOpen);
            self.dirty = true;
            return;
        }
        // Nunca descarte uma janela existente apenas para abrir outra: isso poderia
        // perder o estado de um app. Reabrir um app existente continua permitido.
        let already_open = self.win.wins.iter().any(|w| w.app == app && !w.closing);
        let room = self.win_room();
        if !already_open && room != WinRoom::Ok {
            self.say(Self::room_text(room).into());
            self.sound(Sound::Click);
            self.dirty = true;
            return;
        }
        self.search_focus = false;
        let id = if let Some(w) = self.win.wins.iter_mut().find(|w| w.app == app && !w.closing) {
            w.from = from;
            w.t.snap(0.0);
            w.t.animate_motion(1.0, fluent::APP_LAUNCH);
            w.id
        } else {
            let id = self.win.next_id;
            self.win.next_id += 1;
            let mut t = Spring::new(0.0, 230.0, 24.0);
            t.animate_motion(1.0, fluent::APP_LAUNCH);
            let focus_order = self.win.next_focus_order;
            self.win.next_focus_order = self.win.next_focus_order.wrapping_add(1).max(1);
            self.win.wins.push(Win { id, app, t, from, closing: false, focus_order, preview: None });
            id
        };
        // regra do sistema: o app que abre (música/foto aberta pelo Arquivos, por exemplo) **minimiza todos os outros**; ao fechar o filho
        // volta-se à tela inicial, e o pai fica como ícone no seletor em vez de ficar congelado em tela cheia atrás
        // Multitarefa de desktop: ocultar/minimizar uma janela nao encerra o audio.
        // A reproducao e interrompida apenas por pausa explicita, falha do driver ou fechamento do player.
        for w in self.win.wins.iter_mut().filter(|w| w.id != id && !w.closing && w.t.target > 0.5) {
            w.t.animate_motion(0.0, fluent::APP_LAUNCH);
        }
        let focus_order = self.win.next_focus_order;
        self.win.next_focus_order = self.win.next_focus_order.wrapping_add(1).max(1);
        if let Some(window) = self.win.wins.iter_mut().find(|w| w.id == id) { window.focus_order = focus_order; }
        self.win.fg = Some(id);
        if app == AppId::Files { self.files_on_open(); }
        if app == AppId::Settings { self.settings_prepare(); }
        self.sound(Sound::AppOpen);
        self.dirty = true;
    }

    pub(super) fn win_minimize(&mut self) {
        self.files_cancel_ui();
        // Minimizar o player preserva a reproducao em segundo plano (comportamento de desktop).
        if let Some(i) = self.win_fg_index() { self.win.wins[i].t.animate_motion(0.0, fluent::APP_LAUNCH); self.sound(Sound::AppClose); }
        self.win.fg = None;
        self.dirty = true;
    }

    /// Regra do **X do cabeçalho**: em app com várias abas (Texto, Navegador) fecha **uma aba por vez**; quando sobra só a última, o X
    /// fecha a janela (e a última aba junto). A **setinha** (voltar) só minimiza, sem fechar nada.
    pub(super) fn win_close_step(&mut self) {
        let Some(id) = self.win.fg else { return };
        match self.foreground() {
            Some(AppId::Notes) if self.text.docs.len() > 1 => {
                let c = self.text.cur.min(self.text.docs.len() - 1);
                self.text.docs.remove(c);
                self.text.cur = c.min(self.text.docs.len() - 1);
                self.sound(Sound::AppClose);
                self.dirty = true;
            }
            Some(AppId::Web) if self.web_remote() => self.web_close_step(),
            Some(AppId::Files) if self.files_remote() => self.files_close_step(),
            Some(AppId::Web) if self.browser.tabs.len() > 1 => {
                let c = self.browser.cur;
                self.browser.close_tab(c);
                self.sound(Sound::AppClose);
                self.dirty = true;
            }
            Some(AppId::Notes) => { self.text.docs.clear(); self.text.cur = 0; self.win_close(id); }
            _ => self.win_close(id),
        }
    }

    /// C17: fecha a janela da frente (o "Concluir" do Instalador).
    pub(super) fn win_close_foreground(&mut self) { if let Some(id) = self.win.fg { self.win_close(id); } }

    pub(super) fn win_close(&mut self, id: u32) {
        self.files_cancel_ui();
        let Some(app) = self.win.wins.iter().find(|w| w.id == id).map(|w| w.app) else { return };
        if app == AppId::Music { self.music_stop(); } // fechar o player pausa a musica
        if app == AppId::Videos { self.vids_leave_player(); } // fechar Videos para o filme
        if self.win.fg == Some(id) {
            // C3.157: o X fecha somente a janela atual. A proxima janela aberta entra pela
            // lateral oposta, enquanto a atual e arrastada para fora; nao ha salto para a home.
            let next = self.win.wins.iter()
                .filter(|w| w.id != id && !w.closing)
                .max_by_key(|w| w.focus_order)
                .map(|w| w.id);
            if let Some(to) = next {
                self.pause_media_for_swipe_away(app);
                let mut offset = Spring::new(0.0, 220.0, 28.0);
                offset.animate_motion(-(self.w as f32), fluent::APP_LAUNCH);
                self.win.swipe = Some(WindowSwipe { from: id, to, direction: -1, offset, committing: true, released: true, close_from: true });
            } else if let Some(i) = self.win.wins.iter().position(|w| w.id == id) {
                self.win.wins[i].closing = true;
                self.win.wins[i].t.animate_motion(0.0, fluent::APP_LAUNCH);
                self.win.fg = None;
            }
        } else if let Some(i) = self.win.wins.iter().position(|w| w.id == id) {
            self.win.wins.remove(i);
        }
        self.sound(Sound::AppClose);
        self.dirty = true;
    }

    /// Bloqueio: os apps continuam abertos (aparecem no seletor), mas nenhum fica em primeiro plano.
    pub(super) fn win_on_lock(&mut self) {
        // Guarda a janela ativa e a aba de origem antes de recolher a interface.
        // Não apaga o estado do app: só anima sua janela para minimizada.
        self.win.resume_pane = self.win.pane.target.round().clamp(0.0, 2.0) as u8;
        if let Some(id) = self.win.fg { self.win.resume_after_unlock = Some(id); }
        self.win.fg = None;
        for w in &mut self.win.wins { w.t.animate_motion(0.0, fluent::APP_LAUNCH); }
        self.win.pane.snap(1.0);
    }

    /// Pré-visualiza a janela retomada enquanto o usuário arrasta a tela de bloqueio.
    /// A janela é colocada em tela cheia imediatamente, por baixo da camada de lock,
    /// para que o conteúdo do app apareça desde o primeiro movimento do gesto.
    /// O marcador `resume_after_unlock` não é consumido até a conclusão do desbloqueio.
    pub(super) fn win_preview_unlock(&mut self) {
        let Some(id) = self.win.resume_after_unlock else { return };
        if !self.win.wins.iter().any(|w| w.id == id && !w.closing) { return; }
        for w in &mut self.win.wins {
            if w.id == id { w.t.snap(1.0); }
            else if !w.closing { w.t.snap(0.0); }
        }
        self.win.fg = Some(id);
        self.win.pane.snap(self.win.resume_pane.min(2) as f32);
        self.dirty = true;
    }

    /// Desfaz a prévia se o gesto for cancelado ou a tela voltar a ficar bloqueada.
    pub(super) fn win_cancel_unlock_preview(&mut self) {
        let Some(id) = self.win.resume_after_unlock else { return };
        if self.win.fg != Some(id) { return; }
        self.win.fg = None;
        for w in &mut self.win.wins {
            if !w.closing { w.t.snap(0.0); }
        }
        self.win.pane.snap(1.0);
        self.dirty = true;
    }

    /// Retoma a janela ativa antes de remover a tela de bloqueio.
    /// A janela fica pronta em tela cheia por trás do bloqueio: não mostra o seletor
    /// central nem executa uma segunda animação de abertura depois da autenticação.
    pub(super) fn win_on_unlock(&mut self) {
        // Restaura a aba sem animação; ela só será vista se o usuário minimizar o app.
        self.win.pane.snap(self.win.resume_pane.min(2) as f32);
        let Some(id) = self.win.resume_after_unlock.take() else { self.dirty = true; return };
        let Some(i) = self.win.wins.iter().position(|w| w.id == id && !w.closing) else { self.dirty = true; return };
        // O app selecionado já deve estar totalmente aberto quando a tela de bloqueio
        // começar a sair. As demais janelas permanecem minimizadas no seletor.
        for w in &mut self.win.wins {
            if w.id == id { w.t.snap(1.0); }
            else if !w.closing { w.t.snap(0.0); }
        }
        let order = self.win.next_focus_order;
        self.win.next_focus_order = self.win.next_focus_order.wrapping_add(1).max(1);
        self.win.wins[i].focus_order = order;
        self.win.fg = Some(id);
        self.dirty = true;
    }

    /// Fecha tudo sem animar (tela apagada logo depois de bloquear).
    pub(super) fn win_snap_closed(&mut self) {
        self.win.fg = None;
        for w in &mut self.win.wins { w.t.snap(0.0); }
    }

    // ───────────── C3.154: navegação por swipe entre janelas ─────────────
    /// Encontra a janela vizinha na ordem estável de abertura (ID crescente).
    /// Arrastar para a direita volta à anterior; para a esquerda avança à próxima.
    /// A ordem não muda quando o foco troca.
    /// C3.193: carrossel sem fim. Depois da última vem a primeira, e antes da primeira vem a última. Com uma janela só
    /// não há vizinho.
    pub(super) fn win_swipe_candidate(&self, dx: f32) -> Option<(u32, u32, i8)> {
        let current = self.win.fg?;
        let mut order: Vec<u32> = self.win.wins.iter()
            .filter(|w| !w.closing)
            .map(|w| w.id).collect();
        order.sort_unstable();
        if order.len() < 2 { return None; }
        let index = order.iter().position(|id| *id == current)?;
        let n = order.len();
        let finger_dir = if dx > 0.0 { 1i8 } else { -1i8 };
        let neighbor_index = if finger_dir > 0 { (index + n - 1) % n } else { (index + 1) % n };
        Some((current, order[neighbor_index], finger_dir))
    }

    pub(super) fn win_swipe_begin(&mut self, from: u32, to: u32, direction: i8, dx: f32) {
        let mut offset = Spring::new(dx, 220.0, 28.0);
        offset.snap(dx.clamp(-(self.w as f32), self.w as f32));
        self.win.swipe = Some(WindowSwipe { from, to, direction, offset, committing: false, released: false, close_from: false });
        self.dirty = true;
    }

    pub(super) fn win_swipe_drag(&mut self, dx: f32) {
        // C3.193: o dedo voltou e passou do ponto de partida: a vizinha do outro lado entra (como num carrossel)
        let flip = self.win.swipe.as_ref().is_some_and(|s| !s.released && dx != 0.0 && dx.signum() != s.direction as f32);
        if flip {
            if let Some((_, to, direction)) = self.win_swipe_candidate(dx) {
                if let Some(swipe) = self.win.swipe.as_mut() { swipe.to = to; swipe.direction = direction; }
            }
        }
        if let Some(swipe) = self.win.swipe.as_mut() {
            swipe.offset.snap(dx.clamp(-(self.w as f32), self.w as f32));
            self.dirty = true;
        }
    }

    pub(super) fn win_swipe_release(&mut self, dx: f32) {
        let threshold = 60.0 * self.u;
        if let Some(swipe) = self.win.swipe.as_mut() {
            let commit = dx.abs() >= threshold && dx.signum() == swipe.direction as f32;
            swipe.committing = commit;
            swipe.released = true;
            let target = if commit { swipe.direction as f32 * self.w as f32 } else { 0.0 };
            swipe.offset.animate_motion(target, fluent::APP_LAUNCH);
            self.dirty = true;
        }
    }

    pub(super) fn win_swipe_cancel(&mut self) {
        if let Some(swipe) = self.win.swipe.as_mut() {
            swipe.committing = false;
            swipe.released = true;
            swipe.offset.animate_motion(0.0, fluent::APP_LAUNCH);
            self.dirty = true;
        }
    }

    // ───────────── entrada ─────────────
    /// Toque dentro de um app em tela cheia. Devolve `true` se tratou (iniciou um arrasto).
    pub(super) fn win_pointer_down(&mut self, x: f32, y: f32) -> bool {
        let Some(i) = self.win_fg_index() else { return false };
        if self.win.wins[i].t.target < 0.5 { return false; }
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        let c = chrome(w, u);
        self.drag = Some(if y >= h - 34.0 * u { Drag::AppEdge { y0: y } }
            // C28: vídeo em tela cheia: o cabeçalho da janela está escondido; o toque é do player
            else if self.vids_active() && self.vids.player && self.vids.fs.on() { self.vids_press(x, y); Drag::AppBody }
            else if c.back.contains(x, y) { Drag::AppBtn(0) }
            else if c.close.contains(x, y) { Drag::AppBtn(1) }
            else if c.kbd.contains(x, y) { Drag::AppBtn(2) }
            else if self.foreground() == Some(AppId::Settings) && self.settings_down(x, y) { if self.settings.content_dragging { Drag::AppSettingsScroll } else { Drag::AppSlider } }
            else if self.foreground() == Some(AppId::Music) && self.music_down(x, y) { Drag::AppVol }
            else { if self.foreground() == Some(AppId::Files) { self.files_press(x, y); } else if self.foreground() == Some(AppId::Calc) { self.calc_press(x, y); } else if self.foreground() == Some(AppId::Notes) { self.text_down(); } else if self.foreground() == Some(AppId::Music) { self.music_press(x, y); } else if self.photos_active() && self.photos_remote() { self.remote_pointer(super::mediaremote::RemoteApp::Photos, x, y, true, false); } else if self.photos_active() { self.photos_press(); } else if self.browser_active() { self.browser_press(x, y); } else if self.vids_active() { self.vids_press(x, y); } Drag::AppBody });
        true
    }

    pub(super) fn win_pointer_move(&mut self, x: f32, y: f32) {
        let h = self.h as f32;
        match self.drag {
            Some(Drag::AppEdge { y0 }) => {
                // a janela encolhe acompanhando o dedo
                let p = (1.0 + (y - y0) / (h * 0.6)).clamp(0.0, 1.0);
                if let Some(i) = self.win_fg_index() { self.win.wins[i].t.snap(p); }
            }
            Some(Drag::AppBody) => { if self.files_active() { self.files_drag(x, y); } else if self.text_active() { self.text_drag(y); } else if self.music_active() { self.music_drag(y); } else if self.photos_active() { self.photos_drag(x, y); } else if self.browser_active() { self.browser_drag(x, y); } else if self.vids_active() { self.vids_drag(x, y); } }
            Some(Drag::Pane { x0, p0 }) => {
                let p = (p0 + (x0 - x) / self.w as f32).clamp(-0.12, 2.12);
                self.win.pane.snap(p);
            }
            _ => {}
        }
    }

    /// Solta o dedo sobre uma janela/aba. Devolve `true` se o gesto era dela.
    pub(super) fn win_pointer_up(&mut self, x: f32, y: f32, d: Drag) -> bool {
        let (w, u) = (self.w as f32, self.u);
        match d {
            Drag::AppSwipe { x0 } => {
                self.win_swipe_release(x - x0);
            }
            Drag::AppBtn(b) => {
                let c = chrome(w, u);
                let r = match b { 0 => c.back, 1 => c.close, _ => c.kbd };
                if r.contains(x, y) {
                    match b { 0 if self.vids_active() && self.vids.player => self.vids_leave_player(), 0 => self.win_minimize(), 1 => self.win_close_step(), _ => self.osk_toggle() }
                }
            }
            Drag::AppEdge { .. } => {
                let (_, vy) = trail_velocity(&self.trail);
                if let Some(i) = self.win_fg_index() {
                    // abaixo de 80% do tamanho, ou um deslize rápido para cima: minimiza; senão a mola devolve a janela
                    if self.win.wins[i].t.x < 0.8 || vy < -700.0 * u { self.win_minimize(); } else { self.win.wins[i].t.target = 1.0; }
                }
            }
            Drag::AppBody => {
                if self.foreground() == Some(AppId::Installer)
                    && self.is_tap(x, y) {
                    self.installer_tap(x, y);
                    self.dirty = true;
                    return true;
                }
                if self.files_active() && self.files_release(x, y) { return true; }
                if self.files_active() && self.is_tap(x, y) { self.files_tap(x, y); }
                if self.photos_active() && self.photos_remote() { let tap = self.is_tap(x, y); self.remote_pointer(super::mediaremote::RemoteApp::Photos, x, y, false, tap); }
                else if self.photos_active() { if self.is_tap(x, y) { self.photos_tap(x, y); } else { self.photos_release(x, y); } }
                if self.music_active() && self.is_tap(x, y) { self.music_tap(x, y); }
                if self.clock_active() && self.is_tap(x, y) { self.clock_tap(x, y); }
                // C25: o botão do testador da bateria no Monitor
                if self.foreground() == Some(AppId::Tasks) && self.is_tap(x, y) {
                    let body = body_rect(self.w as f32, self.h as f32, self.u);
                    if super::perf::tester_button(body, self.u).inset(-6.0 * self.u).contains(x, y) { self.sound(Sound::Click); self.battery_test_toggle(); }
                }
                if self.calc_active() { if self.is_tap(x, y) { self.calc_tap(x, y); } else { self.calc_release(); } }
                if self.text_active() && self.is_tap(x, y) { self.text_tap(x, y); }
                if self.vids_active() && self.vids_lib_remote() && !self.vids.scrubbing {
                    let tap = self.is_tap(x, y);
                    self.remote_pointer(super::mediaremote::RemoteApp::Videos, x, y, false, tap);
                } else if self.vids_active() {
                    let dragged = self.vids_release(x, y);
                    if !dragged && self.is_tap(x, y) { self.vids_tap(x, y); }
                }
                if self.browser_active() && self.web_remote() {
                    let tap = self.is_tap(x, y);
                    self.web_pointer(x, y, false, tap);
                } else if self.browser_active() {
                    let (_, vy) = trail_velocity(&self.trail);
                    let dragged = self.browser_release(vy);
                    if !dragged && self.is_tap(x, y) { self.browser_tap(x, y); }
                }
                if self.foreground() == Some(AppId::Settings) && self.is_tap(x, y) { self.settings_tap(x, y); } }
            Drag::AppSlider => { self.settings_scroll_end(x, y); }
            Drag::AppSettingsScroll => { self.settings_scroll_end(x, y); }
            Drag::AppVol => {}
            Drag::Pane { x0, p0 } => {
                let dx = x - x0;
                // regra do original: passou de ~12% da largura (ou 90 u), ou foi um deslize rápido (> 700 u/s) => painel vizinho
                let thr = (90.0 * u).min(w * 0.12);
                let (vx, _) = trail_velocity(&self.trail);
                let start = p0.round().clamp(0.0, 2.0);
                let far = dx.abs() > thr;
                let fast = vx.abs() > 700.0 * u;
                let dir = if dx < 0.0 { 1.0 } else { -1.0 };
                let to = if (far || fast) && (vx.abs() < 1.0 || (vx < 0.0) == (dx < 0.0) || far) { start + dir } else { start };
                self.win.pane.target = to.clamp(0.0, 2.0);
                self.win.pane.tw = None;
                self.win.pane.v = (-vx / w * 0.5).clamp(-8.0, 8.0);
            }
            Drag::Cards { vert: true, .. } => {
                // C3.122: soltou rolando a lista: arremesso (dedo parado antes de soltar = sem arremesso)
                let idle = self.trail.iter().rev().nth(1).map_or(0.0, |t| self.time - t.0);
                let (_, vy) = trail_velocity(&self.trail);
                self.win.sw_v = if idle > 0.07 { 0.0 } else { (-vy).clamp(-9000.0 * u, 9000.0 * u) };
            }
            Drag::Cards { moved: false, .. } => {
                if self.win.pane.target < 1.5 { return true; }
                if let Some(r) = self.win.close_all.filter(|r| r.contains(x, y)) { let _ = r; self.win_close_all_windows(); return true; }
                let hit = self.win.cards.iter().find(|(r, xb, _)| r.contains(x, y) || xb.contains(x, y)).copied();
                if let Some((r, xb, id)) = hit {
                    if xb.contains(x, y) { self.win_close(id) }
                    else if let Some(app) = self.win.wins.iter().find(|w| w.id == id).map(|w| w.app) {
                        if let Some(wn) = self.win.wins.iter_mut().find(|w| w.id == id) {
                            wn.from = r;
                            wn.t.snap(0.0);
                        }
                        self.activate_window(app);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    // ───────────── C3.122: rolagem da lista de aplicativos abertos ─────────────
    /// A aba de abertos está parada na tela (o gesto vertical rola a lista em vez de trocar de aba).
    pub(super) fn win_switcher_settled(&self) -> bool { self.win.pane.target > 1.5 && (self.win.pane.x - 2.0).abs() < 0.02 }
    /// Arrastando: a lista segue o dedo, com elástico além das bordas.
    pub(super) fn win_switcher_drag(&mut self, raw: f32) {
        self.win.sw_scroll = rubber_clamp(raw, self.win.sw_max, self.h as f32 * 0.35);
        self.win.sw_v = 0.0;
        self.dirty = true;
    }
    /// Arremesso com atrito e volta elástica (a mesma física da grade). Parado enquanto o dedo rola a lista.
    pub(super) fn win_switcher_physics(&mut self, dt: f32) -> bool {
        if matches!(self.drag, Some(Drag::Cards { vert: true, .. })) { return false; }
        let (mut x, mut v) = (self.win.sw_scroll, self.win.sw_v);
        let busy = fling_step(&mut x, &mut v, self.win.sw_max, dt, self.u);
        self.win.sw_scroll = x;
        self.win.sw_v = v;
        busy
    }

    /// C3.183: "Fechar todos" fecha tudo de uma vez, sem animação (antes cada janela abria e saía pela lateral, uma
    /// depois da outra). O que cada app tocava para (música, filme, vídeo do navegador), como no X de cada um.
    pub(super) fn win_close_all_windows(&mut self) {
        self.sound(Sound::CloseAll);
        self.files_cancel_ui();
        let apps: Vec<AppId> = self.win.wins.iter().map(|w| w.app).collect();
        for app in apps {
            self.pause_media_for_swipe_away(app);
            match app { AppId::Music => self.music_stop(), AppId::Videos => self.vids_leave_player(), _ => {} }
        }
        self.win.wins.clear();
        self.win.swipe = None;
        self.win.fg = None;
        self.win.close_all_pending = false;
        self.win.cards.clear();
        self.win.close_all = None;
        self.win.sw_scroll = 0.0;
        self.win.sw_v = 0.0;
        self.dirty = true;
    }

    pub(super) fn win_update(&mut self, dt: f32) {
        let mut dirty = self.win.pane.update(dt);
        let mut finish_swipe: Option<(u32, bool)> = None;
        if let Some(swipe) = self.win.swipe.as_mut() {
            if swipe.offset.update(dt) { dirty = true; }
            if swipe.released && swipe.offset.settled() {
                finish_swipe = Some((swipe.to, swipe.committing));
            }
        }
        if let Some((to, commit)) = finish_swipe {
            let close_from = self.win.swipe.as_ref().is_some_and(|sw| sw.close_from);
            if commit {
                let from = self.win.swipe.as_ref().map(|sw| sw.from);
                if close_from {
                    if let Some(from) = from { self.win.wins.retain(|w| w.id != from); }
                } else {
                    let from_app = from.and_then(|id| self.win.wins.iter().find(|w| w.id == id)).map(|w| w.app);
                    if let Some(app) = from_app { self.pause_media_for_swipe_away(app); }
                }
                let order = self.win.next_focus_order;
                self.win.next_focus_order = self.win.next_focus_order.wrapping_add(1).max(1);
                for win in &mut self.win.wins {
                    if win.id == to { win.t.snap(1.0); win.focus_order = order; }
                    else if !win.closing { win.t.snap(0.0); }
                }
                self.win.fg = Some(to);
            }
            self.win.swipe = None;
            dirty = true;
            // Fechar todos segue uma janela por vez: cada X animado entrega o foco a proxima.
            if close_from && commit && self.win.close_all_pending {
                self.win_close(to);
            }
        }
        for w in &mut self.win.wins { if w.t.update(dt) { dirty = true; } }
        let before = self.win.wins.len();
        self.win.wins.retain(|w| !(w.closing && w.t.x <= 0.01 && w.t.target < 0.5));
        if self.win.wins.len() != before { dirty = true; }
        if self.win.close_all_pending && self.win.wins.iter().all(|w| w.closing) && self.win.fg.is_none() {
            self.win.close_all_pending = false;
            dirty = true;
        }
        if dirty { self.dirty = true; }
    }

    // ───────────── desenho ─────────────
    /// Desenha as duas janelas lado a lado e recorta cada uma na posição do gesto.
    fn draw_window_swipe(&mut self) {
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        let Some(swipe) = self.win.swipe.as_ref() else { return };
        let (from_id, to_id, direction, offset) = (swipe.from, swipe.to, swipe.direction, swipe.offset.x);
        let Some(from_app) = self.win.wins.iter().find(|win| win.id == from_id && !win.closing).map(|win| win.app) else { return };
        let Some(to_app) = self.win.wins.iter().find(|win| win.id == to_id && !win.closing).map(|win| win.app) else { return };
        let lv = self.settings_live();
        self.text_prepare();
        let mut a = self.win.swipe_a.take().filter(|c| c.w == self.cv.w && c.h == self.cv.h).unwrap_or_else(|| Canvas::new(self.cv.w, self.cv.h));
        let mut b = self.win.swipe_b.take().filter(|c| c.w == self.cv.w && c.h == self.cv.h).unwrap_or_else(|| Canvas::new(self.cv.w, self.cv.h));
        self.video.direct.set(false);
        draw_app(&mut a, &mut self.fonts, &self.civil, u, self.osk.open, from_app, &self.settings, &lv, &self.files, &self.browser, &self.perf, &self.text, self.alarm_on, &self.music, lv.vol_frac, &self.photos, &self.video, &self.vids, self.time, &self.installed_apps, &self.installer, &self.calc);
        draw_app(&mut b, &mut self.fonts, &self.civil, u, self.osk.open, to_app, &self.settings, &lv, &self.files, &self.browser, &self.perf, &self.text, self.alarm_on, &self.music, lv.vol_frac, &self.photos, &self.video, &self.vids, self.time, &self.installed_apps, &self.installer, &self.calc);
        let current_x = offset.round() as i32;
        let neighbor_x = (offset - direction as f32 * w).round() as i32;
        self.cv.blit_region(&a, 0, 0, current_x, 0, w as i32, h as i32);
        self.cv.blit_region(&b, 0, 0, neighbor_x, 0, w as i32, h as i32);
        self.win.swipe_a = Some(a);
        self.win.swipe_b = Some(b);
    }

    /// Janelas por cima da tela inicial; a em primeiro plano por último.
    pub(super) fn draw_windows(&mut self) {
        if self.win.swipe.is_some() {
            self.draw_window_swipe();
            return;
        }
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        let full = Rect::new(0.0, 0.0, w, h);
        let lv = self.settings_live();
        self.text_prepare();
        let fg = self.win_fg_index();
        if let Some(i) = fg { self.win.wins[i].preview = None; }
        let mut order: Vec<usize> = (0..self.win.wins.len()).collect();
        order.sort_by_key(|&i| (Some(i) == fg) as u8);
        // C22.9: com a da frente cobrindo a tela, as de baixo não aparecem
        if self.win_covers_screen() { order.retain(|&i| Some(i) == fg); }
        for i in order {
            let (t, target, app, from) = { let wn = &self.win.wins[i]; (wn.t.x, wn.t.target, wn.app, wn.from) };
            if t <= 0.01 && target < 0.5 { continue; }
            let tt = t.clamp(0.0, 1.05);
            if (tt - 1.0).abs() < 0.002 {
                self.video.direct.set(true); // C3.121: so aqui o buraco do plano cai no lugar certo do canvas principal
                draw_app(&mut self.cv, &mut self.fonts, &self.civil, u, self.osk.open, app, &self.settings, &lv, &self.files, &self.browser, &self.perf, &self.text, self.alarm_on, &self.music, lv.vol_frac, &self.photos, &self.video, &self.vids, self.time, &self.installed_apps, &self.installer, &self.calc);
                self.video.direct.set(false);
            } else {
                if self.win.scratch.as_ref().is_some_and(|c| c.w != self.cv.w || c.h != self.cv.h) { self.win.scratch = None; }
                let sc = self.win.scratch.get_or_insert_with(|| Canvas::new(self.cv.w, self.cv.h));
                draw_app(sc, &mut self.fonts, &self.civil, u, self.osk.open, app, &self.settings, &lv, &self.files, &self.browser, &self.perf, &self.text, self.alarm_on, &self.music, lv.vol_frac, &self.photos, &self.video, &self.vids, self.time, &self.installed_apps, &self.installer, &self.calc);
                let r = Rect::lerp(from, full, tt);
                let rad = lerp(from.w * 0.225, 0.0, clamp01(tt));
                self.cv.shadow(r, rad, 16.0 * u * tt, 8.0 * u, argb((200.0 * clamp01(tt)) as u8, 0, 0, 0));
                if let Some(sc) = self.win.scratch.as_ref() { self.cv.blit_scaled_nearest(sc, r, rad, clamp01(tt * 5.0)); }
            }
        }
    }

    fn draw_dots(&mut self, w: f32, h: f32, u: f32) {
        let p = self.win.pane.x;
        for i in 0..3 {
            let near = (1.0 - (p - i as f32).abs()).clamp(0.0, 1.0);
            let (cx, cy) = (w * 0.5 + (i as f32 - 1.0) * 16.0 * u, h - 24.0 * u);
            self.cv.circle(cx, cy, (3.0 + 1.2 * near) * u, Paint::Solid(WHITE), 0.35 + 0.6 * near);
        }
    }

    /// Painel esquerdo de widgets no formato do painel de notificações/feed da referência.
    /// As notificações vêm do sistema; o feed abaixo é conteúdo demonstrativo local, sem fingir sincronização.
    fn draw_today(&mut self, ox: f32, w: f32, h: f32, u: f32) {
        let panel_w = (w - 40.0 * u).min(640.0 * u);
        let x = ox + (w - panel_w) * 0.5;
        let right = x + panel_w;
        let mut y = 54.0 * u;

        // Cabeçalho: dia/data à esquerda e previsão resumida à direita.
        let date = alloc::format!("{}, {}", WEEKDAYS[self.civil.wday % 7], self.civil.date_long());
        self.cv.text(&mut self.fonts, Weight::Regular, 30.0 * u, &date, x + 4.0 * u, y + 12.0 * u, Align::Left, TEXT);
        self.cv.text(&mut self.fonts, Weight::Semi, 14.0 * u, "Porto Velho", right - 66.0 * u, y + 5.0 * u, Align::Center, DIM);
        self.cv.text(&mut self.fonts, Weight::Semi, 29.0 * u, "29°", right - 66.0 * u, y + 29.0 * u, Align::Center, TEXT);
        self.cv.circle(right - 18.0 * u, y + 43.0 * u, 13.0 * u, Paint::Solid(rgb(0x43, 0xa5, 0xf5)), 1.0);
        self.cv.circle(right - 21.0 * u, y + 39.0 * u, 5.0 * u, Paint::Solid(rgb(0xff, 0xd5, 0x69)), 1.0);
        self.cv.line(x, y + 82.0 * u, right, y + 82.0 * u, 1.0, argb(65, 255, 255, 255));
        y += 104.0 * u;

        // Título e ação de limpar.
        self.cv.text(&mut self.fonts, Weight::Semi, 14.0 * u, "NOTIFICAÇÕES", x + 2.0 * u, y + 4.0 * u, Align::Left, TEXT);
        let clear_w = 78.0 * u;
        let clear = Rect::new(right - clear_w, y - 3.0 * u, clear_w, 30.0 * u);
        self.cv.rrect(clear, 15.0 * u, Paint::Solid(rgb(0x4a, 0x4b, 0x59)), 1.0);
        self.cv.text(&mut self.fonts, Weight::Semi, 13.0 * u, "Limpar", clear.cx(), clear.y + 8.0 * u, Align::Center, TEXT);
        y += 40.0 * u;

        if self.notices.is_empty() {
            self.cv.text(&mut self.fonts, Weight::Regular, 14.0 * u, "Nenhuma notificação recente", x + 4.0 * u, y + 17.0 * u, Align::Left, DIM);
            y += 48.0 * u;
        } else {
            for (i, notice) in self.notices.iter().take(4).enumerate() {
                let (glyph, color) = if notice.title.to_lowercase().contains("wi-fi") || notice.title.to_lowercase().contains("wifi") {
                    ("⚙", rgb(0xa8, 0xa4, 0xb7))
                } else if notice.title.to_lowercase().contains("chamada") || notice.title.to_lowercase().contains("telefone") {
                    ("☎", rgb(0x75, 0xe5, 0x45))
                } else if notice.title.to_lowercase().contains("mensagem") {
                    ("•••", rgb(0x54, 0xb7, 0xff))
                } else { ("@", rgb(0x55, 0xb9, 0xff)) };
                let icon = Rect::new(x, y + 1.0 * u, 42.0 * u, 42.0 * u);
                self.cv.rrect(icon, 11.0 * u, Paint::Solid(color), 1.0);
                self.cv.text(&mut self.fonts, Weight::Semi, 21.0 * u, glyph, icon.cx(), icon.y + 10.0 * u, Align::Center, WHITE);
                let tx = x + 56.0 * u;
                self.cv.text(&mut self.fonts, Weight::Semi, 16.0 * u, &notice.title, tx, y + 2.0 * u, Align::Left, TEXT);
                self.cv.text(&mut self.fonts, Weight::Regular, 13.0 * u, &notice.hhmm, right - 2.0 * u, y + 3.0 * u, Align::Right, DIM);
                self.cv.text(&mut self.fonts, Weight::Regular, 14.0 * u, &notice.body, tx, y + 25.0 * u, Align::Left, TEXT);
                y += 58.0 * u;
                if i + 1 < self.notices.len().min(4) {
                    self.cv.line(tx, y - 3.0 * u, right, y - 3.0 * u, 1.0, argb(45, 255, 255, 255));
                }
            }
        }

        // Feed local de demonstração, com a mesma hierarquia visual da referência.
        self.cv.text(&mut self.fonts, Weight::Semi, 14.0 * u, "FEED", x + 2.0 * u, y + 8.0 * u, Align::Left, TEXT);
        let refresh = Rect::new(right - 92.0 * u, y - 1.0 * u, 88.0 * u, 30.0 * u);
        self.cv.rrect(refresh, 15.0 * u, Paint::Solid(rgb(0x4a, 0x4b, 0x59)), 1.0);
        self.cv.text(&mut self.fonts, Weight::Semi, 13.0 * u, "Atualizar", refresh.cx(), refresh.y + 8.0 * u, Align::Center, TEXT);
        y += 46.0 * u;

        // Publicação com imagem panorâmica ilustrativa.
        self.cv.circle(x + 22.0 * u, y + 20.0 * u, 20.0 * u, Paint::Solid(rgb(0xe9, 0x75, 0xb0)), 1.0);
        self.cv.text(&mut self.fonts, Weight::Semi, 18.0 * u, "B", x + 22.0 * u, y + 10.0 * u, Align::Center, WHITE);
        self.cv.text(&mut self.fonts, Weight::Semi, 15.0 * u, "Briana Edwards", x + 52.0 * u, y + 1.0 * u, Align::Left, TEXT);
        self.cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, "10:47", right - 2.0 * u, y + 2.0 * u, Align::Right, DIM);
        self.cv.text(&mut self.fonts, Weight::Regular, 14.0 * u, "Aqui estão as fotos das minhas férias!", x + 52.0 * u, y + 25.0 * u, Align::Left, TEXT);
        let photo = Rect::new(x + 52.0 * u, y + 48.0 * u, (panel_w - 58.0 * u).max(80.0 * u), 174.0 * u);
        self.cv.shadow(photo, 14.0 * u, 5.0 * u, 3.0 * u, argb(70, 0, 0, 0));
        self.cv.rrect(photo, 14.0 * u, Paint::VGrad(rgb(0x62, 0xc9, 0xff), rgb(0xff, 0xa0, 0x9c)), 1.0);
        self.cv.circle(photo.x + photo.w * 0.72, photo.y + photo.h * 0.34, 20.0 * u, Paint::Solid(rgb(0xff, 0xe5, 0xa0)), 1.0);
        self.cv.tri((photo.x, photo.y + photo.h * 0.72), (photo.x + photo.w * 0.38, photo.y + photo.h * 0.46), (photo.x + photo.w * 0.72, photo.y + photo.h), rgb(0x3e, 0x65, 0xa8));
        self.cv.tri((photo.x + photo.w * 0.42, photo.y + photo.h), (photo.x + photo.w * 0.72, photo.y + photo.h * 0.55), (photo.x + photo.w, photo.y + photo.h * 0.76), rgb(0x2f, 0x4f, 0x91));
        y += 238.0 * u;

        // Publicações seguintes em linhas compactas.
        for (initial, name, message, time, color) in [
            ("L", "Lisa Smith", "Exposição incrível do Van Gogh hoje à noite. Recomendo muito!", "10:48", rgb(0x69, 0xc9, 0xf5)),
            ("C", "Carlos Souza", "Compilei meu primeiro shell em Rust para o Fer.", "08:20", rgb(0x55, 0xd9, 0x9a)),
        ] {
            self.cv.circle(x + 22.0 * u, y + 18.0 * u, 20.0 * u, Paint::Solid(color), 1.0);
            self.cv.text(&mut self.fonts, Weight::Semi, 18.0 * u, initial, x + 22.0 * u, y + 8.0 * u, Align::Center, WHITE);
            self.cv.text(&mut self.fonts, Weight::Semi, 15.0 * u, name, x + 52.0 * u, y, Align::Left, TEXT);
            self.cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, time, right - 2.0 * u, y + 1.0 * u, Align::Right, DIM);
            self.cv.text(&mut self.fonts, Weight::Regular, 13.0 * u, message, x + 52.0 * u, y + 24.0 * u, Align::Left, TEXT);
            y += 68.0 * u;
        }

        // Indicador de gesto inferior semelhante ao painel móvel da referência.
        let home = Rect::new(ox + w * 0.5 - 58.0 * u, h - 12.0 * u, 116.0 * u, 5.0 * u);
        self.cv.rrect(home, 2.5 * u, Paint::Solid(argb(230, 255, 255, 255)), 1.0);
    }

    /// Aba da direita: apps abertos, com miniaturas do conteúdo real de cada janela.
    fn draw_switcher(&mut self, ox: f32, w: f32, h: f32, u: f32) {
        self.cv.text(&mut self.fonts, Weight::Light, 28.0 * u, "Aplicativos abertos", ox + 24.0 * u, 46.0 * u, Align::Left, TEXT);
        // carga do sistema (o que decide se dá para abrir mais um app)
        {
            let p = &self.perf;
            let room = self.win_room();
            let mem = if p.heap_limit_kib > 0 { format!("memória {}%", (p.heap_kib as u64 * 100 / p.heap_limit_kib as u64).min(100)) } else { String::from("memória —") };
            let busy = (p.cycle_ms - p.sleep_ms - p.video_ms).max(0.0);
            let cpu = if p.cycle_ms > 0.0 { if busy > BUSY_LIMIT_MS { "processador pesado" } else { "processador ok" } } else { "processador —" };
            let line = if room == WinRoom::Ok { format!("{mem} · {cpu} · cabem mais {}", self.window_capacity_remaining()) } else { format!("{mem} · {cpu}") };
            self.cv.text(&mut self.fonts, Weight::Regular, 13.0 * u, &line, ox + w - 24.0 * u, 50.0 * u, Align::Right, DIM);
            if room != WinRoom::Ok {
                let t = Self::room_text(room);
                let tw = self.fonts.width(Weight::Semi, 13.0 * u, t) + 28.0 * u;
                let r = Rect::new(ox + w - 24.0 * u - tw, 70.0 * u, tw, 24.0 * u);
                self.cv.rrect(r, 12.0 * u, Paint::Solid(argb(220, 0x7a, 0x2a, 0x1a)), 1.0);
                self.cv.text(&mut self.fonts, Weight::Semi, 13.0 * u, t, r.cx(), r.y + 4.0 * u, Align::Center, WHITE);
            }
        }
        let open: Vec<usize> = (0..self.win.wins.len()).rev().filter(|&i| !self.win.wins[i].closing).collect();
        if open.is_empty() {
            self.win.sw_max = 0.0;
            self.win.sw_scroll = 0.0;
            let c = (ox + w * 0.5, h * 0.45);
            self.cv.rrect_stroke(Rect::new(c.0 - 40.0 * u, c.1 - 60.0 * u, 80.0 * u, 100.0 * u), 14.0 * u, 2.0, argb(70, 255, 255, 255));
            self.cv.text(&mut self.fonts, Weight::Regular, 16.0 * u, "Nenhum app aberto", c.0, c.1 + 60.0 * u, Align::Center, DIM);
            return;
        }

        // Cartões altos e estreitos, em três colunas, como o seletor da referência.
        // A miniatura é renderizada em baixa resolução para limitar o custo de memória.
        let ncols = 3usize;
        let pad = 24.0 * u;
        let cw = ((w - pad * 2.0) / 4.0).min(190.0 * u).max(112.0 * u);
        let gap = ((w - pad * 2.0 - cw * ncols as f32) / (ncols as f32 + 1.0)).max(12.0 * u);
        let chh = cw * 1.34;
        let row_h = chh + 44.0 * u;
        let thumb_w = 144usize;
        let thumb_h = 192usize;
        let thumb_u = u * 0.22;
        let lv = self.settings_live();
        self.text_prepare();

        // C3.122: a lista rola na vertical (arrastar para cima mostra as janelas de baixo). Ela passa por baixo do
        // cabeçalho e para acima do botão "Fechar todos", que ficam fixos.
        let top0 = 96.0 * u;
        let view = Rect::new(ox, 88.0 * u, w, (h - 100.0 * u - 88.0 * u).max(0.0));
        let rows = open.len().div_ceil(ncols) as f32;
        let content_bottom = top0 + rows * row_h;
        self.win.sw_max = (content_bottom - (view.y + view.h)).max(0.0);
        let sc = self.win.sw_scroll;
        let saved = self.cv.get_clip();
        self.cv.clip_intersect(view);
        for (n, &i) in open.iter().enumerate() {
            let (col, row) = ((n % ncols) as f32, (n / ncols) as f32);
            let r = Rect::new(ox + pad + gap + col * (cw + gap), top0 + row * row_h - sc, cw, chh);
            let (id, app) = (self.win.wins[i].id, self.win.wins[i].app);
            // fora da área visível: nem desenha, nem gera miniatura, nem aceita toque
            if r.y + row_h < view.y || r.y > view.y + view.h { continue; }

            // Gera uma prévia real do app (mesma função de desenho da janela em primeiro plano).
            if self.win.wins[i].preview.is_none() {
                let mut preview = Canvas::new(thumb_w, thumb_h);
                draw_app(&mut preview, &mut self.fonts, &self.civil, thumb_u, false, app, &self.settings, &lv, &self.files, &self.browser, &self.perf, &self.text, self.alarm_on, &self.music, lv.vol_frac, &self.photos, &self.video, &self.vids, self.time, &self.installed_apps, &self.installer, &self.calc);
                self.win.wins[i].preview = Some(preview);
            }

            self.cv.shadow(r, 15.0 * u, 10.0 * u, 5.0 * u, argb(170, 0, 0, 0));
            self.cv.rrect(r, 18.0 * u, Paint::Solid(rgb(0x10, 0x10, 0x15)), 1.0);
            let inset = 5.0 * u;
            let content = Rect::new(r.x + inset, r.y + inset, r.w - inset * 2.0, r.h - inset * 2.0);
            if let Some(preview) = self.win.wins[i].preview.as_ref() {
                self.cv.blit_scaled_nearest(preview, content, 12.0 * u, 1.0);
            }
            self.cv.rrect_stroke(r, 18.0 * u, 1.2 * u, argb(150, 220, 225, 240));

            // Botão X sobre a miniatura, no canto superior direito.
            let xb = Rect::new(r.x + r.w - 32.0 * u, r.y + 5.0 * u, 27.0 * u, 27.0 * u);
            self.cv.circle(xb.cx(), xb.cy(), 11.5 * u, Paint::Solid(argb(220, 25, 25, 30)), 1.0);
            self.cv.ring(xb.cx(), xb.cy(), 11.5 * u, 1.0, argb(150, 255, 255, 255));
            let k = 4.0 * u;
            self.cv.line(xb.cx() - k, xb.cy() - k, xb.cx() + k, xb.cy() + k, 1.8 * u, WHITE);
            self.cv.line(xb.cx() + k, xb.cy() - k, xb.cx() - k, xb.cy() + k, 1.8 * u, WHITE);
            self.cv.text(&mut self.fonts, Weight::Regular, 14.0 * u, info(app).name, r.cx(), r.y + r.h + 7.0 * u, Align::Center, TEXT);
            if ox.abs() < 1.0 {
                // só a parte visível do cartão responde; o X só se estiver inteiro à vista
                let y0 = r.y.max(view.y);
                let y1 = (r.y + r.h).min(view.y + view.h);
                if y1 > y0 {
                    let xb_ok = xb.y >= view.y && xb.y + xb.h <= view.y + view.h;
                    let xb_hit = if xb_ok { xb } else { Rect::new(0.0, 0.0, 0.0, 0.0) };
                    self.win.cards.push((Rect::new(r.x, y0, r.w, y1 - y0), xb_hit, id));
                }
            }
        }
        self.cv.set_clip_raw(saved);
        // barra de rolagem fina à direita quando há mais janelas do que cabem
        if self.win.sw_max > 0.5 {
            let total = content_bottom - top0;
            let frac = (view.h / total.max(1.0)).clamp(0.08, 1.0);
            let pos = (sc / self.win.sw_max).clamp(0.0, 1.0);
            let th = view.h * frac;
            let ty = view.y + (view.h - th) * pos;
            self.cv.rrect(Rect::new(ox + w - 7.0 * u, ty, 3.5 * u, th), 1.75 * u, Paint::Solid(argb(110, 255, 255, 255)), 1.0);
        }

        let bw = 200.0 * u;
        let btn = Rect::new(ox + w * 0.5 - bw * 0.5, h - 90.0 * u, bw, 46.0 * u);
        self.cv.shadow(btn, 23.0 * u, 12.0 * u, 4.0 * u, argb(190, 0, 0, 0));
        self.cv.rrect(btn, 23.0 * u, Paint::Solid(rgb(0x2a, 0x2a, 0x32)), 1.0);
        self.cv.rrect_stroke(btn, 23.0 * u, 1.0, argb(60, 255, 255, 255));
        self.cv.text(&mut self.fonts, Weight::Semi, 16.0 * u, "Fechar todos", btn.cx(), btn.y + 12.0 * u, Align::Center, TEXT);
        if ox.abs() < 1.0 { self.win.close_all = Some(btn); }
    }

    /// Fundo + abas da tela inicial (apps no meio, Hoje à esquerda, abertos à direita).
    pub(super) fn draw_home_panes(&mut self, w: f32, h: f32, u: f32) {
        self.win.cards.clear();
        self.win.close_all = None;
        let p = self.win.pane.x;
        self.draw_wall_dark(0.35 + 0.25 * (p - 1.0).abs().min(1.0));
        let apps_ox = (1.0 - p) * w;
        self.ox = apps_ox;
        if apps_ox.abs() < w { self.draw_apps(w, h, u); }
        self.ox = 0.0;
        if p < 0.999 { self.draw_today(-p * w, w, h, u); }
        if p > 1.001 { self.draw_switcher((2.0 - p) * w, w, h, u); }
        if !self.win_app_active() { self.draw_dots(w, h, u); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Shell {
        let mut s = Shell::new(320, 480);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        s
    }
    fn settle(s: &mut Shell) { for _ in 0..300 { s.update(1.0 / 60.0); s.render(); } }
    fn tap(s: &mut Shell, x: f32, y: f32) { s.pointer_down(x, y); s.pointer_up(x, y); }
    fn drag(s: &mut Shell, a: (f32, f32), b: (f32, f32)) {
        s.pointer_down(a.0, a.1);
        for k in 1..=8 { let t = k as f32 / 8.0; s.pointer_move(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t); s.update(0.016); }
        s.pointer_up(b.0, b.1);
    }
    fn open_first(s: &mut Shell) -> AppId {
        let (r, id) = s.hit_icons[0];
        tap(s, r.cx(), r.cy());
        settle(s);
        id
    }

    #[test]
    fn c3122_search_bar_belongs_to_the_middle_pane_and_stays_fixed_while_the_grid_scrolls() {
        let mut s = home();
        let sr = s.hit_search.expect("busca na aba do meio");
        // a grade rola, a busca não sai do lugar
        let max = s.max_scroll;
        s.scroll_to(max.max(60.0));
        s.render();
        assert_eq!(s.hit_search, Some(sr), "busca fixa no topo durante a rolagem");
        assert!(s.hit_icons.iter().all(|(r, _)| r.y + r.h > s.apps_grid_top() - 1.0), "ícones só abaixo da busca");
        s.scroll_to(0.0);
        // trocando de aba, a busca vai junto com a grade e deixa de responder
        for p in [0.5f32, 1.5] {
            s.win.pane.snap(p);
            s.render();
            assert!(s.hit_search.is_none(), "fora da aba do meio a busca não aceita toque (p={p})");
        }
        s.win.pane.snap(1.0);
        s.render();
        assert_eq!(s.hit_search, Some(sr));
    }

    #[test]
    fn c3122_open_apps_scroll_by_dragging_up_and_the_cards_below_respond() {
        let mut s = home();
        // abre e minimiza vários apps
        let mut opened = 0;
        for k in 0..9 {
            if k >= s.hit_icons.len() { break; }
            let (r, _) = s.hit_icons[k];
            tap(&mut s, r.cx(), r.cy());
            settle(&mut s);
            if s.foreground().is_some() { opened += 1; s.key(Key::Escape); settle(&mut s); }
        }
        assert!(opened >= 7, "abriu {opened}");
        s.win.pane.target = 2.0;
        settle(&mut s);
        assert!(s.win.sw_max > 0.0, "mais janelas do que cabem: dá para rolar");
        let oldest = s.win.wins.iter().find(|w| !w.closing).map(|w| w.id).unwrap(); // a última na ordem da lista
        let full_h = s.win.cards.iter().map(|c| c.0.h).fold(0.0f32, f32::max);
        let cut = |s: &Shell| s.win.cards.iter().find(|c| c.2 == oldest).map_or(0.0, |c| c.0.h);
        assert!(cut(&s) < full_h - 1.0, "a janela de baixo começa cortada pela borda: {} de {full_h}", cut(&s));
        // arrasta a página para cima devagar (sem arremesso): a lista sobe
        let (x, y0, y1) = (s.w as f32 * 0.5, s.h as f32 * 0.75, s.h as f32 * 0.25);
        s.pointer_down(x, y0);
        for k in 1..=10 { s.pointer_move(x, y0 + (y1 - y0) * k as f32 / 10.0); s.update(0.016); }
        s.update(0.2); // dedo parado antes de soltar
        s.pointer_up(x, y1);
        assert_eq!(s.windows_open(), opened, "rolar não abre nem fecha nada");
        settle(&mut s);
        assert!(s.win.sw_scroll > 0.0 && s.win.sw_scroll <= s.win.sw_max + 0.5, "rolou e parou dentro do limite: {} / {}", s.win.sw_scroll, s.win.sw_max);
        assert!((cut(&s) - full_h).abs() < 1.0, "a janela de baixo apareceu inteira: {} de {full_h}", cut(&s));
        let (r, _, id) = *s.win.cards.iter().find(|c| c.2 == oldest).unwrap();
        assert!(s.win.pane.x > 1.9, "o gesto vertical não trocou de aba");
        // tocar no cartão que subiu abre a janela certa
        let app = s.win.wins.iter().find(|w| w.id == id).unwrap().app;
        tap(&mut s, r.cx(), r.cy());
        settle(&mut s);
        assert_eq!(s.foreground(), Some(app));
        // de volta ao seletor: puxar para baixo no topo estica e volta para 0
        s.key(Key::Escape); settle(&mut s);
        s.win.pane.target = 2.0; settle(&mut s);
        s.win.sw_scroll = 0.0;
        let hh = s.h as f32;
        drag(&mut s, (x, hh * 0.3), (x, hh * 0.7));
        settle(&mut s);
        assert!(s.win.sw_scroll.abs() < 0.5, "elástico volta ao topo: {}", s.win.sw_scroll);
    }

    /// `C3122_DUMP=/dir cargo test ... c3122_dump -- --ignored`: grava PNGs da busca e da lista rolada (só para olhar).
    #[test]
    #[ignore]
    fn c3122_dump() {
        extern crate std;
        let Ok(dir) = std::env::var("C3122_DUMP") else { return };
        let save = |s: &Shell, name: &str| {
            let f = std::fs::File::create(std::format!("{dir}/{name}.png")).unwrap();
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), s.cv.w as u32, s.cv.h as u32);
            e.set_color(png::ColorType::Rgb);
            let mut w = e.write_header().unwrap();
            let px: std::vec::Vec<u8> = s.cv.px.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
            w.write_image_data(&px).unwrap();
        };
        let mut s = Shell::new(900, 600);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        settle(&mut s);
        s.win.pane.snap(1.35);
        s.render();
        save(&s, "1_busca_desliza_com_a_grade");
        s.win.pane.snap(1.0);
        settle(&mut s);
        for k in 0..9 { let (r, _) = s.hit_icons[k]; tap(&mut s, r.cx(), r.cy()); settle(&mut s); if s.foreground().is_some() { s.key(Key::Escape); settle(&mut s); } }
        s.win.pane.target = 2.0;
        settle(&mut s);
        save(&s, "2_abertos_topo");
        s.win.sw_scroll = s.win.sw_max;
        s.render();
        save(&s, "3_abertos_rolado");
    }

    #[test]
    fn lock_drag_reveals_the_resumed_app_from_the_first_motion_and_cancel_hides_it() {
        let mut s = home();
        let app = open_first(&mut s);
        let id = s.win.fg.expect("app em primeiro plano");
        s.lock_now();
        s.lock.snap(0.0);
        // a janela recolhe junto com a descida do bloqueio (animação); terminada, ela não aparece
        settle(&mut s);
        assert_eq!(s.win.fg, None, "app não fica visível antes do gesto");
        assert_eq!(s.win.wins.iter().find(|w| w.id == id).unwrap().t.x, 0.0);

        let x = s.w as f32 * 0.5;
        let y = s.h as f32 - 8.0;
        s.pointer_down(x, y);
        s.pointer_move(x, y - 2.0);
        assert_eq!(s.win.fg, Some(id), "prévia do app começa no primeiro movimento");
        assert_eq!(s.win.wins.iter().find(|w| w.id == id).unwrap().t.x, 1.0, "janela já ocupa a tela toda");
        assert_eq!(s.win.resume_after_unlock, Some(id), "marcador de retomada permanece até concluir");
        assert_eq!(s.foreground(), Some(app));

        s.pointer_cancel();
        assert_eq!(s.win.fg, None, "cancelar o gesto esconde novamente o app");
        assert_eq!(s.win.wins.iter().find(|w| w.id == id).unwrap().t.x, 0.0);
        assert_eq!(s.win.resume_after_unlock, Some(id), "a retomada continua disponível");
    }

    #[test]
    fn lock_and_unlock_restore_the_same_foreground_app_and_its_window_state() {
        let mut s = home();
        let app = open_first(&mut s);
        assert_eq!(s.foreground(), Some(app));
        let window_id = s.win.fg.expect("janela em primeiro plano");

        s.lock_now();
        settle(&mut s);
        assert_eq!(s.screen(), Screen::Lock);
        assert_eq!(s.foreground(), None, "nenhum app fica visível por cima do bloqueio");
        assert_eq!(s.windows_open(), 1, "bloquear não fecha a janela");
        assert_eq!(s.win.resume_after_unlock, Some(window_id));
        // Caminho de tela apagada: recolhe as animações sem perder a janela a retomar.
        s.win_snap_closed();
        assert_eq!(s.win.resume_after_unlock, Some(window_id));

        s.unlock();
        // Antes mesmo de a tela de bloqueio terminar de sair, o app ja esta
        // em tela cheia por baixo dela: nenhum quadro do seletor central aparece.
        assert!(s.lock_progress() < 1.0, "a animacao de desbloqueio ainda esta acontecendo");
        assert_eq!(s.foreground(), Some(app));
        assert_eq!(s.win.wins.iter().find(|w| w.id == window_id).unwrap().t.x, 1.0);
        assert_eq!(s.win.wins.iter().find(|w| w.id == window_id).unwrap().t.target, 1.0);
        assert_eq!(s.win.pane.x, s.win.resume_pane as f32);
        settle(&mut s);
        assert_eq!(s.screen(), Screen::Home);
        assert_eq!(s.foreground(), Some(app), "desbloquear restaura o app anterior");
        assert_eq!(s.win.wins.iter().find(|w| w.id == window_id).unwrap().t.target, 1.0);
        assert_eq!(s.windows_open(), 1, "o estado da janela foi preservado");
        assert_eq!(s.win.resume_after_unlock, None, "o marcador de retomada é consumido uma vez");
    }

    #[test]
    fn selecting_an_open_app_keeps_the_open_apps_pane_behind_it() {
        let mut s = home();
        let first = open_first(&mut s);
        s.win_minimize();
        settle(&mut s);
        let second = s.hit_icons[1].1;
        s.win_open(second, Rect::new(20.0, 20.0, 40.0, 40.0));
        s.win_minimize();
        settle(&mut s);
        s.win.pane.snap(2.0);
        settle(&mut s);
        s.render();

        let (r, _, _) = *s.win.cards.iter().find(|c| c.2 == s.win.wins.iter().find(|w| w.app == first).unwrap().id).unwrap();
        tap(&mut s, r.cx(), r.cy());
        settle(&mut s);
        assert_eq!(s.foreground(), Some(first));
        assert_eq!(s.win.pane.target, 2.0, "a seleção não volta à aba central");

        s.lock_now();
        settle(&mut s);
        s.unlock();
        settle(&mut s);
        assert_eq!(s.foreground(), Some(first), "o app selecionado no seletor volta após desbloquear");
        assert_eq!(s.win.pane.target, 2.0, "a aba de apps abertos também é restaurada");

        s.win_minimize();
        settle(&mut s);
        assert_eq!(s.win.pane.target, 2.0, "ao minimizar, o seletor de abertos continua visível");
        assert!(s.win.pane.x > 1.9);
    }

    #[test]
    fn focus_keys_do_not_leak_to_the_home_behind_an_open_app() {
        let mut s = home();
        open_first(&mut s);
        let id = s.foreground().expect("app aberto");
        let n = s.windows_open();
        for c in "abc".chars() { s.key(Key::Char(c)); }
        s.key(Key::Backspace);
        s.key(Key::Down);
        s.key(Key::Enter);
        assert_eq!(s.search, "", "digitar com um app aberto nao mexe na busca de fundo");
        assert_eq!((s.windows_open(), s.foreground()), (n, Some(id)), "Enter nao abre outro app");
        assert_eq!(s.scroll_v, 0.0, "setas nao rolam a grade de fundo");
        s.key(Key::Escape);
        assert_eq!(s.foreground(), None, "Esc ainda minimiza");
    }

    #[test]
    fn focus_a_tap_during_the_closing_animation_does_not_reach_the_icons_behind() {
        let mut s = home();
        // C22.9: com o app aberto em tela cheia a home nao e desenhada por baixo: os icones vem de antes
        let icons = s.hit_icons.clone();
        open_first(&mut s);
        let u = s.u;
        let (r2, id2) = icons[1];
        tap(&mut s, 20.0 * u, 34.0 * u + 24.0 * u); // voltar: minimiza (anima)
        assert_eq!(s.foreground(), None);
        s.update(0.05); // a janela ainda cobre a home
        assert!(s.win.wins[0].t.x > 0.03, "ainda encolhendo");
        tap(&mut s, r2.cx(), r2.cy());
        assert_eq!(s.windows_open(), 1, "o toque nao abriu o app de fundo");
        assert!(!s.win.wins.iter().any(|w| w.app == id2));
        settle(&mut s);
        let (r2, _) = s.hit_icons[1];
        tap(&mut s, r2.cx(), r2.cy());
        assert_eq!(s.foreground(), Some(id2), "passada a animacao o icone volta a responder");
    }

    /// C22.9: depois de minimizar, assim que a janela encolheu e a home aparece, o primeiro toque no ícone já abre (não é
    /// preciso esperar a animação terminar nem tocar duas vezes).
    #[test]
    fn c229_once_the_window_has_shrunk_the_first_tap_on_an_icon_opens_it() {
        let mut s = home();
        let icons = s.hit_icons.clone();
        open_first(&mut s);
        let u = s.u;
        let (r2, id2) = icons[1];
        tap(&mut s, 20.0 * u, 34.0 * u + 24.0 * u); // voltar: minimiza (anima)
        let mut n = 0;
        while s.win.wins[0].t.x > HOME_TAP_SHRINK - 0.05 && n < 120 { s.update(1.0 / 60.0); s.render(); n += 1; }
        assert!(s.win.wins[0].t.x > 0.03, "a animação ainda não acabou");
        tap(&mut s, r2.cx(), r2.cy());
        assert!(s.win.wins.iter().any(|w| w.app == id2), "o primeiro toque no ícone abriu o app");
    }

    #[test]
    fn x_closes_one_tab_at_a_time_and_the_last_x_closes_the_window_while_back_only_minimizes() {
        let mut s = home();
        let u = s.u;
        let from = Rect::new(10.0, 10.0, 40.0, 40.0);
        for n in ["a.txt", "b.txt", "c.txt"] { s.text_open(&alloc::format!("/{n}"), n, from); settle(&mut s); }
        assert_eq!((s.text_tabs(), s.foreground()), (3, Some(AppId::Notes)));
        let w = s.w as f32;
        let x_btn = (w - 30.0 * u, 34.0 * u + 24.0 * u);
        tap(&mut s, x_btn.0, x_btn.1);
        assert_eq!((s.text_tabs(), s.foreground()), (2, Some(AppId::Notes)), "X fecha só a aba atual");
        tap(&mut s, x_btn.0, x_btn.1);
        assert_eq!((s.text_tabs(), s.foreground()), (1, Some(AppId::Notes)));
        // a setinha só minimiza: a última aba continua lá
        tap(&mut s, 20.0 * u, 34.0 * u + 24.0 * u);
        assert_eq!((s.text_tabs(), s.foreground()), (1, None));
        assert_eq!(s.windows_open(), 1, "minimizada, não fechada");
        s.text_open("/d.txt", "d.txt", from);
        settle(&mut s);
        assert_eq!(s.text_tabs(), 2);
        tap(&mut s, x_btn.0, x_btn.1);
        tap(&mut s, x_btn.0, x_btn.1);
        settle(&mut s);
        assert_eq!((s.text_tabs(), s.foreground(), s.windows_open()), (0, None, 0), "o X da última aba fecha a janela");
    }

    #[test]
    fn x_closes_foreground_window_with_horizontal_handoff_then_closes_next_one() {
        let mut s = home();
        let first = open_first(&mut s);
        s.win_minimize();
        settle(&mut s);
        let (r, second) = s.hit_icons[1];
        tap(&mut s, r.cx(), r.cy());
        settle(&mut s);
        assert_eq!(s.foreground(), Some(second));
        let x = (s.w as f32 - 30.0 * s.u, 34.0 * s.u + 24.0 * s.u);
        tap(&mut s, x.0, x.1);
        assert!(s.win.swipe.as_ref().is_some_and(|sw| sw.close_from), "X inicia handoff horizontal em vez de sumir instantaneamente");
        settle(&mut s);
        assert_eq!(s.foreground(), Some(first), "a janela anterior assume o foco depois da animacao");
        assert_eq!(s.windows_open(), 1, "somente a janela cujo X foi apertado foi fechada");
        tap(&mut s, x.0, x.1);
        settle(&mut s);
        assert_eq!(s.windows_open(), 0, "o proximo X fecha a janela que acabou de assumir o foco");
    }

    #[test]
    fn focus_order_cycles_and_restores_recent_minimized_window() {
        let mut s = home();
        // C22.9: com o app aberto em tela cheia a home nao e desenhada por baixo: os icones vem de antes
        let icons = s.hit_icons.clone();
        let first = open_first(&mut s);
        let second = icons[1].1;
        let from = Rect::new(20.0, 20.0, 40.0, 40.0);
        s.win_open(second, from);
        settle(&mut s);
        assert_eq!(s.open_windows(), alloc::vec![second, first]);
        assert!(s.cycle_window(-1));
        assert_eq!(s.foreground(), Some(first));
        assert_eq!(s.open_windows(), alloc::vec![first, second]);
        assert!(s.cycle_window(1));
        assert_eq!(s.foreground(), Some(second));
        assert!(s.minimize_window(second));
        assert!(s.restore_last_window());
        assert_eq!(s.foreground(), Some(second));
        assert!(!s.restore_last_window(), "nao restaura quando ja existe primeiro plano");
    }

    #[test]
    fn window_management_api_lists_activates_minimizes_and_closes_without_layout_changes() {
        let mut s = home();
        // C22.9: com o app aberto em tela cheia a home nao e desenhada por baixo: os icones vem de antes
        let icons = s.hit_icons.clone();
        let first = open_first(&mut s);
        let second = icons[1].1;
        let from = Rect::new(20.0, 20.0, 40.0, 40.0);
        s.win_open(second, from);
        settle(&mut s);

        assert_eq!(s.foreground(), Some(second));
        assert_eq!(s.open_windows(), alloc::vec![second, first]);
        assert!(s.activate_window(first));
        assert_eq!(s.foreground(), Some(first));
        // `open_windows` é do uso mais recente para o mais antigo (focus_order): ativar traz para a frente
        // da LISTA, sem mudar o layout da tela (mesma regra de `cycle_window`).
        assert_eq!(s.open_windows(), alloc::vec![first, second]);
        assert!(s.minimize_window(first));
        assert_eq!(s.foreground(), None);
        assert_eq!(s.windows_open(), 2, "minimizar preserva a janela");
        assert!(s.activate_window(first));
        assert_eq!(s.foreground(), Some(first));
        assert!(s.close_window(second));
        assert_eq!(s.windows_open(), 1);
        assert!(!s.close_window(second), "fechar janela inexistente e idempotente");
        assert!(!s.activate_window(second));
    }

    #[test]
    fn opening_an_existing_app_reuses_its_window_instead_of_duplicating_it() {
        let mut s = home();
        let app = open_first(&mut s);
        let from = Rect::new(12.0, 12.0, 36.0, 36.0);
        s.win_minimize();
        assert_eq!(s.windows_open(), 1);
        s.win_open(app, from);
        assert_eq!(s.windows_open(), 1);
        assert_eq!(s.foreground(), Some(app));
    }

    #[test]
    fn window_capacity_follows_the_real_load_and_never_discards_existing_app_state() {
        let mut s = home();
        let apps = [AppId::Clock, AppId::Settings, AppId::Files, AppId::Music, AppId::Notes, AppId::Web, AppId::Gallery];
        let from = Rect::new(12.0, 12.0, 36.0, 36.0);
        // memória e processador folgados: abre bem mais que os 6 de antes
        s.set_perf(PerfData { heap_kib: 20_000, heap_limit_kib: 98_304, cycle_ms: 16.0, sleep_ms: 6.0, ..Default::default() });
        for app in apps.iter().copied() { s.win_open(app, from); settle(&mut s); }
        assert_eq!(s.windows_open(), 7, "7 apps abertos sem limite fixo");
        assert_eq!(s.win_room(), WinRoom::Ok);
        assert!(s.window_capacity_remaining() >= 3);
        // memória apertada: não abre um novo, mas reabrir um existente pode
        s.set_perf(PerfData { heap_kib: 88_000, heap_limit_kib: 98_304, cycle_ms: 16.0, sleep_ms: 6.0, ..Default::default() });
        assert_eq!((s.win_room(), s.window_capacity_remaining()), (WinRoom::Memory, 0));
        let before = s.open_windows();
        s.win_open(AppId::Tasks, from);
        assert_eq!(s.open_windows(), before, "nenhum app novo e nenhum existente descartado");
        assert!(s.toast_text().is_some_and(|t| t.contains("memória")), "{:?}", s.toast_text());
        s.win_open(AppId::Clock, from);
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Clock), "reabrir app existente é permitido");
        // processador pesado
        s.set_perf(PerfData { heap_kib: 20_000, heap_limit_kib: 98_304, cycle_ms: 70.0, sleep_ms: 2.0, ..Default::default() });
        assert_eq!(s.win_room(), WinRoom::Cpu);
        s.win_open(AppId::Tasks, from);
        assert_eq!(s.windows_open(), 7);
        // C3.108: a volta pesada é o vídeo decodificando (usa o tempo livre de propósito): não é motivo para recusar
        s.set_perf(PerfData { heap_kib: 20_000, heap_limit_kib: 98_304, cycle_ms: 70.0, sleep_ms: 2.0, video_ms: 50.0, ..Default::default() });
        assert_eq!(s.win_room(), WinRoom::Ok, "vídeo tocando não deixa o sistema \"pesado\"");
        // aliviou: abre
        s.set_perf(PerfData { heap_kib: 20_000, heap_limit_kib: 98_304, cycle_ms: 16.0, sleep_ms: 6.0, ..Default::default() });
        s.win_open(AppId::Tasks, from);
        assert_eq!(s.windows_open(), 8);
    }

    #[test]
    fn tapping_an_icon_opens_a_window_that_grows_to_full_screen() {
        let mut s = home();
        let (r, id) = s.hit_icons[0];
        s.pointer_down(r.cx(), r.cy());
        s.pointer_up(r.cx(), r.cy());
        assert_eq!((s.windows_open(), s.foreground()), (1, Some(id)));
        assert!(s.is_animating(), "a abertura e animada");
        s.update(0.05);
        let mid = s.win.wins[0].t.x;
        assert!(mid > 0.0 && mid < 1.0, "cresce do icone ({mid})");
        settle(&mut s);
        assert!((s.win.wins[0].t.x - 1.0).abs() < 0.01);
        assert!(!s.is_animating());
    }

    #[test]
    fn back_minimizes_and_x_closes() {
        let mut s = home();
        open_first(&mut s);
        let u = s.u;
        tap(&mut s, 20.0 * u, 34.0 * u + 24.0 * u); // voltar
        settle(&mut s);
        assert_eq!((s.windows_open(), s.foreground()), (1, None), "minimizada: continua aberta, sem primeiro plano");
        open_first(&mut s);
        assert_eq!(s.windows_open(), 1, "o mesmo app nao abre duas janelas");
        let wf = s.w as f32;
        tap(&mut s, wf - 20.0 * u, 34.0 * u + 24.0 * u); // X
        settle(&mut s);
        assert_eq!((s.windows_open(), s.foreground(), s.win.wins.len()), (0, None, 0), "fechada de vez");
    }

    #[test]
    fn the_bottom_bar_swipe_up_minimizes_and_a_short_one_does_not() {
        let mut s = home();
        open_first(&mut s);
        let (w, h) = (s.w as f32, s.h as f32);
        drag(&mut s, (w / 2.0, h - 6.0), (w / 2.0, h - 20.0)); // curto: volta
        settle(&mut s);
        assert!(s.foreground().is_some(), "arrasto curto nao minimiza");
        assert!((s.win.wins[0].t.x - 1.0).abs() < 0.01);
        drag(&mut s, (w / 2.0, h - 6.0), (w / 2.0, h * 0.5));
        settle(&mut s);
        assert_eq!((s.foreground(), s.windows_open()), (None, 1));
    }

    #[test]
    fn left_edge_does_not_minimize_and_escape_does() {
        let mut s = home();
        open_first(&mut s);
        let h = s.h as f32;
        drag(&mut s, (4.0, h * 0.5), (160.0, h * 0.5));
        settle(&mut s);
        assert!(s.foreground().is_some(), "so a borda de baixo manda o app para segundo plano");
        s.key(Key::Escape);
        settle(&mut s);
        assert_eq!((s.foreground(), s.screen()), (None, Screen::Home), "Esc minimiza o app, nao bloqueia");
        s.key(Key::Escape);
        assert_eq!(s.screen(), Screen::Lock, "Esc na tela inicial bloqueia (como antes)");
    }

    /// Arrasta com amostras a cada 8 ms e `ms` no total (como o toque a 120 Hz).
    fn timed(s: &mut Shell, a: (f32, f32), b: (f32, f32), ms: f32) {
        let n = (ms / 8.0).max(1.0) as usize;
        s.pointer_down(a.0, a.1);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            s.update(0.008);
            s.pointer_move(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
        s.pointer_up(b.0, b.1);
        settle(s);
    }

    #[test]
    fn a_short_fast_flick_changes_pane_but_a_short_slow_drag_does_not() {
        let mut s = home();
        let (w, h) = (s.w as f32, s.h as f32);
        timed(&mut s, (w * 0.5, h * 0.5), (w * 0.5 - w * 0.08, h * 0.5), 900.0);
        assert_eq!(s.pane(), 1, "8% devagar nao troca");
        timed(&mut s, (w * 0.5, h * 0.5), (w * 0.5 - w * 0.08, h * 0.5), 40.0);
        assert_eq!(s.pane(), 2, "8% rapido (flick) troca");
    }

    #[test]
    fn a_fast_short_pull_from_the_top_opens_the_panel_and_a_slow_one_does_not() {
        let mut s = home();
        let h = s.h as f32;
        timed(&mut s, (200.0, 4.0), (200.0, 4.0 + h * 0.06), 900.0);
        assert!(!s.qs_is_open(), "puxao curto e lento nao abre");
        timed(&mut s, (200.0, 4.0), (200.0, 4.0 + h * 0.06), 48.0);
        assert!(s.qs_is_open(), "flick rapido curto abre");
    }

    #[test]
    fn swipe_up_from_the_very_bottom_returns_to_the_middle_pane() {
        let mut s = home();
        let (w, h) = (s.w as f32, s.h as f32);
        timed(&mut s, (w * 0.5, h * 0.5), (w * 0.1, h * 0.5), 100.0);
        assert_eq!(s.pane(), 2);
        timed(&mut s, (w * 0.5, h - 6.0), (w * 0.5, h * 0.5), 200.0);
        assert_eq!(s.pane(), 1, "de baixo para cima volta ao meio");
    }

    #[test]
    fn cancelling_the_touch_undoes_the_gesture() {
        let mut s = home();
        let (w, h) = (s.w as f32, s.h as f32);
        s.pointer_down(w * 0.5, h * 0.5);
        for i in 1..=6 { s.update(0.008); s.pointer_move(w * 0.5 - 30.0 * i as f32, h * 0.5); }
        s.pointer_cancel();
        settle(&mut s);
        assert_eq!(s.pane(), 1, "cancelar volta ao meio");
        s.pointer_down(200.0, 4.0);
        for i in 1..=8 { s.update(0.008); s.pointer_move(200.0, 4.0 + 40.0 * i as f32); }
        s.pointer_cancel();
        settle(&mut s);
        assert!(!s.qs_is_open());
    }

    #[test]
    fn swiping_sideways_changes_panes_and_dots_follow() {
        let mut s = home();
        let (w, h) = (s.w as f32, s.h as f32);
        assert_eq!(s.pane(), 1);
        drag(&mut s, (w * 0.8, h * 0.5), (w * 0.2, h * 0.5)); // para a esquerda -> abertos
        settle(&mut s);
        assert_eq!(s.pane(), 2);
        drag(&mut s, (w * 0.8, h * 0.5), (w * 0.2, h * 0.5)); // nao passa do fim
        settle(&mut s);
        assert_eq!(s.pane(), 2);
        drag(&mut s, (w * 0.2, h * 0.5), (w * 0.8, h * 0.5));
        settle(&mut s);
        assert_eq!(s.pane(), 1);
        drag(&mut s, (w * 0.2, h * 0.5), (w * 0.8, h * 0.5)); // -> Hoje
        settle(&mut s);
        assert_eq!(s.pane(), 0);
        drag(&mut s, (w * 0.5, h * 0.5), (w * 0.55, h * 0.5)); // pequeno: fica
        settle(&mut s);
        assert_eq!(s.pane(), 0);
    }

    #[test]
    fn the_switcher_lists_opens_closes_and_closes_all() {
        let mut s = home();
        let (w, h) = (s.w as f32, s.h as f32);
        let a = open_first(&mut s);
        s.win_minimize();
        settle(&mut s);
        let (r, b) = s.hit_icons[3];
        tap(&mut s, r.cx(), r.cy());
        settle(&mut s);
        s.win_minimize();
        settle(&mut s);
        assert_eq!(s.windows_open(), 2);
        drag(&mut s, (w * 0.8, h * 0.5), (w * 0.2, h * 0.5));
        settle(&mut s);
        assert_eq!((s.pane(), s.win.cards.len()), (2, 2));
        // toca no cartao do app mais recente: ele volta ao primeiro plano
        let (cr, _, _) = s.win.cards[0];
        tap(&mut s, cr.cx(), cr.cy());
        settle(&mut s);
        // a seleção pelo seletor mantém a aba de abertos atrás da janela (ver
        // `selecting_an_open_app_keeps_the_open_apps_pane_behind_it`)
        assert_eq!((s.foreground(), s.pane()), (Some(b), 2));
        s.win_minimize();
        settle(&mut s);
        drag(&mut s, (w * 0.8, h * 0.5), (w * 0.2, h * 0.5));
        settle(&mut s);
        // X do primeiro cartao fecha so ele
        let (_, xb, _) = s.win.cards[0];
        tap(&mut s, xb.cx(), xb.cy());
        settle(&mut s);
        assert_eq!(s.windows_open(), 1);
        assert_eq!(s.win.wins[0].app, a);
        let ca = s.win.close_all.expect("botao Fechar todos");
        tap(&mut s, ca.cx(), ca.cy());
        settle(&mut s);
        assert_eq!((s.windows_open(), s.win.cards.len()), (0, 0));
    }

    #[test]
    fn c3183_close_all_makes_every_window_vanish_at_once_without_animation() {
        let mut s = home();
        let (w, h) = (s.w as f32, s.h as f32);
        for k in [0usize, 3, 5] {
            let (r, _) = s.hit_icons[k];
            tap(&mut s, r.cx(), r.cy());
            settle(&mut s);
            s.win_minimize();
            settle(&mut s);
        }
        assert_eq!(s.windows_open(), 3);
        drag(&mut s, (w * 0.8, h * 0.5), (w * 0.2, h * 0.5));
        settle(&mut s);
        s.render();
        let ca = s.win.close_all.expect("botao Fechar todos");
        s.pointer_down(ca.cx(), ca.cy());
        s.pointer_up(ca.cx(), ca.cy());
        // sem nenhum quadro de animação: já sumiram todas
        assert_eq!((s.windows_open(), s.win.wins.len(), s.foreground()), (0, 0, None));
        assert!(s.win.swipe.is_none() && !s.win.close_all_pending, "nada de fechar uma por uma");
        s.update(1.0 / 60.0);
        s.render();
        assert_eq!((s.windows_open(), s.win.cards.len()), (0, 0));
    }

    #[test]
    fn locking_keeps_apps_open_but_drops_the_foreground_and_the_pile_is_bounded() {
        let mut s = home();
        open_first(&mut s);
        assert!(s.foreground().is_some());
        s.lock_now(); // bloqueia COM o app em primeiro plano
        assert_eq!(s.foreground(), None);
        assert_eq!((s.screen(), s.foreground(), s.windows_open()), (Screen::Lock, None, 1));
        let mut s = home();
        for i in 0..10 {
            s.render();
            let (r, _) = s.hit_icons[i];
            tap(&mut s, r.cx(), r.cy());
            settle(&mut s);
            s.win_minimize();
            settle(&mut s);
        }
        assert_eq!(s.windows_open(), 10, "sem medições de carga ainda, só o teto de segurança vale");
    }

    #[test]
    fn the_clock_window_renders_and_every_state_draws_without_panicking() {
        let mut s = home();
        let (clock_i, _) = s.filtered().iter().enumerate().find(|(_, a)| a.id == AppId::Clock).map(|(i, a)| (i, a.id)).unwrap();
        let r = s.hit_icons[clock_i].0;
        tap(&mut s, r.cx(), r.cy());
        for _ in 0..40 { s.update(0.016); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Clock));
        // sobre o app, o painel de ajustes e o bloqueio nao quebram
        s.pointer_down(100.0, 5.0); s.pointer_move(100.0, 200.0); s.pointer_up(100.0, 300.0);
        for _ in 0..30 { s.update(0.016); s.render(); }
        s.lock_now();
        s.render();
    }

    #[test]
    fn c3152_desktop_session_roundtrip_restores_open_apps_focus_and_pane() {
        let mut source = Shell::new(800, 600);
        source.open_app(AppId::Files);
        source.open_app(AppId::Notes);
        source.minimize_window(AppId::Notes);
        source.open_app(AppId::Settings);
        let snapshot = source.desktop_session_snapshot();
        assert!(snapshot.starts_with("FERDESK/1\n"));
        let mut restored = Shell::new(800, 600);
        assert!(restored.restore_desktop_session(&snapshot));
        assert_eq!(restored.open_windows().len(), 3);
        assert_eq!(restored.foreground(), Some(AppId::Settings));
        assert_eq!(restored.win.resume_after_unlock, restored.win.fg);
        assert_eq!(restored.pane(), source.pane());
    }

    #[test]
    fn c3152_invalid_or_unknown_session_is_rejected_safely() {
        let mut shell = Shell::new(800, 600);
        assert!(!shell.restore_desktop_session("not-a-fer-session"));
        assert!(shell.restore_desktop_session("FERDESK/1\npane=2\nforeground=-1\nwindows=999,abc\n"));
        assert!(shell.open_windows().is_empty());
        assert_eq!(shell.pane(), 2);
    }

    #[test]
    fn c3154_swipe_right_and_left_switch_between_open_windows_with_live_offset() {
        let mut s = home();
        s.open_app(AppId::Files);
        settle(&mut s);
        s.open_app(AppId::Notes);
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Notes));
        let (w, h) = (s.w as f32, s.h as f32);

        // Arrastar para a direita puxa o app anterior da esquerda.
        s.pointer_down(w * 0.5, h * 0.5);
        s.pointer_move(w * 0.5 + 75.0, h * 0.5);
        assert!(s.win.swipe.is_some(), "o vizinho entra durante o gesto");
        assert!(s.win.swipe.as_ref().unwrap().offset.x > 60.0);
        s.pointer_up(w * 0.5 + 75.0, h * 0.5);
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Files));
        assert!(s.win.swipe.is_none());

        // Arrastar para a esquerda puxa de volta o app seguinte pela direita.
        s.pointer_down(w * 0.5, h * 0.5);
        s.pointer_move(w * 0.5 - 75.0, h * 0.5);
        assert!(s.win.swipe.as_ref().unwrap().offset.x < -60.0);
        s.pointer_up(w * 0.5 - 75.0, h * 0.5);
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Notes));
    }

    #[test]
    fn c3154_short_swipe_returns_to_current_window_and_edge_has_no_neighbor() {
        let mut s = home();
        s.open_app(AppId::Files);
        settle(&mut s);
        s.open_app(AppId::Notes);
        settle(&mut s);
        let (w, h) = (s.w as f32, s.h as f32);
        s.pointer_down(w * 0.5, h * 0.5);
        s.pointer_move(w * 0.5 + 35.0, h * 0.5);
        s.pointer_up(w * 0.5 + 35.0, h * 0.5);
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Notes), "abaixo de 60 px retorna ao app atual");
        assert!(s.win.swipe.is_none());

        // C3.193: o app mais antigo puxa o último pela esquerda (carrossel), sem criar janela nova.
        assert!(s.activate_window(AppId::Files));
        settle(&mut s);
        s.pointer_down(w * 0.5, h * 0.5);
        s.pointer_move(w * 0.5 + 90.0, h * 0.5);
        assert!(s.win.swipe.is_some());
        s.pointer_cancel();
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Files));
        assert_eq!(s.open_windows().len(), 2);
    }

    /// C3.193: carrossel sem fim nos dois sentidos, e com uma janela só não há vizinho.
    #[test]
    fn c3193_swipe_wraps_around_like_a_carousel_in_both_directions() {
        let mut s = home();
        for app in [AppId::Files, AppId::Notes, AppId::Settings] { s.open_app(app); settle(&mut s); }
        let (w, h) = (s.w as f32, s.h as f32);
        let swipe = |s: &mut Shell, dx: f32| {
            s.pointer_down(w * 0.5, h * 0.5);
            s.pointer_move(w * 0.5 + dx, h * 0.5);
            s.pointer_up(w * 0.5 + dx, h * 0.5);
            settle(s);
        };
        assert_eq!(s.foreground(), Some(AppId::Settings));
        // para a esquerda: depois da última vem a primeira, e segue girando
        swipe(&mut s, -90.0);
        assert_eq!(s.foreground(), Some(AppId::Files));
        swipe(&mut s, -90.0);
        assert_eq!(s.foreground(), Some(AppId::Notes));
        swipe(&mut s, -90.0);
        assert_eq!(s.foreground(), Some(AppId::Settings));
        swipe(&mut s, -90.0);
        assert_eq!(s.foreground(), Some(AppId::Files), "volta ao começo de novo");
        // para a direita: antes da primeira vem a última
        swipe(&mut s, 90.0);
        assert_eq!(s.foreground(), Some(AppId::Settings));
        swipe(&mut s, 90.0);
        assert_eq!(s.foreground(), Some(AppId::Notes));
        assert_eq!(s.open_windows().len(), 3, "girar não abre nem fecha janelas");

        // o dedo vai para um lado e volta para o outro no mesmo gesto: entra a vizinha do outro lado
        s.pointer_down(w * 0.5, h * 0.5);
        s.pointer_move(w * 0.5 + 80.0, h * 0.5);
        assert_eq!(s.win.swipe.as_ref().map(|sw| sw.direction), Some(1));
        s.pointer_move(w * 0.5 - 80.0, h * 0.5);
        assert_eq!(s.win.swipe.as_ref().map(|sw| sw.direction), Some(-1));
        s.pointer_up(w * 0.5 - 80.0, h * 0.5);
        settle(&mut s);
        assert_eq!(s.foreground(), Some(AppId::Settings), "Notes -> a seguinte (Settings)");

        // uma janela só: nada para puxar
        let mut one = home();
        one.open_app(AppId::Notes);
        settle(&mut one);
        one.pointer_down(w * 0.5, h * 0.5);
        one.pointer_move(w * 0.5 - 90.0, h * 0.5);
        assert!(one.win.swipe.is_none());
        one.pointer_cancel();
    }


    #[test]
    fn swipe_away_pauses_video_and_releases_its_external_audio_session() {
        let mut s = home();
        s.win_open(AppId::Videos, Rect::new(10.0, 10.0, 40.0, 40.0));
        settle(&mut s);
        let video_id = s.win.fg.unwrap();
        s.video.area = Some(Rect::new(0.0, 0.0, 300.0, 200.0));
        s.video_open("/videos/teste.mp4");
        let _ = s.take_video_cmd();
        s.video_opened("/videos/teste.mp4", Ok(VideoInfo { width: 1280, height: 720, secs: 60.0, has_audio: true, codec: "H.264" }));
        // a GUI atende o pedido de abrir o áudio do vídeo (sem isso ele ficava pendente até o fim do teste)
        assert_eq!(s.take_music_open_request().as_deref(), Some("/videos/teste.mp4"));
        s.music_opened("/videos/teste.mp4", Ok(MusicTrack { artist: String::new(), album: String::new(), title: "Teste".into(), secs: 60.0, peaks: Vec::new(), path: "/videos/teste.mp4".into() }));
        assert!(s.video.playing && s.music_playing());
        s.music_audio_clock(13.4);
        s.win_open(AppId::Music, Rect::new(10.0, 10.0, 40.0, 40.0));
        settle(&mut s);
        let music_id = s.win.fg.unwrap();
        // C3.190: com outro app na frente o vídeo fica fora da tela mas o SOM continua; a posição que
        // importa é a do instante do swipe.
        let at = s.music_pos();
        assert!(at > 13.4, "o som do vídeo seguiu tocando com outro app na frente");
        // Força a origem a ser a janela Vídeos e conclui um swipe para a janela Música vizinha.
        s.win.fg = Some(video_id);
        s.win_swipe_begin(video_id, music_id, -1, -90.0);
        s.win_swipe_release(-90.0);
        settle(&mut s);
        assert_eq!(s.win.fg, Some(music_id));
        assert!(!s.video.playing, "o vídeo sai pausado quando perde o primeiro plano por swipe");
        assert_eq!(s.music_external_owner(), Some(crate::shell::music::ExternalMediaOwner::Video), "a sessão externa fica preservada, mas pausada");
        assert!(!s.music_playing(), "a sessão de áudio fica pausada enquanto a janela está fora");
        // a animação do swipe ainda corre alguns quadros com o vídeo tocando; o que vale é que imagem e som
        // param juntos no mesmo instante
        let paused_at = s.music_pos();
        assert!(paused_at >= at && paused_at < at + 0.5, "pausa no instante do swipe");
        assert!((s.video.clock - paused_at).abs() < 0.01, "posição do vídeo preservada ao sair da janela");
        assert!(s.activate_window(AppId::Videos));
        s.video_toggle();
        assert_eq!(s.music_external_owner(), Some(crate::shell::music::ExternalMediaOwner::Video));
        assert!(s.take_music_open_request().is_none(), "retomar a mesma sessão não reabre nem perde o buffer");
        assert!(s.music_playing(), "o áudio volta ao tocar novamente no app");
        assert!((s.music_pos() - paused_at).abs() < 0.01, "retoma no mesmo PTS preservado");
    }

}
