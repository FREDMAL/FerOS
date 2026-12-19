//! App **Vídeos**: biblioteca de filmes no visual escuro/roxo (trilho de ícones à esquerda, grade de capas, chips e
//! controles embaixo) e o player dentro do próprio app.
//!
//! * A GUI varre os pendrives, `/videos` e `/downloads` (`vids_add`), lê duração/resolução de cada arquivo e faz a
//!   capa com um quadro do próprio vídeo (`vids_poster_request`/`vids_poster`). Nada é inventado: cada capa mostra a
//!   duração e a resolução reais; a estrela marca os **Favoritos** (não há "nota" nos arquivos).
//! * C27.5: um toque seleciona a capa e o segundo abre; segurar marca e abre o menu (ver `vids/sel.rs`).
//! * Trilho: Início (vistos por último primeiro), Biblioteca (A–Z), Pastas (agrupado pela pasta).
//! * Chips: Favoritos e Carregados recentemente (abertos por último). Controles: anterior, recomeçar, próximo, som e
//!   tela cheia (abre o player do vídeo atual).
//! * O player usa o mesmo motor do navegador (`super::video`): pendrive lido aos pedaços, qualquer resolução que caiba
//!   na memória, som pelo player de música.
//! * Favoritos e vistos recentemente ficam em `/config/videos.cfg` (a GUI grava: `take_vids_cfg`).
use super::*;
use core::cell::RefCell;

/// C27.5: seleção, menu e os quadradinhos.
pub(super) mod sel;
/// C28: tela cheia do player (animação).
pub(super) mod fs;

/// C28: tocando há tanto tempo sem ninguém mexer, o player entra sozinho em tela cheia.
pub const AUTO_FULL_SECS: f32 = 60.0;

/// O que a GUI descobre de cada vídeo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VidMeta { pub path: String, pub size: u64, pub secs: f32, pub width: u32, pub height: u32, pub codec: String }

pub(super) struct VItem { pub m: VidMeta, pub poster: Option<Canvas>, pub asked: bool }

/// Tamanho da capa pedido à GUI (2:3).
pub const POSTER_W: usize = 200;
pub const POSTER_H: usize = 300;
const MAX_RECENT: usize = 30;
const MAX_ITEMS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VHit { Card(usize), Star(usize), Tab(u8), Chip(u8), Prev, Replay, Next, Vol, Full, Rescan }

#[derive(Default)]
pub(super) struct VidsState {
    pub items: Vec<VItem>,
    /// Trilho: 0 Início, 1 Biblioteca, 2 Pastas.
    pub tab: u8,
    /// Chip ligado: 0 nenhum, 1 Favoritos, 2 Carregados recentemente.
    pub chip: u8,
    pub favs: Vec<String>,
    pub recent: Vec<String>,
    pub scroll: f32,
    /// Arraste da grade: (y inicial, rolagem inicial, virou arraste).
    pub drag: Option<(f32, f32, bool)>,
    /// Player aberto (com o caminho do vídeo atual).
    pub player: bool,
    pub cur: Option<String>,
    /// Controles do player visíveis (somem sozinhos em tela cheia) e quando foram mostrados.
    pub controls_t: f32,
    pub scanning: bool,
    pub scan_req: bool,
    pub scanned_once: bool,
    pub cfg_dirty: bool,
    /// Volume antes de silenciar (botão de som).
    pub muted_from: Option<f32>,
    /// C3.181: o toque atual começou na barra de progresso do player (arrastar pula no vídeo).
    pub scrubbing: bool,
    /// C27.5: capa selecionada, marcadas e o menu.
    pub pick: sel::VSel,
    hits: RefCell<Vec<(Rect, VHit)>>,
    max_scroll: core::cell::Cell<f32>,
    /// C3.187: a biblioteca em processo próprio (lado da interface; o player continua aqui).
    pub remote: super::webremote::AppRemote,
    /// C3.187, lado do app: pedidos para a interface (tocar, mudo, favoritos).
    pub out: Vec<crate::filesproto::Op>,
    /// C28: tela cheia: a animação, de onde o vídeo saiu (área na janela), segundos tocando sem ninguém mexer (entra
    /// sozinho em [`AUTO_FULL_SECS`]) e se o usuário saiu da tela cheia neste vídeo (aí não entra sozinho de novo).
    pub fs: fs::FullscreenAnim,
    pub fs_from: Rect,
    pub fs_idle: f32,
    pub fs_seen_t: f32,
    pub fs_auto_off: bool,
}

fn title_of(path: &str) -> String {
    let f = path.rsplit('/').next().unwrap_or(path);
    let stem = f.rsplit_once('.').map_or(f, |x| x.0);
    let t: String = stem.chars().map(|c| if c == '_' || c == '.' { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { String::from(f) } else { t }
}
fn folder_of(path: &str) -> &str { path.rsplit_once('/').map_or("/", |x| if x.0.is_empty() { "/" } else { x.0 }) }
/// "1h 32m", "48m", "3m 05s".
pub(super) fn dur(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}h {m:02}m") } else if m >= 10 { format!("{m}m") } else { format!("{m}m {sec:02}s") }
}
/// "8K", "4K", "1440p", "1080p", "720p", "480p".
pub(super) fn res_label(w: u32, h: u32) -> String {
    let (lo, hi) = (w.min(h), w.max(h));
    if hi >= 7000 { "8K".into() } else if hi >= 3800 { "4K".into() } else if lo >= 1400 { "1440p".into() } else if lo >= 1000 { "1080p".into() } else if lo >= 700 { "720p".into() } else if lo > 0 { format!("{lo}p") } else { String::new() }
}

impl VidsState {
    /// Começa na Biblioteca (o ícone de "play" do trilho, como na foto).
    pub fn new() -> VidsState { VidsState { tab: 1, ..Default::default() } }
    /// Índices na ordem mostrada (trilho + chip).
    pub fn visible(&self) -> Vec<usize> {
        let idx = |p: &String| self.items.iter().position(|i| &i.m.path == p);
        match self.chip {
            1 => return self.favs.iter().filter_map(idx).collect(),
            2 => return self.recent.iter().filter_map(idx).collect(),
            _ => {}
        }
        let mut v: Vec<usize> = (0..self.items.len()).collect();
        match self.tab {
            0 => {
                // vistos por último primeiro, depois o resto na ordem em que foram achados
                let mut out: Vec<usize> = self.recent.iter().filter_map(idx).collect();
                for i in v { if !out.contains(&i) { out.push(i); } }
                out
            }
            1 => { v.sort_by_key(|&i| title_of(&self.items[i].m.path).to_lowercase()); v }
            _ => { v.sort_by_key(|&i| (folder_of(&self.items[i].m.path).to_lowercase(), title_of(&self.items[i].m.path).to_lowercase())); v }
        }
    }
    fn cfg_text(&self) -> String {
        let mut t = String::from("# app Vídeos: favoritos e vistos recentemente\n");
        for f in &self.favs { t.push_str("fav\t"); t.push_str(f); t.push('\n'); }
        for r in &self.recent { t.push_str("rec\t"); t.push_str(r); t.push('\n'); }
        t
    }
}

// ───────────── layout ─────────────
pub(super) struct VLay { pub rail: [Rect; 3], pub rescan: Rect, pub grid: Rect, pub bar: Rect, pub chips: [Rect; 2], pub ctrls: [Rect; 5], pub cols: usize, pub cw: f32, pub ch: f32, pub gap: f32 }
pub(super) fn lay(body: Rect, u: f32) -> VLay {
    let rw = 72.0 * u;
    let bh = 60.0 * u;
    // a faixa de baixo (36 u) é do gesto de minimizar: a barra fica acima dela
    let edge = 36.0 * u;
    let rail = [0, 1, 2].map(|i| Rect::new(body.x + 12.0 * u, body.y + body.h * 0.5 - 100.0 * u + i as f32 * 66.0 * u, rw - 24.0 * u, rw - 24.0 * u));
    let bar = Rect::new(body.x + rw, body.y + body.h - edge - bh, body.w - rw, bh);
    let rescan = Rect::new(body.x + 12.0 * u, bar.y + 6.0 * u, rw - 24.0 * u, bh - 12.0 * u);
    let grid = Rect::new(body.x + rw + 8.0 * u, body.y + 14.0 * u, body.w - rw - 22.0 * u, bar.y - body.y - 20.0 * u);
    let c1 = Rect::new(bar.x + 16.0 * u, bar.cy() - 17.0 * u, 108.0 * u, 34.0 * u);
    let c2 = Rect::new(c1.x + c1.w + 10.0 * u, c1.y, 218.0 * u, 34.0 * u);
    let cs = 46.0 * u;
    let ctrls = [0, 1, 2, 3, 4].map(|i| Rect::new(bar.x + bar.w - 18.0 * u - (5 - i) as f32 * cs, bar.cy() - cs * 0.5, cs, cs));
    // capas de ~150-170 u de largura (6 colunas numa tela de 1024+)
    let gap = 18.0 * u;
    let cols = (((grid.w + gap) / (150.0 * u + gap)) as usize).clamp(2, 10);
    let cw = (grid.w - gap * (cols - 1) as f32) / cols as f32;
    let ch = cw * 1.5 + 54.0 * u;
    VLay { rail, rescan, grid, bar, chips: [c1, c2], ctrls, cols, cw, ch, gap }
}
fn card_rect(l: &VLay, k: usize, scroll: f32) -> Rect {
    let (r, c) = (k / l.cols, k % l.cols);
    Rect::new(l.grid.x + c as f32 * (l.cw + l.gap), l.grid.y + r as f32 * (l.ch + l.gap * 0.6) - scroll, l.cw, l.ch)
}

// ───────────── desenho ─────────────
const BG: u32 = 0xff17_1520;
const RAIL: u32 = 0xff1e_1b29;
const PURPLE: (u8, u8, u8) = (0xb3, 0x5c, 0xff);
const PURPLE2: (u8, u8, u8) = (0x78, 0x3c, 0xe6);
const STAR: (u8, u8, u8) = (0xff, 0xc8, 0x3a);
fn c32(c: u32) -> Color { argb((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8) }

fn star_path(cx: f32, cy: f32, r: f32) -> Vec<(f32, f32)> {
    (0..10).map(|i| { let a = -core::f32::consts::FRAC_PI_2 + i as f32 * core::f32::consts::PI / 5.0; let rr = if i % 2 == 0 { r } else { r * 0.45 }; (cx + rr * libm::cosf(a), cy + rr * libm::sinf(a)) }).collect()
}
fn draw_star(cv: &mut Canvas, cx: f32, cy: f32, r: f32, filled: bool, u: f32) {
    let p = star_path(cx, cy, r);
    let col = rgb(STAR.0, STAR.1, STAR.2);
    if filled { for i in 0..10 { let j = (i + 1) % 10; cv.tri((cx, cy), p[i], p[j], col); } }
    let mut closed = p.clone();
    closed.push(p[0]);
    cv.polyline(&closed, 1.4 * u, if filled { col } else { argb(200, 255, 255, 255) });
}

fn rail_icon(cv: &mut Canvas, r: Rect, kind: u8, on: bool, u: f32) {
    if on {
        cv.rrect(r, 14.0 * u, Paint::VGrad(rgb(PURPLE.0, PURPLE.1, PURPLE.2), rgb(PURPLE2.0, PURPLE2.1, PURPLE2.2)), 1.0);
    }
    let c = if on { WHITE } else { rgb(0xc8, 0xc4, 0xd8) };
    let (x, y, k) = (r.cx(), r.cy(), 9.0 * u);
    match kind {
        0 => { // casa
            cv.polyline(&[(x - k * 1.15, y - k * 0.05), (x, y - k * 1.1), (x + k * 1.15, y - k * 0.05)], 2.2 * u, c);
            cv.polyline(&[(x - k * 0.8, y - k * 0.3), (x - k * 0.8, y + k), (x + k * 0.8, y + k), (x + k * 0.8, y - k * 0.3)], 2.2 * u, c);
        }
        1 => { cv.tri((x - k * 0.6, y - k), (x - k * 0.6, y + k), (x + k, y), c); }
        _ => { // pasta
            cv.polyline(&[(x - k * 1.1, y + k * 0.85), (x - k * 1.1, y - k * 0.85), (x - k * 0.3, y - k * 0.85), (x, y - k * 0.5), (x + k * 1.1, y - k * 0.5), (x + k * 1.1, y + k * 0.85), (x - k * 1.1, y + k * 0.85)], 2.2 * u, c);
        }
    }
}

fn ctrl_icon(cv: &mut Canvas, r: Rect, kind: u8, muted: bool, u: f32) {
    let (x, y, k) = (r.cx(), r.cy(), 9.0 * u);
    let c = rgb(0xec, 0xea, 0xf4);
    match kind {
        0 => { cv.rrect(Rect::new(x - k, y - k, 2.6 * u, 2.0 * k), 1.0 * u, Paint::Solid(c), 1.0); cv.tri((x + k, y - k), (x + k, y + k), (x - k * 0.55, y), c); }
        1 => { cv.arc(x, y, k * 0.95, 0.6, 5.6, 2.4 * u, c); cv.tri((x + k * 0.35, y - k * 1.45), (x + k * 1.25, y - k * 0.9), (x + k * 0.35, y - k * 0.25), c); }
        2 => { cv.tri((x - k, y - k), (x - k, y + k), (x + k * 0.55, y), c); cv.rrect(Rect::new(x + k - 2.6 * u, y - k, 2.6 * u, 2.0 * k), 1.0 * u, Paint::Solid(c), 1.0); }
        3 => {
            cv.polyline(&[(x - k, y - k * 0.4), (x - k * 0.45, y - k * 0.4), (x + k * 0.15, y - k), (x + k * 0.15, y + k), (x - k * 0.45, y + k * 0.4), (x - k, y + k * 0.4), (x - k, y - k * 0.4)], 2.0 * u, c);
            if muted { cv.line(x + k * 0.5, y - k * 0.45, x + k * 1.2, y + k * 0.45, 2.0 * u, c); cv.line(x + k * 1.2, y - k * 0.45, x + k * 0.5, y + k * 0.45, 2.0 * u, c); }
            else { cv.arc(x + k * 0.2, y, k * 0.6, -0.9, 0.9, 1.8 * u, c); cv.arc(x + k * 0.2, y, k * 1.05, -0.9, 0.9, 1.8 * u, c); }
        }
        _ => {
            let (a, b) = (k, k * 0.45);
            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                cv.polyline(&[(x + sx * a, y + sy * b), (x + sx * a, y + sy * a), (x + sx * b, y + sy * a)], 2.2 * u, c);
            }
        }
    }
}

/// C3.181: seta circular com "10" (voltar/avançar 10 s).
fn skip_icon(cv: &mut Canvas, fonts: &mut Fonts, r: Rect, fwd: bool, u: f32) {
    let (x, y, k) = (r.cx(), r.cy(), 13.0 * u);
    let c = rgb(0xec, 0xea, 0xf4);
    // arco de ~300° aberto em cima; a ponta da seta fica na abertura, apontando para o lado do pulo
    // ângulos com y para baixo: o topo é -π/2; abertura de ~45° em cima
    let (a0, a1) = (-1.17f32, 4.31f32);
    cv.arc(x, y, k, a0, a1, 2.2 * u, c);
    // avançar: a seta fecha o arco no sentido horário (ponta à esquerda da abertura, apontando para a direita)
    let ang = if fwd { a1 } else { a0 };
    let (px, py) = (x + k * libm::cosf(ang), y + k * libm::sinf(ang));
    let s = if fwd { 1.0 } else { -1.0 };
    cv.tri((px + s * 6.0 * u, py), (px - s * 1.0 * u, py - 5.5 * u), (px - s * 1.0 * u, py + 5.5 * u), c);
    cv.text(fonts, Weight::Semi, 11.0 * u, "10", x, y - 7.0 * u, Align::Center, c);
}

/// Capa sem quadro ainda: gradiente roxo com o título.
fn placeholder(cv: &mut Canvas, fonts: &mut Fonts, r: Rect, title: &str, u: f32, seed: usize) {
    let hues = [(0x5b, 0x3c, 0xc4, 0x2a, 0x1c, 0x6a), (0x3c, 0x5a, 0xc4, 0x1a, 0x24, 0x5a), (0x8a, 0x3c, 0xb4, 0x36, 0x16, 0x50), (0x2f, 0x7a, 0x9a, 0x14, 0x2c, 0x44)];
    let h = hues[seed % hues.len()];
    cv.rrect(r, 10.0 * u, Paint::VGrad(rgb(h.0, h.1, h.2), rgb(h.3, h.4, h.5)), 1.0);
    let words: Vec<&str> = title.split_whitespace().collect();
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in words { let t = if cur.is_empty() { String::from(w) } else { format!("{cur} {w}") }; if fonts.width(Weight::Semi, 20.0 * u, &t) > r.w - 20.0 * u && !cur.is_empty() { lines.push(core::mem::take(&mut cur)); cur = String::from(w); } else { cur = t; } }
    if !cur.is_empty() { lines.push(cur); }
    lines.truncate(4);
    let y0 = r.cy() - lines.len() as f32 * 13.0 * u;
    for (i, l) in lines.iter().enumerate() {
        let l = super::files::fit(fonts, Weight::Semi, 20.0 * u, l, r.w - 16.0 * u);
        cv.text(fonts, Weight::Semi, 20.0 * u, &l, r.cx(), y0 + i as f32 * 26.0 * u, Align::Center, WHITE);
    }
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &VidsState, vs: &super::video::VideoState, volume: f32, time: f32) {
    // C22.9: o player pinta o próprio fundo (preto): sem a passada a mais do fundo da biblioteca
    if st.player { draw_player(cv, fonts, u, body, st, vs, time); return; }
    cv.rrect(body, 0.0, Paint::Solid(c32(BG)), 1.0);
    let l = lay(body, u);
    let mut hits = st.hits.borrow_mut();
    hits.clear();
    // trilho
    cv.rrect(Rect::new(body.x, body.y, 72.0 * u, body.h), 0.0, Paint::Solid(c32(RAIL)), 1.0);
    for (i, r) in l.rail.iter().enumerate() { rail_icon(cv, *r, i as u8, st.chip == 0 && st.tab == i as u8, u); hits.push((*r, VHit::Tab(i as u8))); }
    // atualizar (varrer de novo): quatro pontos, como na foto
    { let (x, y, d) = (l.rescan.cx(), l.rescan.cy(), 6.0 * u); let c = if st.scanning { rgb(PURPLE.0, PURPLE.1, PURPLE.2) } else { rgb(0xc8, 0xc4, 0xd8) };
      for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] { cv.circle(x + sx * d, y + sy * d, 3.0 * u, Paint::Solid(c), 1.0); }
      hits.push((l.rescan, VHit::Rescan)); }
    // grade
    let vis = st.visible();
    let rows = vis.len().div_ceil(l.cols);
    let content = rows as f32 * (l.ch + l.gap * 0.6);
    st.max_scroll.set((content - l.grid.h).max(0.0));
    let scroll = st.scroll.clamp(0.0, st.max_scroll.get());
    let clip0 = cv.get_clip();
    cv.clip_intersect(Rect::new(body.x + 72.0 * u, body.y, body.w - 72.0 * u, l.bar.y - body.y));
    if vis.is_empty() {
        let msg = if st.scanning { "Procurando vídeos nos pendrives e nas pastas…" } else if st.chip == 1 { "Nenhum favorito ainda: toque na estrela de uma capa." } else if st.chip == 2 { "Nenhum vídeo aberto ainda." } else { "Nenhum vídeo encontrado. Coloque filmes num pendrive ou em /videos." };
        cv.text(fonts, Weight::Regular, 17.0 * u, msg, l.grid.cx(), l.grid.y + l.grid.h * 0.4, Align::Center, rgb(0xa9, 0xa6, 0xb8));
    }
    for (k, &i) in vis.iter().enumerate() {
        let r = card_rect(&l, k, scroll);
        if r.y + r.h < l.grid.y - 20.0 * u || r.y > l.bar.y { continue; }
        let it = &st.items[i];
        let pr = Rect::new(r.x, r.y, r.w, r.w * 1.5);
        let title = title_of(&it.m.path);
        match &it.poster { Some(p) => cv.blit_scaled(p, pr, 10.0 * u, 1.0), None => placeholder(cv, fonts, pr, &title, u, i) }
        let fav = st.favs.contains(&it.m.path);
        // estrela de favorito no canto da capa
        let sr = Rect::new(pr.x + pr.w - 34.0 * u, pr.y + 6.0 * u, 28.0 * u, 28.0 * u);
        if fav || true { cv.circle(sr.cx(), sr.cy(), 13.0 * u, Paint::Solid(argb(if fav { 150 } else { 90 }, 0, 0, 0)), 1.0); draw_star(cv, sr.cx(), sr.cy(), 9.0 * u, fav, u); }
        sel::draw_card(cv, u, st, &it.m.path, pr); // C27.5
        // vídeo tocando agora: barrinha roxa embaixo da capa
        if st.cur.as_deref() == Some(it.m.path.as_str()) { cv.rrect(Rect::new(pr.x + 4.0 * u, pr.y + pr.h + 3.0 * u, pr.w * 0.5, 3.0 * u), 1.5 * u, Paint::Solid(rgb(PURPLE.0, PURPLE.1, PURPLE.2)), 1.0); }
        let tt = super::files::fit(fonts, Weight::Semi, 16.0 * u, &title, r.w);
        cv.text(fonts, Weight::Semi, 16.0 * u, &tt, r.x, pr.y + pr.h + 9.0 * u, Align::Left, WHITE);
        let mut info = if it.m.secs > 0.0 { dur(it.m.secs) } else { String::from("—") };
        let rl = res_label(it.m.width, it.m.height);
        if !rl.is_empty() { info.push_str(" · "); info.push_str(&rl); }
        if st.tab == 2 { let f = folder_of(&it.m.path); info = format!("{info} · {}", f.rsplit('/').next().unwrap_or(f)); }
        let info = super::files::fit(fonts, Weight::Regular, 14.0 * u, &info, r.w - if fav { 22.0 * u } else { 0.0 });
        cv.text(fonts, Weight::Regular, 14.0 * u, &info, r.x, pr.y + pr.h + 31.0 * u, Align::Left, rgb(0xd8, 0xd5, 0xe4));
        if fav { let w = fonts.width(Weight::Regular, 14.0 * u, &info); draw_star(cv, r.x + w + 12.0 * u, pr.y + pr.h + 40.0 * u, 6.5 * u, true, u); }
        // área de toque só na parte visível da grade; a estrela vem depois (o toque procura de trás para frente)
        let y2 = (r.y + r.h).min(l.bar.y);
        if y2 > r.y.max(l.grid.y - 14.0 * u) { let y1 = r.y.max(l.grid.y - 14.0 * u); hits.push((Rect::new(r.x, y1, r.w, y2 - y1), VHit::Card(i))); }
        if sr.y + sr.h < l.bar.y && sr.y > l.grid.y - 14.0 * u { hits.push((sr.inset(-6.0 * u), VHit::Star(i))); }
    }
    // barra de rolagem fininha
    if st.max_scroll.get() > 0.0 {
        let tr = Rect::new(l.grid.x + l.grid.w + 6.0 * u, l.grid.y, 4.0 * u, l.grid.h);
        let th = (tr.h * l.grid.h / content).clamp(30.0 * u, tr.h);
        let ty = tr.y + (tr.h - th) * (scroll / st.max_scroll.get());
        cv.rrect(Rect::new(tr.x, ty, tr.w, th), 2.0 * u, Paint::Solid(argb(110, 255, 255, 255)), 1.0);
    }
    cv.set_clip_raw(clip0);
    if sel::draw_bar(cv, fonts, u, st, &l) { sel::draw_menu(cv, fonts, u, body, st); return; }
    // barra de baixo
    cv.line(l.bar.x, l.bar.y, l.bar.x + l.bar.w, l.bar.y, 1.0, argb(30, 255, 255, 255));
    for (i, (r, name)) in l.chips.iter().zip(["Favoritos", "Carregados recentemente"]).enumerate() {
        let on = st.chip == i as u8 + 1;
        if on { cv.rrect(*r, r.h * 0.5, Paint::VGrad(rgb(PURPLE.0, PURPLE.1, PURPLE.2), rgb(PURPLE2.0, PURPLE2.1, PURPLE2.2)), 1.0); } else { cv.rrect(*r, r.h * 0.5, Paint::Solid(rgb(0x33, 0x30, 0x40)), 1.0); }
        cv.text(fonts, Weight::Regular, 15.0 * u, name, r.cx(), r.y + 7.0 * u, Align::Center, WHITE);
        hits.push((*r, VHit::Chip(i as u8 + 1)));
    }
    let muted = volume <= 0.001;
    for (i, r) in l.ctrls.iter().enumerate() {
        ctrl_icon(cv, *r, i as u8, muted, u);
        hits.push((*r, [VHit::Prev, VHit::Replay, VHit::Next, VHit::Vol, VHit::Full][i]));
    }
    if st.scanning {
        let n = st.items.len();
        let t = format!("Procurando… {n} vídeos");
        cv.text(fonts, Weight::Regular, 13.0 * u, &t, l.chips[1].x + l.chips[1].w + 16.0 * u, l.bar.cy() - 9.0 * u, Align::Left, rgb(0xa9, 0xa6, 0xb8));
    }
}

/// Área do quadro no player e barra de controles.
pub(super) struct PLay { pub area: Rect, pub bar: Rect, pub seek: Rect, pub back: Rect, pub prev: Rect, pub rew: Rect, pub play: Rect, pub fwd: Rect, pub next: Rect, pub star: Rect, pub full: Rect }
impl PLay {
    /// C28: a barra de controles inteira descida `dy` (recolhendo na animação da tela cheia).
    pub fn bar_moved(&self, dy: f32) -> PLay {
        let m = |r: Rect| Rect::new(r.x, r.y + dy, r.w, r.h);
        PLay { area: self.area, bar: m(self.bar), seek: m(self.seek), back: m(self.back), prev: m(self.prev), rew: m(self.rew), play: m(self.play), fwd: m(self.fwd), next: m(self.next), star: m(self.star), full: m(self.full) }
    }
    /// C3.181: trilho da barra de progresso (sem o texto do tempo à direita).
    pub fn track(&self, u: f32) -> Rect { Rect::new(self.seek.x, self.seek.y, self.seek.w - 120.0 * u, self.seek.h) }
    /// Área de toque da barra: bem mais alta que o trilho (dedo no tablet).
    pub fn grab(&self, u: f32) -> Rect { let t = self.track(u); Rect::new(t.x - 14.0 * u, t.y - 14.0 * u, t.w + 28.0 * u, t.h + 26.0 * u) }
    /// Fração (0..1) da duração no ponto `x`.
    pub fn frac_at(&self, x: f32, u: f32) -> f32 { let t = self.track(u); if t.w <= 0.0 { 0.0 } else { ((x - t.x) / t.w).clamp(0.0, 1.0) } }
}
pub(super) fn player_lay(body: Rect, u: f32, controls: bool) -> PLay {
    let ch = 88.0 * u;
    let edge = 36.0 * u;
    // C22.9: o vídeo fica abaixo da faixa do título (36 px), que é semitransparente: por cima do vídeo ela recusava o
    // plano direto e, enquanto os controles apareciam, cada quadro ia pelo caminho RGB com a tela inteira redesenhada
    let top = 36.0 * u;
    let area = if controls { Rect::new(body.x, body.y + top, body.w, body.h - ch - edge - top) } else { body };
    let bar = Rect::new(body.x, body.y + body.h - ch - edge, body.w, ch + edge);
    let seek = Rect::new(bar.x + 24.0 * u, bar.y + 12.0 * u, bar.w - 48.0 * u, 18.0 * u);
    let by = bar.y + 40.0 * u;
    let s = 44.0 * u;
    let back = Rect::new(bar.x + 18.0 * u, by, s, s);
    let play = Rect::new(bar.cx() - s * 0.5, by, s, s);
    // C3.181: anterior · voltar 10 s · tocar · avançar 10 s · próximo
    let rew = Rect::new(play.x - s - 18.0 * u, by, s, s);
    let fwd = Rect::new(play.x + s + 18.0 * u, by, s, s);
    let prev = Rect::new(rew.x - s - 18.0 * u, by, s, s);
    let next = Rect::new(fwd.x + s + 18.0 * u, by, s, s);
    let star = Rect::new(bar.x + bar.w - s - 18.0 * u, by, s, s);
    // C28: tela cheia, à esquerda da estrela
    let full = Rect::new(star.x - s - 14.0 * u, by, s, s);
    PLay { area, bar, seek, back, prev, rew, play, fwd, next, star, full }
}

/// C28: como o player é desenhado. Na janela, com a tela cheia aberta (ou abrindo), o vídeo é desenhado por cima de
/// tudo ([`Shell::draw_vids_fullscreen`]) e a janela só mostra as barras recolhendo; parado em tela cheia, o player
/// inteiro vai por cima de tudo, com os controles flutuando sobre o vídeo.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum PMode { Janela, Recolhendo, PorCima }

fn draw_player(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &VidsState, vs: &super::video::VideoState, time: f32) {
    let mode = if st.fs.on() { PMode::Recolhendo } else { PMode::Janela };
    draw_player_ex(cv, fonts, u, body, st, vs, time, mode);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_player_ex(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &VidsState, vs: &super::video::VideoState, time: f32, mode: PMode) {
    let controls = time - st.controls_t < 4.0 || !vs.playing;
    let pl0 = player_lay(body, u, true);
    cv.rrect(body, 0.0, Paint::Solid(rgb(0, 0, 0)), 1.0);
    let mine = st.cur.is_some() && vs.path == st.cur;
    // barras recolhendo: a de cima sobe (com o cabeçalho da janela junto), a de baixo desce
    let (top_dy, bot_dy) = match mode { PMode::Recolhendo => (st.fs.top_bar_offset * (36.0 * u + body.y), st.fs.bot_bar_offset * (pl0.bar.h + 4.0 * u)), _ => (0.0, 0.0) };
    let pl = pl0.bar_moved(bot_dy);
    let drew = match mode {
        PMode::Recolhendo => true,
        PMode::PorCima => mine && vs.draw_frame(cv, body),
        PMode::Janela => mine && vs.draw_frame(cv, if controls { pl.area } else { body }),
    };
    match drew {
        true => {}
        false => {
            let msg = if mine && !vs.status.is_empty() { vs.status.as_str() } else if mine && vs.info.is_some_and(|i| i.width == 0) { "Este arquivo só tem som: tocando o áudio." } else { "Abrindo o vídeo…" };
            let m = super::files::fit(fonts, Weight::Regular, 16.0 * u, msg, pl.area.w - 40.0 * u);
            cv.text(fonts, Weight::Regular, 16.0 * u, &m, pl.area.cx(), pl.area.cy() - 10.0 * u, Align::Center, rgb(0xa9, 0xa6, 0xb8));
        }
    }
    if !controls && mode != PMode::Recolhendo { return; }
    if mode == PMode::Recolhendo && st.fs.bot_bar_offset >= 1.0 { return; }
    let over = mode == PMode::PorCima;
    // C22.9: o que muda com o segundo (trilho, bolinha, "m:ss / m:ss") e quando os controles somem sozinhos
    if mine {
        let sk = pl.seek;
        vs.pos_rect.set(Some(Rect::new(sk.x - 14.0 * u, sk.y - 6.0 * u, sk.w + 28.0 * u, sk.h + 12.0 * u)));
        if vs.playing { vs.ui_until.set(st.controls_t + 4.0); }
    }
    let title = st.cur.as_deref().map(title_of).unwrap_or_default();
    let info = vs.info.filter(|_| mine);
    let mut top = title.clone();
    if let Some(i) = info { if i.width > 0 { top = format!("{top} · {} · {}", res_label(i.width, i.height), i.codec); } }
    let top = super::files::fit(fonts, Weight::Semi, 16.0 * u, &top, body.w - 40.0 * u);
    cv.rrect(Rect::new(body.x, body.y + top_dy, body.w, 36.0 * u), 0.0, Paint::Solid(argb(if over { 150 } else { 120 }, 0, 0, 0)), 1.0);
    cv.text(fonts, Weight::Semi, 16.0 * u, &top, body.x + 20.0 * u, body.y + 8.0 * u + top_dy, Align::Left, WHITE);
    // por cima do vídeo (tela cheia) a barra é translúcida
    if over { cv.rrect(pl.bar, 0.0, Paint::VGrad(argb(0, 0, 0, 0), argb(200, 0, 0, 0)), 1.0); } else { cv.rrect(pl.bar, 0.0, Paint::Solid(c32(BG)), 1.0); }
    let secs = info.map_or(0.0, |i| i.secs);
    // C3.181: durante o arraste a barra segue o dedo (a imagem vem atrás, pela prévia)
    let scrub = vs.scrub.filter(|_| mine);
    let pos = match scrub { Some(s) => s.frac * secs, None if mine => vs.shown.max(0.0).min(secs), None => 0.0 };
    let frac = if secs > 0.0 { (pos / secs).clamp(0.0, 1.0) } else { 0.0 };
    let bb = pl.track(u);
    let th = if scrub.is_some() { 7.0 * u } else { 5.0 * u };
    cv.rrect(Rect::new(bb.x, bb.cy() - th * 0.5, bb.w, th), th * 0.5, Paint::Solid(rgb(0x3a, 0x37, 0x48)), 1.0);
    cv.rrect(Rect::new(bb.x, bb.cy() - th * 0.5, bb.w * frac, th), th * 0.5, Paint::Solid(rgb(PURPLE.0, PURPLE.1, PURPLE.2)), 1.0);
    let kx = bb.x + bb.w * frac;
    if scrub.is_some() {
        cv.circle(kx, bb.cy(), 13.0 * u, Paint::Solid(argb(90, PURPLE.0, PURPLE.1, PURPLE.2)), 1.0);
        cv.circle(kx, bb.cy(), 10.0 * u, Paint::Solid(WHITE), 1.0);
        // balão com o tempo do ponto do dedo, acima da barra
        let lbl = super::music::fmt_time(pos);
        let w = fonts.width(Weight::Semi, 16.0 * u, &lbl) + 22.0 * u;
        let bx = (kx - w * 0.5).clamp(body.x + 6.0 * u, body.x + body.w - w - 6.0 * u);
        let r = Rect::new(bx, bb.y - 46.0 * u, w, 32.0 * u);
        cv.rrect(r, 8.0 * u, Paint::Solid(argb(225, 0x24, 0x21, 0x30)), 1.0);
        cv.text(fonts, Weight::Semi, 16.0 * u, &lbl, r.cx(), r.y + 6.0 * u, Align::Center, WHITE);
    } else if crate::theme::ferstyle() {
        super::stylekit::glow_knob(cv, kx, bb.cy(), 8.0 * u, crate::theme::fs::PURPLE, u);
    } else {
        cv.circle(kx, bb.cy(), 8.0 * u, Paint::Solid(WHITE), 1.0);
    }
    let t = format!("{} / {}", super::music::fmt_time(pos), if secs > 0.0 { super::music::fmt_time(secs) } else { String::from("--:--") });
    cv.text(fonts, Weight::Regular, 13.0 * u, &t, bb.x + bb.w + 14.0 * u, bb.cy() - 9.0 * u, Align::Left, WHITE);
    // voltar para a biblioteca
    { let (x, y, k) = (pl.back.cx(), pl.back.cy(), 8.0 * u); cv.polyline(&[(x + k * 0.4, y - k), (x - k * 0.6, y), (x + k * 0.4, y + k)], 2.4 * u, WHITE); }
    ctrl_icon(cv, pl.prev, 0, false, u);
    ctrl_icon(cv, pl.next, 2, false, u);
    skip_icon(cv, fonts, pl.rew, false, u);
    skip_icon(cv, fonts, pl.fwd, true, u);
    let (pc, pr) = ((pl.play.cx(), pl.play.cy()), pl.play.w * 0.5);
    cv.circle(pc.0, pc.1, pr, Paint::VGrad(rgb(PURPLE.0, PURPLE.1, PURPLE.2), rgb(PURPLE2.0, PURPLE2.1, PURPLE2.2)), 1.0);
    if mine && vs.playing { for dx in [-6.0f32, 6.0] { cv.rrect(Rect::new(pc.0 + dx * u - 3.5 * u, pc.1 - 10.0 * u, 7.0 * u, 20.0 * u), 2.0 * u, Paint::Solid(WHITE), 1.0); } }
    else { cv.tri((pc.0 - 6.0 * u, pc.1 - 11.0 * u), (pc.0 - 6.0 * u, pc.1 + 11.0 * u), (pc.0 + 12.0 * u, pc.1), WHITE); }
    let fav = st.cur.as_ref().is_some_and(|p| st.favs.contains(p));
    draw_star(cv, pl.star.cx(), pl.star.cy(), 13.0 * u, fav, u);
    full_icon(cv, pl.full, st.fs.target >= 1.0, u);
}

/// C28: botão de tela cheia: quatro cantos com a ponta para fora (abrir) ou para dentro (sair).
fn full_icon(cv: &mut Canvas, r: Rect, inside: bool, u: f32) {
    let (cx, cy, k, a) = (r.cx(), r.cy(), 9.0 * u, 5.0 * u);
    for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        if inside {
            let (vx, vy) = (cx + sx * (k - a), cy + sy * (k - a));
            cv.polyline(&[(vx + sx * a, vy), (vx, vy), (vx, vy + sy * a)], 2.2 * u, WHITE);
        } else {
            let (px, py) = (cx + sx * k, cy + sy * k);
            cv.polyline(&[(px - sx * a, py), (px, py), (px, py - sy * a)], 2.2 * u, WHITE);
        }
    }
}

// ───────────── ações ─────────────
impl Shell {
    /// C28: onde o player fica: a tela inteira em tela cheia, senão o corpo da janela.
    pub(super) fn vids_player_body(&self) -> Rect {
        if self.vids.fs.target >= 1.0 { Rect::new(0.0, 0.0, self.w as f32, self.h as f32) } else { win::body_rect(self.w as f32, self.h as f32, self.u) }
    }
    /// C28: abre (`true`) ou fecha a tela cheia, animando. Sair à mão desliga a entrada automática neste vídeo.
    pub(super) fn vids_fs_set(&mut self, on: bool) {
        if !self.vids.player || (on && self.vids.fs.target >= 1.0) || (!on && self.vids.fs.target <= 0.0) { return; }
        if on {
            // o vídeo sai de onde está na janela
            let body = win::body_rect(self.w as f32, self.h as f32, self.u);
            if !self.vids.fs.on() { self.vids.fs_from = player_lay(body, self.u, true).area; }
        } else {
            self.vids.fs_auto_off = true;
        }
        self.vids.fs.set(on);
        self.dirty = true;
    }
    /// C28: tela cheia automática (tocando há [`AUTO_FULL_SECS`] sem ninguém mexer) e a animação, a cada quadro.
    pub(super) fn vids_fs_update(&mut self, dt: f32) {
        let here = self.vids.player && self.vids_active() && self.screen == Screen::Home && self.win.swipe.is_none();
        if !here {
            // saiu da frente (outro app, bloqueio, minimizou): volta para a janela sem animação
            if self.vids.fs.on() { self.vids.fs.reset(); self.vids_fs_area(); self.dirty = true; }
            self.vids.fs_idle = 0.0;
            return;
        }
        // qualquer toque ou tecla no player (que mostra os controles) recomeça a contagem
        if self.vids.controls_t != self.vids.fs_seen_t { self.vids.fs_seen_t = self.vids.controls_t; self.vids.fs_idle = 0.0; }
        let mine = self.vids.cur.is_some() && self.video.path == self.vids.cur && self.video.info.is_some_and(|i| i.width > 0);
        if mine && self.video.playing && self.vids.fs.target < 1.0 && !self.vids.fs_auto_off && !self.vids.scrubbing {
            self.vids.fs_idle += dt;
            if self.vids.fs_idle >= AUTO_FULL_SECS { self.vids_fs_set(true); }
        }
        if self.vids.fs.moving() || self.vids.fs.on() {
            let before = self.vids.fs;
            self.vids.fs.tick(dt);
            if self.vids.fs != before { self.vids_fs_area(); self.dirty = true; }
        }
    }
    /// Tamanho em que a GUI entrega o quadro: acompanha o retângulo da animação.
    fn vids_fs_area(&mut self) {
        let (w, h) = (self.w as f32, self.h as f32);
        let a = self.vids.fs;
        self.video.area = Some(if a.full() { Rect::new(0.0, 0.0, w, h) }
            else if a.progress > 0.0 { fs::video_rect(self.vids.fs_from, w, h, &a) }
            else { player_lay(win::body_rect(w, h, self.u), self.u, true).area });
    }
    /// C28: o vídeo por cima de tudo (até da barra de status): crescendo da janela para a tela inteira, ou o player
    /// inteiro parado em tela cheia.
    pub(super) fn draw_vids_fullscreen(&mut self) {
        if self.vids.fs.progress <= 0.0 || !self.vids.player || !self.vids_active() || self.screen != Screen::Home || self.win.swipe.is_some() { return; }
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        let a = self.vids.fs;
        self.video.direct.set(true);
        if a.full() {
            draw_player_ex(&mut self.cv, &mut self.fonts, u, Rect::new(0.0, 0.0, w, h), &self.vids, &self.video, self.time, PMode::PorCima);
        } else {
            let r = fs::video_rect(self.vids.fs_from, w, h, &a);
            self.cv.rrect(r, fs::corner_radius(&a) * u, Paint::Solid(rgb(0, 0, 0)), 1.0);
            let mine = self.vids.cur.is_some() && self.video.path == self.vids.cur;
            if mine { self.video.draw_frame(&mut self.cv, r); }
        }
        self.video.direct.set(false);
    }
    pub(super) fn vids_active(&self) -> bool { self.foreground() == Some(AppId::Videos) }
    /// Só para testes: onde está um botão ou cartão da biblioteca (depois de desenhar).
    #[cfg(test)]
    pub(super) fn vids_hit_rect(&self, h: VHit) -> Option<Rect> { self.vids.hits.borrow().iter().find(|x| x.1 == h).map(|x| x.0) }

    // ── para a GUI ──
    /// A GUI deve (re)varrer os vídeos? (o app abriu pela primeira vez ou o usuário pediu). Consome o pedido.
    pub fn vids_wants_scan(&mut self) -> bool {
        if self.vids_remote() { self.vids.scan_req = false; return false; } // C3.187: quem varre é o processo do Vídeos
        if self.vids_active() && !self.vids.scanned_once { self.vids.scanned_once = true; self.vids.scan_req = true; }
        core::mem::take(&mut self.vids.scan_req)
    }
    /// Começou uma varredura (a lista recomeça; capas já feitas ficam).
    pub fn vids_scan_started(&mut self) { self.vids.scanning = true; for it in &mut self.vids.items { it.asked = false; } self.vids.items.retain(|_| true); self.dirty = true; }
    /// Um vídeo achado (ou atualizado).
    pub fn vids_add(&mut self, m: VidMeta) {
        match self.vids.items.iter_mut().find(|i| i.m.path == m.path) {
            Some(i) => i.m = m,
            None => { if self.vids.items.len() < MAX_ITEMS { self.vids.items.push(VItem { m, poster: None, asked: false }); } }
        }
        self.dirty = true;
    }
    /// Arquivos que sumiram (pendrive tirado): só ficam os da lista.
    pub fn vids_keep_only(&mut self, paths: &[String]) { self.vids.items.retain(|i| paths.contains(&i.m.path)); self.vids.pick.marks.retain(|m| paths.contains(m)); if self.vids.pick.marks.is_empty() { self.vids.pick.clear(); } self.dirty = true; }
    pub fn vids_scan_done(&mut self) { self.vids.scanning = false; self.dirty = true; }
    /// Próxima capa a fazer (as visíveis primeiro), só com o app na frente e sem vídeo tocando.
    pub fn vids_poster_request(&mut self) -> Option<String> {
        if !self.vids_active() || self.vids.player || self.vids_remote() { return None; }
        let vis = self.vids.visible();
        let i = vis.into_iter().find(|&i| self.vids.items[i].poster.is_none() && !self.vids.items[i].asked)?;
        self.vids.items[i].asked = true;
        Some(self.vids.items[i].m.path.clone())
    }
    /// Capa pronta (`px` em `w`×`h`), ou `None` se não deu (fica o cartão com o título).
    pub fn vids_poster(&mut self, path: &str, w: usize, h: usize, px: Option<Vec<u32>>) {
        let Some(it) = self.vids.items.iter_mut().find(|i| i.m.path == path) else { return };
        if let Some(px) = px.filter(|p| p.len() == w * h && w > 0) { let mut c = Canvas::new(w, h); c.px = px; it.poster = Some(c); self.dirty = true; }
    }
    /// Lê `/config/videos.cfg` (favoritos e vistos recentemente).
    pub fn vids_load_cfg(&mut self, text: &str) {
        for l in text.lines() {
            if let Some(p) = l.strip_prefix("fav\t") { if !self.vids.favs.iter().any(|f| f == p) { self.vids.favs.push(p.into()); } }
            else if let Some(p) = l.strip_prefix("rec\t") { if !self.vids.recent.iter().any(|f| f == p) && self.vids.recent.len() < MAX_RECENT { self.vids.recent.push(p.into()); } }
        }
    }
    /// Conteúdo novo de `/config/videos.cfg` (só quando mudou).
    pub fn take_vids_cfg(&mut self) -> Option<String> {
        // C3.187: com a biblioteca separada, quem grava o videos.cfg é o processo dela
        if self.vids_remote() { self.vids.cfg_dirty = false; return None; }
        if core::mem::take(&mut self.vids.cfg_dirty) { Some(self.vids.cfg_text()) } else { None }
    }
    /// O app está mostrando um vídeo (a GUI não faz capas nem varre nessa hora).
    pub fn vids_playing(&self) -> bool { self.vids.player && self.video.playing }

    // ── interação ──
    /// C3.184: abre um arquivo de vídeo no app Vídeos (do Arquivos ou baixado pelo navegador separado).
    pub(super) fn vids_open_file(&mut self, path: &str) {
        let u = self.u;
        let b = win::body_rect(self.w as f32, self.h as f32, u);
        self.win_open(AppId::Videos, Rect::new(b.x + b.w * 0.3, b.y + b.h * 0.3, 140.0 * u, 46.0 * u));
        self.vids_play(path);
    }
    pub(super) fn vids_play(&mut self, path: &str) { self.vids_play_ex(path, false); }
    /// Toca `path` (`restart` = do começo, o "recomeçar"). No processo do Vídeos (C3.187), vira pedido para a interface.
    pub(super) fn vids_play_ex(&mut self, path: &str, restart: bool) {
        self.vids_note_played(path);
        if self.app_mode {
            self.vids.out.push(crate::filesproto::Op::Ctl { code: crate::filesproto::CTL_PLAY, a0: restart as u64, a1: 0, data: path.as_bytes().into() });
            self.dirty = true;
            return;
        }
        self.vids_play_here(path);
        if restart && self.video.info.is_some() { self.video_seek_frac(0.0); }
        if self.vids_remote() { self.vids.remote.push(crate::webproto::ToApp::Event { code: crate::webproto::EV_VIDS_PLAYED, arg: 0 }); }
    }
    /// Vistos recentemente (e o vídeo atual).
    pub(super) fn vids_note_played(&mut self, path: &str) {
        self.vids.recent.retain(|p| p != path);
        self.vids.recent.insert(0, path.into());
        self.vids.recent.truncate(MAX_RECENT);
        self.vids.cfg_dirty = true;
        self.vids.cur = Some(path.into());
    }
    /// C22.5 (teste `fer.test.video=1`): abre o app Vídeos e toca `path`, como um toque na capa.
    pub fn vids_play_path(&mut self, path: &str) {
        self.open_app(crate::icons::AppId::Videos);
        self.vids_play_here(path);
    }
    fn vids_play_here(&mut self, path: &str) {
        self.vids.cur = Some(path.into());
        self.vids.player = true;
        self.vids.controls_t = self.time;
        // C28: vídeo novo: a contagem para a tela cheia automática recomeça (em tela cheia, o próximo continua nela)
        self.vids.fs_idle = 0.0;
        self.vids.fs_auto_off = false;
        let body = self.vids_player_body();
        self.video.area = Some(if self.vids.fs.on() { body } else { player_lay(body, self.u, true).area });
        self.video_open(path);
        self.video.from_browser = false;
        self.dirty = true;
    }
    pub(super) fn vids_step(&mut self, d: i32) {
        let vis = self.vids.visible();
        if vis.is_empty() { return; }
        let k = self.vids.cur.as_ref().and_then(|p| vis.iter().position(|&i| &self.vids.items[i].m.path == p));
        let n = vis.len() as i32;
        let k = match k { Some(k) => (k as i32 + d).rem_euclid(n), None => 0 } as usize;
        let p = self.vids.items[vis[k]].m.path.clone();
        if self.vids.player { self.video_close(); }
        self.vids_play(&p);
    }
    pub(super) fn vids_toggle_fav(&mut self, path: &str) {
        if let Some(k) = self.vids.favs.iter().position(|p| p == path) { self.vids.favs.remove(k); } else { self.vids.favs.push(path.into()); }
        self.vids.cfg_dirty = true;
        // C3.187: no processo do Vídeos, a interface recebe a lista (a estrela do player dela mostra o certo)
        if self.app_mode { self.vids.out.push(crate::filesproto::Op::Ctl { code: crate::filesproto::CTL_VIDS_FAVS, a0: 0, a1: 0, data: self.vids.favs.join("\n").into_bytes() }); }
        self.dirty = true;
    }
    pub(super) fn vids_leave_player(&mut self) {
        if !self.vids.player { return; }
        self.vids.player = false;
        self.vids.fs.reset();
        self.video_close();
        self.dirty = true;
    }

    /// O botão de som da biblioteca: silencia e volta ao volume de antes. No processo do Vídeos, quem faz é a interface.
    pub(super) fn vids_mute_toggle(&mut self) {
        if self.app_mode { self.vids.out.push(crate::filesproto::Op::Ctl { code: crate::filesproto::CTL_MUTE, a0: 0, a1: 0, data: Vec::new() }); return; }
        match self.vids.muted_from.take() { Some(v) => self.set_volume(v.max(0.05)), None => { self.vids.muted_from = Some(self.volume.max(0.05)); self.set_volume(0.0); } }
        self.volume_tick(self.volume);
    }

    pub(super) fn vids_press(&mut self, x: f32, y: f32) {
        if self.vids_lib_remote() { self.remote_pointer(super::mediaremote::RemoteApp::Videos, x, y, true, false); return; }
        if !self.vids.player { self.vids.drag = if self.vids_sel_press(x, y) { None } else { Some((y, self.vids.scroll, false)) }; return; }
        // C3.181: dedo na barra de progresso (com os controles à vista): começa a arrastar o vídeo
        let mine = self.vids.cur.is_some() && self.video.path == self.vids.cur && self.video.info.is_some_and(|i| i.secs > 0.0 && i.width > 0);
        let showing = self.time - self.vids.controls_t < 4.0 || !self.video.playing;
        let pl = player_lay(self.vids_player_body(), self.u, true);
        if mine && showing && pl.grab(self.u).contains(x, y) {
            self.vids.scrubbing = true;
            self.vids.controls_t = self.time;
            self.video_scrub_begin(pl.frac_at(x, self.u));
        }
    }
    pub(super) fn vids_drag(&mut self, x: f32, y: f32) {
        if self.vids_lib_remote() && !self.vids.scrubbing { self.remote_pointer(super::mediaremote::RemoteApp::Videos, x, y, true, false); return; }
        if self.vids.scrubbing {
            let pl = player_lay(self.vids_player_body(), self.u, true);
            self.vids.controls_t = self.time;
            self.video_scrub_move(pl.frac_at(x, self.u));
            return;
        }
        if !self.vids.player && self.vids_sel_move(x, y) { return; }
        let Some((y0, s0, moved)) = self.vids.drag else { return };
        let moved = moved || (y - y0).abs() > TAP_SLOP * self.u.max(1.0);
        self.vids.drag = Some((y0, s0, moved));
        if moved { self.vids.scroll = (s0 - (y - y0)).clamp(0.0, self.vids.max_scroll.get()); self.dirty = true; }
    }
    /// Dedo subiu: `true` se foi arraste (não é toque).
    pub(super) fn vids_release(&mut self, x: f32, y: f32) -> bool {
        // C3.181: soltar a barra pula para o ponto (um toque na barra também: começa e solta no mesmo lugar)
        if core::mem::take(&mut self.vids.scrubbing) { self.vids.controls_t = self.time; self.video_scrub_end(); return true; }
        if !self.vids.player && self.vids_sel_release(x, y) { self.vids.drag = None; return true; }
        matches!(self.vids.drag.take(), Some((_, _, true)))
    }
    /// C3.181: teclas no player: espaço pausa/toca, ← → pulam 10 s, Esc volta para a biblioteca.
    pub(super) fn vids_key(&mut self, k: Key) -> bool {
        if self.vids_lib_remote() { self.remote_key(super::mediaremote::RemoteApp::Videos, k); return true; }
        if !self.vids.player {
            // C27.5: Esc fecha o menu e depois a seleção; Enter abre a capa selecionada
            let o = &mut self.vids.pick;
            if k == Key::Escape && (o.menu.is_some() || o.multi) { if o.menu.take().is_none() { o.clear(); } self.dirty = true; return true; }
            if k == Key::Enter && !o.multi { if let Some(p) = o.sel.clone() { self.vids_play(&p); return true; } }
            return false;
        }
        self.vids.controls_t = self.time;
        match k {
            Key::Char(' ') | Key::Enter => self.video_toggle(),
            Key::Left => self.video_skip(-super::video::SKIP_SECS),
            Key::Right => self.video_skip(super::video::SKIP_SECS),
            // C28: Esc sai primeiro da tela cheia; F (ou F11) entra e sai
            Key::Escape if self.vids.fs.target >= 1.0 => self.vids_fs_set(false),
            Key::Escape => self.vids_leave_player(),
            Key::Char('f') | Key::Char('F') => { let on = self.vids.fs.target < 1.0; self.vids_fs_set(on); }
            _ => return false,
        }
        self.dirty = true;
        true
    }

    pub(super) fn vids_tap(&mut self, x: f32, y: f32) {
        self.dirty = true;
        if self.vids.player {
            let body = self.vids_player_body();
            let showing = self.time - self.vids.controls_t < 4.0 || !self.video.playing;
            self.vids.controls_t = self.time;
            let pl = player_lay(body, self.u, true);
            if !showing { return; } // primeiro toque só mostra os controles
            // C28: em tela cheia, voltar sai da tela cheia (e fica no vídeo)
            if pl.back.inset(-8.0 * self.u).contains(x, y) { if self.vids.fs.target >= 1.0 { self.vids_fs_set(false); } else { self.vids_leave_player(); } return; }
            if pl.full.inset(-6.0 * self.u).contains(x, y) { let on = self.vids.fs.target < 1.0; self.vids_fs_set(on); return; }
            // C3.187: com a biblioteca separada, anterior/próximo e a estrela são decididos por ela
            let ev = |code: u8, arg: i8| crate::webproto::ToApp::Event { code, arg };
            if pl.prev.inset(-6.0 * self.u).contains(x, y) { if self.vids_remote() { self.vids.remote.push(ev(crate::webproto::EV_VIDS_STEP, -1)); } else { self.vids_step(-1); } return; }
            if pl.next.inset(-6.0 * self.u).contains(x, y) { if self.vids_remote() { self.vids.remote.push(ev(crate::webproto::EV_VIDS_STEP, 1)); } else { self.vids_step(1); } return; }
            if pl.star.inset(-6.0 * self.u).contains(x, y) {
                if let Some(p) = self.vids.cur.clone() {
                    if self.vids_remote() {
                        // o espelho troca já (a estrela responde ao toque); o processo grava e devolve a lista
                        if let Some(k) = self.vids.favs.iter().position(|f| *f == p) { self.vids.favs.remove(k); } else { self.vids.favs.push(p); }
                        self.vids.remote.push(ev(crate::webproto::EV_VIDS_FAV, 0));
                    } else { self.vids_toggle_fav(&p); }
                }
                return;
            }
            if pl.rew.inset(-6.0 * self.u).contains(x, y) { self.video_skip(-super::video::SKIP_SECS); return; }
            if pl.fwd.inset(-6.0 * self.u).contains(x, y) { self.video_skip(super::video::SKIP_SECS); return; }
            // a barra é tratada no pressionar/soltar (arrastar); um toque nela já pulou
            if pl.grab(self.u).contains(x, y) { return; }
            if pl.play.inset(-8.0 * self.u).contains(x, y) || pl.area.contains(x, y) { self.video_toggle(); }
            return;
        }
        if self.vids_sel_bar_tap(x, y) { return; }
        let hit = self.vids.hits.borrow().iter().rev().find(|(r, _)| r.contains(x, y)).map(|h| h.1);
        match hit {
            // com os quadradinhos à vista, a estrela também é parte da capa
            Some(VHit::Star(i)) if self.vids.pick.multi => { let p = self.vids.items[i].m.path.clone(); self.vids_card_tap(&p); }
            Some(VHit::Star(i)) => { let p = self.vids.items[i].m.path.clone(); self.vids_toggle_fav(&p); }
            Some(VHit::Card(i)) => { let p = self.vids.items[i].m.path.clone(); self.vids_card_tap(&p); }
            Some(VHit::Tab(t)) => { self.vids.tab = t; self.vids.chip = 0; self.vids.scroll = 0.0; }
            Some(VHit::Chip(c)) => { self.vids.chip = if self.vids.chip == c { 0 } else { c }; self.vids.scroll = 0.0; }
            Some(VHit::Prev) => self.vids_step(-1),
            Some(VHit::Next) => self.vids_step(1),
            Some(VHit::Replay) => {
                let last = self.vids.cur.clone().or_else(|| self.vids.recent.first().cloned());
                if let Some(p) = last { self.vids_play_ex(&p, true); }
            }
            Some(VHit::Full) => {
                let last = self.vids.cur.clone().or_else(|| self.vids.recent.first().cloned()).or_else(|| { let v = self.vids.visible(); v.first().map(|&i| self.vids.items[i].m.path.clone()) });
                if let Some(p) = last { self.vids_play(&p); }
            }
            Some(VHit::Vol) => self.vids_mute_toggle(),
            Some(VHit::Rescan) => { self.vids.scan_req = true; self.say("Procurando vídeos de novo…".into()); }
            None => self.vids.pick.sel = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(p: &str, secs: f32, w: u32, h: u32) -> VidMeta { VidMeta { path: p.into(), size: 1, secs, width: w, height: h, codec: "H.264".into() } }
    fn open() -> Shell {
        let mut s = Shell::new(1280, 800);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.win_open(AppId::Videos, Rect::new(0.0, 0.0, 10.0, 10.0));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        s.render();
        s
    }
    fn hit_rect(s: &Shell, h: VHit) -> Rect { s.vids.hits.borrow().iter().find(|x| x.1 == h).unwrap_or_else(|| panic!("{h:?}")).0 }
    fn tap(s: &mut Shell, r: Rect) { s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); s.render(); }

    /// C28: tela cheia pelo botão (anima e cobre até a barra de status), sozinha depois de 1 minuto tocando sem
    /// ninguém mexer, e quem sai à mão não é puxado de volta.
    #[test]
    fn c28_tela_cheia_pelo_botao_e_sozinha_depois_de_um_minuto() {
        let mut s = open();
        s.vids_add(meta("/videos/a.mp4", 900.0, 1280, 720));
        s.vids_scan_done();
        s.render();
        { let r = hit_rect(&s, VHit::Card(0)); tap(&mut s, r); tap(&mut s, r); }
        assert!(s.vids.player);
        while s.take_video_cmd().is_some() {}
        s.video_opened("/videos/a.mp4", Ok(super::super::video::VideoInfo { width: 1280, height: 720, secs: 900.0, has_audio: false, codec: "H.264" }));
        assert!(s.video.playing);
        let status_row = |s: &mut Shell| { let cv = s.render(); (0..cv.w).all(|x| cv.px[5 * cv.w + x] & 0xFF_FFFF == 0) };
        // 59 s tocando: ainda na janela (a barra de status aparece)
        for _ in 0..59 * 60 { s.update(1.0 / 60.0); }
        assert_eq!(s.vids.fs.target, 0.0);
        assert!(!status_row(&mut s), "na janela a barra de status aparece");
        // passou de 1 minuto: abre sozinha, com animação (~0,4 s), e o vídeo cobre até a barra de status
        for _ in 0..2 * 60 { s.update(1.0 / 60.0); }
        assert_eq!(s.vids.fs.target, 1.0);
        let mut quadros = 0;
        let comeco = s.time;
        s.vids.fs.reset(); // de novo, contando os quadros da animação inteira
        s.vids_fs_set(true);
        while s.vids.fs.moving() { assert!(s.is_animating(), "anima pedindo quadros"); s.update(1.0 / 60.0); quadros += 1; s.render(); assert!(quadros < 60); }
        assert!((20..=30).contains(&quadros), "{quadros} quadros");
        let _ = comeco;
        assert!(s.vids.fs.full());
        assert_eq!(s.video.area, Some(Rect::new(0.0, 0.0, 1280.0, 800.0)), "o quadro vem no tamanho da tela");
        assert!(status_row(&mut s), "em tela cheia nem a barra de status aparece");
        // toque mostra os controles por cima do vídeo; o botão sai da tela cheia
        s.pointer_down(640.0, 400.0); s.pointer_up(640.0, 400.0);
        s.render();
        let pl = player_lay(Rect::new(0.0, 0.0, 1280.0, 800.0), s.u, true);
        s.pointer_down(pl.full.cx(), pl.full.cy()); s.pointer_up(pl.full.cx(), pl.full.cy());
        assert_eq!(s.vids.fs.target, 0.0, "o botão sai da tela cheia");
        for _ in 0..40 { s.update(1.0 / 60.0); }
        assert!(!s.vids.fs.on() && s.vids.player, "voltou para a janela, ainda no vídeo");
        // saiu à mão: não volta sozinha
        for _ in 0..70 * 60 { s.update(1.0 / 60.0); }
        assert_eq!(s.vids.fs.target, 0.0, "quem saiu à mão não é puxado de volta");
        // o botão da janela entra; Esc sai; Esc de novo fecha o player
        s.vids.controls_t = s.time;
        s.render();
        let pw = player_lay(win::body_rect(1280.0, 800.0, s.u), s.u, true);
        s.pointer_down(pw.full.cx(), pw.full.cy()); s.pointer_up(pw.full.cx(), pw.full.cy());
        assert_eq!(s.vids.fs.target, 1.0, "o botão da janela entra");
        s.key(Key::Escape);
        assert_eq!(s.vids.fs.target, 0.0);
        assert!(s.vids.player);
        s.key(Key::Escape);
        assert!(!s.vids.player && !s.vids.fs.on());
    }

    /// C28: quadros da animação em `/tmp/fs_*.ppm` (para olhar).
    #[test]
    #[ignore]
    fn c28_quadros_da_animacao() {
        let mut s = open();
        s.vids_add(meta("/videos/Filme_Teste.mp4", 900.0, 1280, 720));
        s.vids_scan_done();
        s.render();
        { let r = hit_rect(&s, VHit::Card(0)); tap(&mut s, r); tap(&mut s, r); }
        while s.take_video_cmd().is_some() {}
        s.video_opened("/videos/Filme_Teste.mp4", Ok(super::super::video::VideoInfo { width: 1280, height: 720, secs: 900.0, has_audio: false, codec: "H.264" }));
        let save = |s: &mut Shell, n: &str| {
            // quadro de teste no tamanho pedido agora: faixas coloridas
            if let Some((p, w, h)) = s.video_view() { let px: Vec<u32> = (0..w * h).map(|i| { let x = i % w; [0xFFE0_4040u32, 0xFF40_C060, 0xFF40_60E0, 0xFFE0_C040][x * 4 / w.max(1)] }).collect(); s.video_frame(&p, s.video.shown, w, h, px); }
            let cv = s.render();
            let mut out = alloc::format!("P6\n{} {}\n255\n", cv.w, cv.h).into_bytes();
            for p in &cv.px { out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
            std::fs::write(alloc::format!("/tmp/fs_{n}.ppm"), out).unwrap();
        };
        s.vids.controls_t = s.time;
        save(&mut s, "0_janela");
        s.vids_fs_set(true);
        for (i, k) in [(1, 5), (2, 5), (3, 5), (4, 12)] { for _ in 0..k { s.update(1.0 / 60.0); } save(&mut s, &alloc::format!("{i}")); }
        s.pointer_down(640.0, 400.0); s.pointer_up(640.0, 400.0);
        s.update(1.0 / 60.0);
        save(&mut s, "5_controles");
    }

    #[test]
    fn labels_titles_and_order() {
        assert_eq!(dur(5520.0), "1h 32m");
        assert_eq!(dur(185.0), "3m 05s");
        assert_eq!((res_label(7680, 4320), res_label(3840, 2160), res_label(1920, 1080), res_label(1280, 720), res_label(1080, 1920)), ("8K".into(), "4K".into(), "1080p".into(), "720p".into(), "1080p".into()));
        assert_eq!(title_of("/usb/PEN/Filmes/A_Lenda.de.Orion.mkv"), "A Lenda de Orion");
        let mut st = VidsState::default();
        for p in ["/usb/a/zeta.mp4", "/videos/beta.mp4", "/usb/a/alfa.webm"] { st.items.push(VItem { m: meta(p, 10.0, 1, 1), poster: None, asked: false }); }
        st.tab = 1;
        assert_eq!(st.visible(), [2, 1, 0], "A–Z");
        st.tab = 2;
        assert_eq!(st.visible(), [2, 0, 1], "por pasta");
        st.tab = 0;
        st.recent = alloc::vec!["/videos/beta.mp4".into()];
        assert_eq!(st.visible(), [1, 0, 2], "vistos por último primeiro");
        st.favs = alloc::vec!["/usb/a/zeta.mp4".into()];
        st.chip = 1;
        assert_eq!(st.visible(), [0]);
    }

    #[test]
    fn the_app_asks_for_a_scan_shows_cards_makes_posters_plays_and_remembers_favorites() {
        let mut s = open();
        assert_eq!(s.vids.tab, 1, "abre na Biblioteca");
        s.vids.tab = 0; // Início: ordem em que foram achados
        assert!(s.vids_wants_scan(), "primeira abertura pede varredura");
        assert!(!s.vids_wants_scan());
        s.vids_scan_started();
        s.vids_add(meta("/usb/PEN/Cidade de Vidro.mp4", 5520.0, 3840, 2160));
        s.vids_add(meta("/usb/PEN/A Lenda de Orion.webm", 5520.0, 1920, 1080));
        s.vids_add(meta("/videos/As Estacoes.mkv", 2900.0, 7680, 4320));
        s.vids_scan_done();
        s.render();
        // capas pedidas na ordem mostrada; resposta vira imagem
        let p = s.vids_poster_request().expect("capa");
        assert_eq!(p, "/usb/PEN/Cidade de Vidro.mp4");
        s.vids_poster(&p, POSTER_W, POSTER_H, Some(alloc::vec![0xff_80_40_c0; POSTER_W * POSTER_H]));
        assert!(s.vids.items[0].poster.is_some());
        s.render();
        // estrela: favorito (gravado na configuração)
        { let r = hit_rect(&s, VHit::Star(1)); tap(&mut s, r); }
        assert_eq!(s.vids.favs, ["/usb/PEN/A Lenda de Orion.webm"]);
        let cfg = s.take_vids_cfg().expect("configuração mudou");
        assert!(cfg.contains("fav\t/usb/PEN/A Lenda de Orion.webm"));
        // chip Favoritos filtra
        { let r = hit_rect(&s, VHit::Chip(1)); tap(&mut s, r); }
        assert_eq!(s.vids.visible().len(), 1);
        { let r = hit_rect(&s, VHit::Chip(1)); tap(&mut s, r); }
        // tocar numa capa abre o player com o vídeo
        { let r = hit_rect(&s, VHit::Card(2)); tap(&mut s, r); assert!(!s.vids.player); tap(&mut s, r); } // C27.5: o segundo toque abre
        assert!(s.vids.player);
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Open("/videos/As Estacoes.mkv".into())));
        assert_eq!(s.vids.recent.first().map(String::as_str), Some("/videos/As Estacoes.mkv"));
        s.video_opened("/videos/As Estacoes.mkv", Ok(VideoInfo { width: 7680, height: 4320, secs: 2900.0, has_audio: false, codec: "AV1" }));
        let (_, vw, vh) = s.video_view().expect("tamanho do quadro");
        assert!(vw <= 1280 && vh < 800, "quadro reduzido para a tela: {vw}x{vh}");
        assert!(s.vids_playing());
        // próximo
        s.render();
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let pl = player_lay(body, s.u, true);
        tap(&mut s, pl.next);
        assert_eq!(s.vids.cur.as_deref(), Some("/usb/PEN/Cidade de Vidro.mp4"), "dá a volta na lista");
        // voltar para a biblioteca fecha o vídeo
        tap(&mut s, pl.back);
        assert!(!s.vids.player && s.video.path.is_none());
        // configuração volta depois de reiniciar
        let cfg = s.take_vids_cfg().unwrap();
        let mut s2 = Shell::new(800, 600);
        s2.vids_load_cfg(&cfg);
        assert_eq!(s2.vids.favs, s.vids.favs);
        assert_eq!(s2.vids.recent, s.vids.recent);
    }

    /// C22.9: com o plano tocando, a virada do segundo não redesenha a tela inteira: com os controles à mostra só a faixa
    /// da barra (parcial, fora do vídeo); com eles escondidos, nada. Os controles somem sozinhos com um redesenho só.
    #[test]
    fn c229_playing_on_the_plane_redraws_only_the_bar_and_nothing_with_controls_hidden() {
        let mut s = open();
        s.vids_wants_scan();
        s.vids_add(meta("/videos/filme.mp4", 120.0, 1920, 1080));
        s.render();
        { let r = hit_rect(&s, VHit::Card(0)); tap(&mut s, r); assert!(!s.vids.player); tap(&mut s, r); } // C27.5: o segundo toque abre
        s.video_opened("/videos/filme.mp4", Ok(VideoInfo { width: 1920, height: 1080, secs: 120.0, has_audio: false, codec: "H.264" }));
        s.set_video_overlay(true);
        for _ in 0..30 { s.update(1.0 / 60.0); s.render(); }
        while s.take_video_cmd().is_some() {}
        let pr = s.video_plane().unwrap_or_else(|| panic!("plano ativo (want_rgb {}, hidden {})", s.take_video_wants_rgb(), s.video_hidden()));
        assert!(s.video.pos_rect.get().is_some(), "controles à mostra: a barra depende do segundo");
        // controles à mostra: só a faixa da barra
        s.dirty = false;
        s.video_plane_frame("/videos/filme.mp4", 1.0);
        assert!(!s.dirty && s.needs_redraw());
        s.render();
        let (_, y0, _, y1) = s.last_damage().expect("parcial");
        assert!(y0 as usize >= pr.1 + pr.3 && y1 - y0 < 60, "só a barra, abaixo do vídeo: {y0}..{y1}");
        assert_eq!(s.video_plane(), Some(pr));
        // 4 s sem tocar: os controles somem com UM redesenho inteiro (o vídeo ocupa a área toda)
        let mut full = 0;
        for _ in 0..(5 * 60) { s.update(1.0 / 60.0); if s.dirty { full += 1; s.render(); } }
        assert_eq!(full, 1, "um redesenho para esconder os controles");
        assert!(s.video.pos_rect.get().is_none() && s.video_plane().is_some());
        // escondidos: a virada dos segundos não pede nada
        for k in 2..8 { s.video_plane_frame("/videos/filme.mp4", k as f32); s.update(1.0 / 60.0); assert!(!s.needs_redraw(), "segundo {k}"); }
    }

    #[test]
    fn c3181_the_player_bar_drags_the_video_and_the_buttons_and_keys_skip() {
        let mut s = open();
        s.vids_wants_scan();
        s.vids_add(meta("/videos/filme.mp4", 120.0, 1920, 1080));
        s.render();
        { let r = hit_rect(&s, VHit::Card(0)); tap(&mut s, r); assert!(!s.vids.player); tap(&mut s, r); } // C27.5: o segundo toque abre
        s.video_opened("/videos/filme.mp4", Ok(VideoInfo { width: 1920, height: 1080, secs: 120.0, has_audio: false, codec: "H.264" }));
        for _ in 0..30 { s.update(1.0 / 60.0); }
        while s.take_video_cmd().is_some() {}
        s.render();
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let pl = player_lay(body, s.u, true);
        let tr = pl.track(s.u);
        // arrasta de 25 % a 75 % da barra
        s.pointer_down(tr.x + tr.w * 0.25, tr.cy());
        assert!(s.vids.scrubbing && s.video_scrubbing() && !s.video.playing);
        for k in 1..=10 { s.pointer_move(tr.x + tr.w * (0.25 + 0.05 * k as f32), tr.cy() + 3.0); s.update(0.03); s.render(); }
        s.pointer_up(tr.x + tr.w * 0.75, tr.cy());
        let cs: Vec<VideoCmd> = core::iter::from_fn(|| s.take_video_cmd()).collect();
        assert!(cs.iter().filter(|c| matches!(c, VideoCmd::Preview(_))).count() >= 2, "prévias durante o arraste: {cs:?}");
        assert!(matches!(cs.last(), Some(VideoCmd::Seek(t)) if (t - 90.0).abs() < 0.5), "solta em 75 % = 90 s: {cs:?}");
        assert!(s.video.playing && s.vids.player && !s.vids.scrubbing, "volta a tocar e o player continua aberto");
        // um toque simples na barra também pula
        s.render();
        tap(&mut s, Rect::new(tr.x + tr.w * 0.5 - 1.0, tr.y, 2.0, tr.h));
        let cs: Vec<VideoCmd> = core::iter::from_fn(|| s.take_video_cmd()).collect();
        assert!(matches!(cs.last(), Some(VideoCmd::Seek(t)) if (t - 60.0).abs() < 0.5), "{cs:?}");
        assert!(s.video.playing, "o toque na barra não pausa o vídeo");
        // botões de 10 s
        tap(&mut s, pl.fwd);
        assert!(matches!(s.take_video_cmd(), Some(VideoCmd::Seek(t)) if (t - 70.0).abs() < 0.5));
        tap(&mut s, pl.rew);
        assert!(matches!(s.take_video_cmd(), Some(VideoCmd::Seek(t)) if (t - 60.0).abs() < 0.5));
        // teclas: setas pulam, espaço pausa
        s.key(Key::Right);
        assert!(matches!(s.take_video_cmd(), Some(VideoCmd::Seek(t)) if (t - 70.0).abs() < 0.5));
        s.key(Key::Char(' '));
        assert!(!s.video.playing);
        s.key(Key::Left);
        assert!(matches!(s.take_video_cmd(), Some(VideoCmd::Seek(t)) if (t - 60.0).abs() < 0.5));
        assert!(!s.video.playing && s.video_still() == Some(60.0));
    }

    #[test]
    fn the_grid_scrolls_by_dragging_and_the_volume_button_mutes() {
        let mut s = open();
        s.vids_wants_scan();
        for i in 0..40 { s.vids_add(meta(&format!("/videos/filme {i:02}.mp4"), 600.0, 1280, 720)); }
        s.render();
        let c = hit_rect(&s, VHit::Card(0));
        s.pointer_down(c.cx(), c.cy());
        for k in 1..=10 { s.pointer_move(c.cx(), c.cy() - 30.0 * k as f32); }
        s.pointer_up(c.cx(), c.cy() - 300.0);
        assert!((s.vids.scroll - 300.0).abs() < 1.0 && !s.vids.player, "arrastar rola, não abre");
        let v0 = s.volume;
        { let r = hit_rect(&s, VHit::Vol); tap(&mut s, r); }
        assert_eq!(s.volume, 0.0);
        { let r = hit_rect(&s, VHit::Vol); tap(&mut s, r); }
        assert!((s.volume - v0.max(0.05)).abs() < 1e-4);
    }
}

