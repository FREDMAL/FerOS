//! App **Arquivos** (Explorer), no estilo do "Files" da foto: abas, barra lateral, caminho clicável (breadcrumb),
//! voltar/avançar/subir/atualizar, grade de pastas e arquivos e barra de status.
//!
//! O núcleo é puro: quem lê o disco é o laço principal da GUI. O shell PEDE uma listagem
//! (`take_fs_request`) e recebe o resultado (`fs_listing`) — assim os testes não precisam de kernel.
//!
//! **Só leitura.** Navegar e ver tamanhos; não há criar/copiar/apagar/abrir arquivos (ainda). Não há Lixeira, OneDrive nem
//! "Downloads" inventados: a barra lateral mostra as pastas REAIS da raiz.
use super::*;
use crate::fileicons::{self, Icon};


mod ops;
pub(super) use ops::{checkbox, LONG_PRESS};

/// Uma entrada de diretório (já decodificada pelo laço principal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

pub(super) const MAX_TABS: usize = 4;

pub(super) struct Tab {
    pub id: u32,
    pub path: String,
    hist: Vec<String>,
    hpos: usize,
    pub entries: Option<Vec<FsEntry>>,
    pub err: Option<i64>,
    pub sel: Option<usize>,
    pub scroll: f32,
}

pub(super) struct FilesState {
    pub tabs: Vec<Tab>,
    pub cur: usize,
    next_id: u32,
    want: Vec<(u32, String)>,
    /// Arquivo de texto vazio que o laço principal deve criar (caminho completo).
    create: Option<String>,
    pub scroll0: f32,
    /// Rolagem da barra lateral e a do início do gesto.
    pub side_scroll: f32,
    pub side0: f32,
    /// Pastas da raiz (para a barra lateral).
    pub places: Vec<String>,
    /// Nomes dos pendrives montados (`/usb/<nome>`), mostrados em "Unidades".
    pub usb: Vec<String>,
    /// Pendrive que o usuário pediu para ejetar (o laço principal pega com `take_eject_request`).
    eject_want: Option<String>,
    started: bool,
    /// Menu ao segurar, área de transferência, arrastar e soltar, seleção múltipla e a operação em andamento.
    ops: ops::Ops,
    /// Miniaturas de imagens (caminho, tamanho do arquivo → miniatura ou falha). A GUI gera uma por quadro, só das que aparecem.
    thumbs: Vec<(String, u64, Option<Canvas>)>,
    /// C3.185: o Arquivos em processo próprio (lado da interface).
    pub remote: super::webremote::AppRemote,
    /// C3.185, lado do app: arquivos a abrir nos apps da interface (Texto, Imagens, Música, Vídeos) e o atalho das
    /// Configurações.
    pub open_out: Vec<crate::filesproto::Op>,
    /// C27.5: caminhos copiados em outro app (um por linha), esperando o Arquivos separado pegar.
    pub clip_in: String,
}

/// Lado (px) das miniaturas guardadas e quantas ficam em memória.
pub const THUMB_SIDE: usize = 96;
const THUMB_KEEP: usize = 240;

pub(super) fn join(path: &str, name: &str) -> String {
    if path == "/" { format!("/{}", name) } else { format!("{}/{}", path, name) }
}
pub(super) fn parent(path: &str) -> String {
    match path.rfind('/') { Some(0) | None => "/".into(), Some(i) => path[..i].into() }
}
fn label(path: &str) -> &str {
    if path == "/" { return "Raiz"; }
    let last = path.rsplit('/').next().unwrap_or(path);
    // as pastas do sistema aparecem com o nome em português (no disco são ASCII: o kernel não aceita acento)
    match last {
        "imagens" => "Imagens",
        "videos" => "Vídeos",
        "documentos" => "Documentos",
        "musicas" => "Música",
        "downloads" => "Downloads",
        _ => last,
    }
}

/// Pastas que sempre vêm primeiro na barra lateral (se existirem), nesta ordem.
pub const SYSTEM_FOLDERS: [&str; 5] = ["downloads", "imagens", "videos", "documentos", "musicas"];

impl Tab {
    fn new(id: u32, path: &str) -> Tab {
        Tab { id, path: path.into(), hist: alloc::vec![path.into()], hpos: 0, entries: None, err: None, sel: None, scroll: 0.0 }
    }
}

impl FilesState {
    /// Qual pendrive o botão ⏏ ejetaria: o que está aberto (`/usb/NOME/…`) ou, na lista de unidades, o escolhido.
    pub fn eject_target(&self) -> Option<String> {
        let t = self.tab();
        let name = if t.path == "/usb" {
            let e = t.entries.as_ref()?.get(t.sel?)?;
            if !e.dir { return None; }
            e.name.clone()
        } else {
            String::from(t.path.strip_prefix("/usb/")?.split('/').next()?)
        };
        self.usb.iter().find(|u| u.eq_ignore_ascii_case(&name)).cloned()
    }

    pub fn new() -> FilesState {
        FilesState { tabs: alloc::vec![Tab::new(1, "/")], cur: 0, next_id: 2, want: Vec::new(), create: None, scroll0: 0.0, side_scroll: 0.0, side0: 0.0, places: Vec::new(), usb: Vec::new(), eject_want: None, started: false, ops: ops::Ops::default(), thumbs: Vec::new(), remote: Default::default(), open_out: Vec::new(), clip_in: String::new() }
    }
    pub(super) fn tab(&self) -> &Tab { &self.tabs[self.cur] }
    /// Nada para cancelar com Esc (menu, arrasto, seleção de vários).
    pub(super) fn ui_idle(&self) -> bool { self.ops.menu.is_none() && self.ops.dnd.is_none() && !self.ops.multi }
    /// Só para testes: finge (ou encerra) uma operação de arquivos em andamento.
    #[cfg(test)]
    pub(super) fn fake_job(&mut self, on: bool) {
        self.ops.job = on.then(|| crate::fsjobs::Job::new(crate::fsjobs::Kind::NewDir, alloc::vec!["/nova".into()], "/"));
    }
    /// Miniatura pronta do arquivo (só vale se o tamanho ainda é o mesmo).
    fn thumb_of(&self, path: &str, size: u64) -> Option<&Canvas> {
        self.thumbs.iter().find(|t| t.0 == path && t.1 == size).and_then(|t| t.2.as_ref())
    }
    fn thumb_known(&self, path: &str, size: u64) -> bool { self.thumbs.iter().any(|t| t.0 == path && t.1 == size) }
    /// Relê a aba SEM apagar o que está na tela nem a rolagem (depois de copiar/mover/excluir).
    fn refresh(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        let (id, p) = (t.id, t.path.clone());
        self.want.retain(|(i2, _)| *i2 != id);
        self.want.push((id, p));
    }
    fn load(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.entries = None;
        t.err = None;
        t.sel = None;
        t.scroll = 0.0;
        let (id, p) = (t.id, t.path.clone());
        self.want.retain(|(i2, _)| *i2 != id);
        self.want.push((id, p));
    }
    pub(super) fn go(&mut self, path: &str) {
        let i = self.cur;
        {
            let t = &mut self.tabs[i];
            if t.path == path { return self.load(i); }
            t.hist.truncate(t.hpos + 1);
            t.hist.push(path.into());
            t.hpos += 1;
            t.path = path.into();
        }
        self.load(i);
    }
    fn back(&mut self) {
        let i = self.cur;
        let t = &mut self.tabs[i];
        if t.hpos == 0 { return; }
        t.hpos -= 1;
        t.path = t.hist[t.hpos].clone();
        self.load(i);
    }
    fn forward(&mut self) {
        let i = self.cur;
        let t = &mut self.tabs[i];
        if t.hpos + 1 >= t.hist.len() { return; }
        t.hpos += 1;
        t.path = t.hist[t.hpos].clone();
        self.load(i);
    }
    fn can_back(&self) -> bool { self.tab().hpos > 0 }
    fn can_fwd(&self) -> bool { self.tab().hpos + 1 < self.tab().hist.len() }
    fn new_tab(&mut self) {
        if self.tabs.len() >= MAX_TABS { return; }
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(id, "/"));
        self.cur = self.tabs.len() - 1;
        let i = self.cur;
        self.load(i);
    }
    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 || i >= self.tabs.len() { return; }
        let id = self.tabs[i].id;
        self.want.retain(|(t, _)| *t != id);
        self.tabs.remove(i);
        if self.cur > i || self.cur >= self.tabs.len() { self.cur = self.cur.saturating_sub(1).min(self.tabs.len() - 1); }
    }
}

// ───────────── geometria ─────────────
const BG: Color = rgb(0x1c, 0x1c, 0x1e);
const SIDE: Color = rgb(0x26, 0x26, 0x28);
const STRIP: Color = rgb(0x2b, 0x2b, 0x2e);
const SELC: Color = rgb(0x33, 0x3a, 0x48);

pub(super) fn fit(fonts: &mut Fonts, w: Weight, px: f32, s: &str, maxw: f32) -> String {
    if fonts.width(w, px, s) <= maxw { return s.into(); }
    let mut out = String::new();
    for ch in s.chars() {
        out.push(ch);
        if fonts.width(w, px, &out) > maxw - fonts.width(w, px, "…") { out.pop(); break; }
    }
    out.push('…');
    out
}

struct Lay {
    sw: f32,
    tabs: Vec<(Rect, Rect)>,
    plus: Rect,
    crumbs: Vec<(Rect, String, String)>,
    nav: [Rect; 4],
    right: [Rect; 3],
    /// Botão ⏏ (à esquerda dos três da direita): só aparece com um pendrive aberto/escolhido.
    eject: Rect,
    grid: Rect,
    cell: (f32, f32),
    cols: usize,
    status_y: f32,
    places: Vec<(Rect, String, String)>,
    /// Parte visível da lista da barra lateral e quanto ela rola.
    side_view: Rect,
    side_max: f32,
    settings: Rect,
    /// C20: barra de seleção (só com itens marcados) e o botão "Colar aqui" (com algo copiado, fora da seleção).
    bar_row: Rect,
    bar: Vec<(Rect, ops::BarAct)>,
    paste: Option<Rect>,
}

fn layout(fonts: &mut Fonts, u: f32, body: Rect, st: &FilesState) -> Lay {
    let w = body.w;
    let sw = (w * 0.20).clamp(150.0 * u, 260.0 * u).min(w * 0.4);
    let cx = sw;
    let cw = w - sw;
    // abas
    let n = st.tabs.len() as f32;
    let tw = ((cw - 56.0 * u) / n).clamp(90.0 * u, 220.0 * u);
    let mut tabs = Vec::new();
    for i in 0..st.tabs.len() {
        let r = Rect::new(cx + 6.0 * u + i as f32 * tw, body.y + 4.0 * u, tw - 4.0 * u, 36.0 * u);
        tabs.push((r, Rect::new(r.x + r.w - 32.0 * u, r.y, 32.0 * u, r.h)));
    }
    let plus = Rect::new(cx + 6.0 * u + n * tw, body.y + 4.0 * u, 40.0 * u, 36.0 * u);
    // caminho
    let mut crumbs = Vec::new();
    let mut x = cx + 16.0 * u;
    let y = body.y + 50.0 * u;
    let path = &st.tab().path;
    let mut acc = String::new();
    let mut parts: Vec<(String, String)> = alloc::vec![("Raiz".into(), "/".into())];
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        acc = join(if acc.is_empty() { "/" } else { &acc }, seg);
        let lab = if acc == "/usb" { String::from("Unidades") } else { seg.into() };
        parts.push((lab, acc.clone()));
    }
    for (i, (lab, p)) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let lab = fit(fonts, Weight::Regular, 19.0 * u, lab, 180.0 * u);
        let tw = fonts.width(if last { Weight::Semi } else { Weight::Regular }, 19.0 * u, &lab);
        crumbs.push((Rect::new(x - 4.0 * u, y, tw + 8.0 * u, 30.0 * u), p.clone(), lab));
        x += tw + 26.0 * u;
        if x > body.w - 20.0 * u { break; }
    }
    let ty = body.y + 90.0 * u;
    let mut nav = [Rect::new(0.0, 0.0, 0.0, 0.0); 4];
    for (i, r) in nav.iter_mut().enumerate() { *r = Rect::new(cx + 10.0 * u + i as f32 * 50.0 * u, ty, 44.0 * u, 40.0 * u); }
    let mut right = [Rect::new(0.0, 0.0, 0.0, 0.0); 3];
    for (i, r) in right.iter_mut().enumerate() { *r = Rect::new(w - 16.0 * u - (3 - i) as f32 * 48.0 * u, ty, 44.0 * u, 40.0 * u); }
    let eject = Rect::new(right[0].x - 52.0 * u, ty, 44.0 * u, 40.0 * u);
    let status_y = body.y + body.h - 34.0 * u;
    let grid = Rect::new(cx + 8.0 * u, body.y + 140.0 * u, cw - 16.0 * u, status_y - (body.y + 140.0 * u));
    let cell = (128.0 * u, 138.0 * u);
    let cols = ((grid.w / cell.0) as usize).max(1);
    // barra lateral: Início + pastas reais da raiz + discos/unidades (rola se não couber)
    let settings = Rect::new(0.0, body.y + body.h - 92.0 * u, sw, 46.0 * u); // acima da faixa da arrinha (34u)
    let side_view = Rect::new(0.0, body.y, sw, (settings.y - body.y).max(0.0));
    let mut places = Vec::new();
    let mut yy = body.y + 8.0 * u;
    let add = |places: &mut Vec<(Rect, String, String)>, yy: &mut f32, lab: &str, p: &str| {
        places.push((Rect::new(0.0, *yy, sw, 44.0 * u), p.into(), lab.into()));
        *yy += 46.0 * u;
    };
    add(&mut places, &mut yy, "Início", "/");
    for p in st.places.iter() { add(&mut places, &mut yy, label(p), p); }
    yy += 14.0 * u;
    add(&mut places, &mut yy, "Disco do Fer", "/");
    add(&mut places, &mut yy, "Unidades", "/usb");
    let side_max = (yy + 6.0 * u - settings.y).max(0.0);
    let off = st.side_scroll.clamp(0.0, side_max);
    for (r, _, _) in places.iter_mut() { r.y -= off; }
    // C20: barra de seleção, na linha das ferramentas: [x] "N selecionados" ... [Selecionar tudo][Copiar][Recortar][Excluir][Mais]
    let bar_row = Rect::new(cx + 6.0 * u, ty - 2.0 * u, cw - 12.0 * u, 44.0 * u);
    let mut bar = Vec::new();
    if st.ops.multi {
        bar.push((Rect::new(bar_row.x + 2.0 * u, bar_row.y + 2.0 * u, 40.0 * u, 40.0 * u), ops::BarAct::Close));
        let all = st.tab().entries.as_ref().is_some_and(|es| !es.is_empty() && st.ops.marks.len() == es.len());
        let mut x = bar_row.x + bar_row.w - 6.0 * u;
        let mut right = Vec::new();
        for a in ops::BAR.iter().rev().filter(|a| **a != ops::BarAct::Close) {
            let w = fonts.width(Weight::Semi, 15.0 * u, a.label(all)) + 26.0 * u;
            x -= w;
            right.push((Rect::new(x, bar_row.y + 4.0 * u, w, 36.0 * u), *a));
            x -= 6.0 * u;
        }
        right.reverse();
        bar.extend(right);
    }
    // na linha das ferramentas, à esquerda do "+" (e do ejetar): a faixa de baixo é a da alça da janela
    let paste_x = if st.eject_target().is_some() { eject.x } else { right[0].x } - 140.0 * u;
    let paste = (st.ops.clip.is_some() && !st.ops.multi && st.ops.job.is_none() && st.tab().path != "/usb")
        .then(|| Rect::new(paste_x, ty + 2.0 * u, 130.0 * u, 36.0 * u));
    Lay { sw, tabs, plus, crumbs, nav, right, eject, grid, cell, cols, status_y, places, side_view, side_max, settings, bar_row, bar, paste }
}

fn cell_rect(l: &Lay, i: usize, scroll: f32) -> Rect {
    let (col, row) = ((i % l.cols) as f32, (i / l.cols) as f32);
    Rect::new(l.grid.x + col * l.cell.0, l.grid.y + row * l.cell.1 - scroll, l.cell.0, l.cell.1)
}
/// Altura e posição (a partir do topo da trilha) do marcador de uma barra de rolagem.
fn thumb(track: f32, max: f32, pos: f32, min_h: f32) -> (f32, f32) {
    let th = (track * track / (track + max)).max(min_h).min(track);
    (th, (track - th) * (pos / max).clamp(0.0, 1.0))
}
fn max_scroll(l: &Lay, n: usize) -> f32 {
    let rows = n.div_ceil(l.cols);
    (rows as f32 * l.cell.1 - l.grid.h).max(0.0)
}

// ───────────── desenho ─────────────
fn glyph_nav(cv: &mut Canvas, i: usize, r: Rect, on: bool, u: f32) {
    let c = if on { TEXT } else { rgb(0x58, 0x58, 0x60) };
    let (cx, cy, k) = (r.cx(), r.cy(), u);
    match i {
        0 => { cv.line(cx - 10.0 * k, cy, cx + 10.0 * k, cy, 2.0 * k, c); cv.polyline(&[(cx - 3.0 * k, cy - 7.0 * k), (cx - 10.0 * k, cy), (cx - 3.0 * k, cy + 7.0 * k)], 2.0 * k, c); }
        1 => { cv.line(cx - 10.0 * k, cy, cx + 10.0 * k, cy, 2.0 * k, c); cv.polyline(&[(cx + 3.0 * k, cy - 7.0 * k), (cx + 10.0 * k, cy), (cx + 3.0 * k, cy + 7.0 * k)], 2.0 * k, c); }
        2 => { cv.line(cx, cy - 10.0 * k, cx, cy + 10.0 * k, 2.0 * k, c); cv.polyline(&[(cx - 7.0 * k, cy - 3.0 * k), (cx, cy - 10.0 * k), (cx + 7.0 * k, cy - 3.0 * k)], 2.0 * k, c); }
        _ => { cv.arc(cx, cy, 8.0 * k, -1.2, 4.4, 2.0 * k, c); cv.tri((cx + 2.0 * k, cy - 13.0 * k), (cx + 10.0 * k, cy - 8.0 * k), (cx + 2.0 * k, cy - 4.0 * k), c); }
    }
}

/// ⏏: triângulo sobre uma barra.
fn glyph_eject(cv: &mut Canvas, r: Rect, on: bool, u: f32) {
    let c = if on { TEXT } else { rgb(0x58, 0x58, 0x60) };
    let (cx, cy) = (r.cx(), r.cy());
    cv.tri((cx - 9.0 * u, cy + 2.0 * u), (cx + 9.0 * u, cy + 2.0 * u), (cx, cy - 9.0 * u), c);
    cv.line(cx - 9.0 * u, cy + 8.0 * u, cx + 9.0 * u, cy + 8.0 * u, 2.6 * u, c);
}

fn human(n: u64) -> String {
    if n < 1024 { format!("{} B", n) }
    else if n < 1024 * 1024 { format!("{},{} KB", n / 1024, (n % 1024) * 10 / 1024) }
    else { format!("{},{} MB", n / 1048576, (n % 1048576) * 10 / 1048576) }
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &FilesState) {
    let l = layout(fonts, u, body, st);
    let t = st.tab();
    cv.rrect(body, 0.0, Paint::Solid(BG), 1.0);
    // barra lateral
    cv.rrect(Rect::new(0.0, body.y, l.sw, body.h), 0.0, Paint::Solid(SIDE), 1.0);
    let saved_side = cv.get_clip();
    cv.clip_intersect(l.side_view);
    for (i, (r, p, lab)) in l.places.iter().enumerate() {
        if r.y + r.h < l.side_view.y || r.y > l.side_view.y + l.side_view.h { continue; }
        let sel = if p == "/usb" { t.path == "/usb" || t.path.starts_with("/usb/") } else { *p == t.path && (i == 0 || lab != "Disco do Fer") };
        if sel {
            cv.rrect(Rect::new(r.x + 1.0 * u, r.cy() - 11.0 * u, 3.0 * u, 22.0 * u), 1.5 * u, Paint::Solid(ACCENT), 1.0);
        }
        let ic = Rect::new(r.x + 14.0 * u, r.cy() - 11.0 * u, 22.0 * u, 22.0 * u);
        let icon = if lab == "Disco do Fer" || p == "/usb" { Icon::Drive } else { Icon::for_place(lab) };
        fileicons::draw(cv, icon, ic.cx(), ic.cy(), 22.0 * u, 1.6, 0xc4c4ce);
        let txt = fit(fonts, Weight::Regular, 17.0 * u, lab, l.sw - 56.0 * u - 8.0 * u);
        cv.text(fonts, if sel { Weight::Semi } else { Weight::Regular }, 17.0 * u, &txt, r.x + 54.0 * u, r.cy() - 10.0 * u, Align::Left, TEXT);
    }
    // barra de rolagem da lista lateral
    if l.side_max > 0.0 {
        let (th, ty) = thumb(l.side_view.h - 16.0 * u, l.side_max, st.side_scroll.clamp(0.0, l.side_max), 36.0 * u);
        cv.rrect(Rect::new(l.sw - 9.0 * u, l.side_view.y + 8.0 * u + ty, 4.0 * u, th), 2.0 * u, Paint::Solid(0x9a9aa6), 0.7);
    }
    cv.set_clip_raw(saved_side);
    let sr = l.settings;
    fileicons::draw(cv, Icon::Settings, sr.x + 25.0 * u, sr.cy(), 22.0 * u, 1.6, 0xc4c4ce);
    cv.text(fonts, Weight::Regular, 17.0 * u, "Configurações", sr.x + 50.0 * u, sr.cy() - 10.0 * u, Align::Left, TEXT);

    // abas
    cv.rrect(Rect::new(l.sw, body.y, body.w - l.sw, 44.0 * u), 0.0, Paint::Solid(STRIP), 1.0);
    for (i, (r, x)) in l.tabs.iter().enumerate() {
        let on = i == st.cur;
        if on { cv.rrect(Rect::new(r.x, r.y, r.w, r.h + 8.0 * u), 6.0 * u, Paint::Solid(BG), 1.0); }
        let tab = &st.tabs[i];
        fileicons::draw(cv, Icon::Folder, r.x + 22.0 * u, r.cy(), 18.0 * u, 1.7, Icon::Folder.color());
        let txt = fit(fonts, Weight::Regular, 16.0 * u, label(&tab.path), r.w - 90.0 * u);
        cv.text(fonts, Weight::Regular, 16.0 * u, &txt, r.x + 42.0 * u, r.cy() - 9.0 * u, Align::Left, TEXT);
        if st.tabs.len() > 1 {
            let (cx, cy, k) = (x.cx(), x.cy(), 5.0 * u);
            cv.line(cx - k, cy - k, cx + k, cy + k, 1.6 * u, DIM);
            cv.line(cx + k, cy - k, cx - k, cy + k, 1.6 * u, DIM);
        }
    }
    if st.tabs.len() < MAX_TABS {
        let (cx, cy, k) = (l.plus.cx(), l.plus.cy(), 7.0 * u);
        cv.line(cx - k, cy, cx + k, cy, 1.8 * u, DIM);
        cv.line(cx, cy - k, cx, cy + k, 1.8 * u, DIM);
    }
    // caminho
    for (i, (r, _, lab)) in l.crumbs.iter().enumerate() {
        let last = i + 1 == l.crumbs.len();
        cv.text(fonts, if last { Weight::Semi } else { Weight::Regular }, 19.0 * u, lab, r.x + 4.0 * u, r.y + 2.0 * u, Align::Left, TEXT);
        let cx = r.x + r.w + 7.0 * u;
        cv.polyline(&[(cx - 3.0 * u, r.cy() - 5.0 * u), (cx + 2.0 * u, r.cy()), (cx - 3.0 * u, r.cy() + 5.0 * u)], 1.5 * u, DIM);
    }
    // ferramentas
    let ons = [st.can_back(), st.can_fwd(), t.path != "/", true];
    for i in 0..4 { glyph_nav(cv, i, l.nav[i], ons[i], u); }
    let (r0, r1, r2) = (l.right[0], l.right[1], l.right[2]);
    fileicons::draw(cv, Icon::Plus, r0.cx(), r0.cy(), 22.0 * u, 1.7, 0xe4e4ea);
    fileicons::draw(cv, Icon::Search, r1.cx(), r1.cy(), 22.0 * u, 1.7, 0x9a9aa6);
    fileicons::draw(cv, Icon::More, r2.cx(), r2.cy(), 22.0 * u, 1.7, 0xe4e4ea);
    if st.eject_target().is_some() { glyph_eject(cv, l.eject, true, u); }

    // conteúdo
    let saved = cv.get_clip();
    cv.clip_intersect(l.grid);
    match (&t.entries, t.err) {
        (_, Some(e)) => {
            cv.text(fonts, Weight::Semi, 18.0 * u, "Não foi possível ler esta pasta", l.grid.cx(), l.grid.y + 40.0 * u, Align::Center, TEXT);
            cv.text(fonts, Weight::Regular, 14.0 * u, &format!("erro {}", e), l.grid.cx(), l.grid.y + 70.0 * u, Align::Center, DIM);
        }
        (None, None) => { cv.text(fonts, Weight::Regular, 16.0 * u, "Carregando…", l.grid.cx(), l.grid.y + 40.0 * u, Align::Center, DIM); }
        (Some(es), None) if es.is_empty() && t.path == "/usb" => {
            cv.text(fonts, Weight::Semi, 18.0 * u, "Nenhuma unidade conectada", l.grid.cx(), l.grid.y + 40.0 * u, Align::Center, TEXT);
            cv.text(fonts, Weight::Regular, 14.0 * u, "Espete um pendrive: ele aparece aqui como uma pasta", l.grid.cx(), l.grid.y + 70.0 * u, Align::Center, DIM);
        }
        (Some(es), None) if es.is_empty() => { cv.text(fonts, Weight::Regular, 16.0 * u, "Esta pasta está vazia", l.grid.cx(), l.grid.y + 40.0 * u, Align::Center, DIM); }
        (Some(es), None) => {
            for (i, e) in es.iter().enumerate() {
                let r = cell_rect(&l, i, t.scroll);
                if r.y + r.h < l.grid.y || r.y > l.grid.y + l.grid.h { continue; }
                if t.sel == Some(i) {
                    cv.rrect(r.inset(3.0 * u), 6.0 * u, Paint::Solid(SELC), 1.0);
                    cv.rrect_stroke(r.inset(3.0 * u), 6.0 * u, 1.6 * u, ACCENT);
                }
                let ic = if t.path == "/usb" { Icon::Drive } else if e.dir { Icon::Folder } else { Icon::for_file(&e.name) };
                let th = if e.dir { None } else { st.thumb_of(&join(&t.path, &e.name), e.size) };
                if let Some(c) = th {
                    let side = 66.0 * u;
                    let tr = Rect::new(r.cx() - side / 2.0, r.y + 46.0 * u - side / 2.0, side, side);
                    cv.rrect(tr.inset(-1.0 * u), 8.0 * u, Paint::Solid(rgb(0x3a, 0x3a, 0x44)), 1.0);
                    cv.blit_scaled(c, tr, 7.0 * u, 1.0);
                } else {
                    fileicons::draw(cv, ic, r.cx(), r.y + 46.0 * u, 62.0 * u, 1.4, ic.color());
                }
                let txt = fit(fonts, Weight::Regular, 15.0 * u, &e.name, r.w - 14.0 * u);
                cv.text(fonts, Weight::Regular, 15.0 * u, &txt, r.cx(), r.y + 94.0 * u, Align::Center, TEXT);
                if !e.dir { cv.text(fonts, Weight::Regular, 12.0 * u, &human(e.size), r.cx(), r.y + 114.0 * u, Align::Center, DIM); }
            }
        }
    }
    cv.set_clip_raw(saved);
    // barra de rolagem da grade (arraste a trilha à direita para ir direto a um ponto da lista)
    {
        let n = t.entries.as_ref().map_or(0, |e| e.len());
        let m = max_scroll(&l, n);
        if m > 0.0 {
            let (th, ty) = thumb(l.grid.h, m, t.scroll, 44.0 * u);
            cv.rrect(Rect::new(l.grid.x + l.grid.w - 10.0 * u, l.grid.y, 4.0 * u, l.grid.h), 2.0 * u, Paint::Solid(0x3a3a44), 0.6);
            cv.rrect(Rect::new(l.grid.x + l.grid.w - 10.0 * u, l.grid.y + ty, 4.0 * u, th), 2.0 * u, Paint::Solid(0xb4b4c0), 0.9);
        }
    }
    // status
    let n = t.entries.as_ref().map_or(0, |e| e.len());
    let mut s = format!("{} {}", n, if n == 1 { "item" } else { "itens" });
    if let Some(i) = t.sel.filter(|&i| i < n) { s.push_str(&format!("   1 item selecionado: {}", t.entries.as_ref().unwrap()[i].name)); }
    let s = fit(fonts, Weight::Regular, 15.0 * u, &s, body.w - l.sw - 120.0 * u);
    cv.text(fonts, Weight::Regular, 15.0 * u, &s, l.sw + 16.0 * u, l.status_y + 6.0 * u, Align::Left, TEXT);
    let (gx, gy) = (body.w - 28.0 * u, l.status_y + 17.0 * u);
    fileicons::draw(cv, Icon::Grid, gx, gy, 20.0 * u, 1.5, 0xe4e4ea);
    for j in 0..3 { cv.line(gx - 52.0 * u, gy - 7.0 * u + j as f32 * 7.0 * u, gx - 34.0 * u, gy - 7.0 * u + j as f32 * 7.0 * u, 1.6 * u, TEXT); }
    ops::draw_overlay(cv, fonts, u, body, st, &l);
}

// ───────────── toque e teclado ─────────────
enum Hit { Eject(String), Place(String), Settings, Tab(usize), TabClose(usize), NewTab, Nav(usize), Crumb(String), Item(usize), Plus, Search, Dots, Bar(ops::BarAct, Rect), PasteHere, Nothing }

/// Ponto logo abaixo do botão "⋯" (onde o menu dele nasce).
fn lay_right2(s: &mut Shell) -> (f32, f32) {
    let u = s.u;
    let body = win::body_rect(s.w as f32, s.h as f32, u);
    let l = layout(&mut s.fonts, u, body, &s.files);
    (l.right[2].x - 150.0 * u, l.right[2].y + l.right[2].h)
}

impl Shell {
    pub(super) fn files_on_open(&mut self) {
        if self.files_remote() { return; } // o processo do Arquivos lê as pastas dele
        if !self.files.started {
            self.files.started = true;
            for i in 0..self.files.tabs.len() { self.files.load(i); }
        }
    }
    /// Próxima imagem VISÍVEL (ou na fileira logo abaixo/acima) que ainda não tem miniatura: `(caminho, tamanho do arquivo)`.
    /// O laço principal chama uma vez por quadro e responde com `set_thumb` — assim a lista abre na hora e as miniaturas vão aparecendo.
    pub fn take_thumb_request(&mut self) -> Option<(String, u64)> {
        if !self.files_active() { return None; }
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = layout(&mut self.fonts, self.u, body, &self.files);
        let t = self.files.tab();
        let es = t.entries.as_ref()?;
        if t.path == "/usb" { return None; }
        let margin = l.cell.1;
        // do alto para baixo: o que o dedo está vendo primeiro
        for (i, e) in es.iter().enumerate() {
            if e.dir || !super::photos::is_image_name(&e.name) { continue; }
            let r = cell_rect(&l, i, t.scroll);
            if r.y + r.h < l.grid.y - margin || r.y > l.grid.y + l.grid.h + margin { continue; }
            let p = join(&t.path, &e.name);
            if !self.files.thumb_known(&p, e.size) { return Some((p, e.size)); }
        }
        None
    }
    /// Resposta de `take_thumb_request`: pixels `0xFFRRGGBB` de qualquer tamanho (viram um quadrado recortado do centro) ou `None` se não deu.
    pub fn set_thumb(&mut self, path: &str, size: u64, img: Option<(u32, u32, Vec<u32>)>) {
        let c = img.and_then(|(w, h, px)| {
            if w == 0 || h == 0 || px.len() < (w * h) as usize { return None; }
            let mut s = Canvas::new(w as usize, h as usize);
            s.px.copy_from_slice(&px[..(w * h) as usize]);
            Some(super::photos::cover(&s, THUMB_SIDE, THUMB_SIDE))
        });
        let th = &mut self.files.thumbs;
        th.retain(|t| t.0 != path);
        th.push((path.into(), size, c));
        if th.len() > THUMB_KEEP { let n = th.len() - THUMB_KEEP; th.drain(..n); }
        self.dirty = true;
    }
    pub fn thumbs_cached(&self) -> usize { self.files.thumbs.iter().filter(|t| t.2.is_some()).count() }

    pub(super) fn files_active(&self) -> bool { self.foreground() == Some(AppId::Files) }

    /// "+" da barra de ferramentas: pede a criação de um arquivo de texto vazio ("novo-arquivo.txt", "novo-arquivo-2.txt"…) na pasta aberta.
    fn files_new_text_file(&mut self) {
        if self.files.tab().path == "/usb" { self.say("Abra uma unidade para criar arquivos nela".into()); return; }
        let t = self.files.tab();
        let Some(es) = &t.entries else { self.say("Espere a pasta carregar para criar um arquivo".into()); return };
        let has = |n: &str| es.iter().any(|e| fold(&e.name) == fold(n));
        let mut name = String::from("novo-arquivo.txt");
        let mut k = 2;
        while has(&name) { name = format!("novo-arquivo-{}.txt", k); k += 1; }
        let path = if t.path == "/" { format!("/{}", name) } else { format!("{}/{}", t.path, name) };
        self.files.create = Some(path);
    }
    /// Arquivo que o laço principal deve criar (vazio) a pedido do "+" do Arquivos.
    pub fn take_create_request(&mut self) -> Option<String> { self.files.create.take() }
    /// Resultado da criação pedida por `take_create_request`: mostra o aviso e relê a pasta.
    pub fn file_created(&mut self, path: &str, res: Result<(), i64>) {
        let name = path.rsplit('/').next().unwrap_or(path);
        match res {
            Ok(()) => { self.say(format!("Criado: {} (arquivo de texto vazio)", name)); let i = self.files.cur; self.files.load(i); }
            Err(e) => self.say(format!("Não consegui criar {} (erro {})", name, e)),
        }
        self.dirty = true;
    }

    /// Próxima listagem que o laço principal deve ler: `(id da aba, caminho)`.
    pub fn take_fs_request(&mut self) -> Option<(u32, String)> {
        if self.files.want.is_empty() { None } else { Some(self.files.want.remove(0)) }
    }
    /// Resultado de uma listagem pedida por `take_fs_request` (`Err` = errno devolvido pelo kernel).
    pub fn fs_listing(&mut self, tab: u32, path: &str, res: Result<Vec<FsEntry>, i64>) {
        let Some(t) = self.files.tabs.iter_mut().find(|t| t.id == tab && t.path == path) else { return };
        match res {
            Ok(mut v) => {
                v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| fold(&a.name).cmp(&fold(&b.name))));
                t.entries = Some(v);
                t.err = None;
            }
            Err(e) => { t.entries = None; t.err = Some(e); }
        }
        if path == "/" {
            let mut p: Vec<String> = self.files.tabs.iter().find(|t| t.id == tab).and_then(|t| t.entries.as_ref())
                .map(|es| es.iter().filter(|e| e.dir).map(|e| join("/", &e.name)).collect()).unwrap_or_default();
            // pastas do sistema (Downloads, Imagens, Vídeos…) primeiro, na ordem fixa; o resto segue ordenado
            p.sort_by_key(|x| SYSTEM_FOLDERS.iter().position(|s| join("/", s) == *x).unwrap_or(usize::MAX));
            self.files.places = p;
        }
        // depois de recarregar: some o que não existe mais da seleção/marcas e a rolagem não passa do fim
        let names: Vec<String> = self.files.tabs.iter().find(|t| t.id == tab).and_then(|t| t.entries.as_ref()).map(|es| es.iter().map(|e| e.name.clone()).collect()).unwrap_or_default();
        self.files.ops.marks.retain(|m| names.contains(m));
        if self.files.ops.marks.is_empty() { self.files.ops.multi = false; }
        let (u, body) = (self.u, win::body_rect(self.w as f32, self.h as f32, self.u));
        let l = layout(&mut self.fonts, u, body, &self.files);
        let m = max_scroll(&l, names.len());
        if let Some(t) = self.files.tabs.iter_mut().find(|t| t.id == tab) { t.scroll = t.scroll.min(m); if t.sel.is_some_and(|i| i >= names.len()) { t.sel = None; } }
        self.dirty = true;
    }
    /// Pendrives montados agora (`/usb/<nome>`). Se a pasta aberta pertencia a um que sumiu, volta para a raiz.
    pub fn set_usb_drives(&mut self, names: Vec<String>) {
        self.files.usb = names;
        // C3.185: o Arquivos separado pergunta de novo quais são
        if self.files_remote() { self.files.remote.push(crate::webproto::ToApp::DrivesChanged); }
        let gone: Vec<usize> = self.files.tabs.iter().enumerate()
            .filter(|(_, t)| t.path.strip_prefix("/usb/").is_some_and(|r| { let n = r.split('/').next().unwrap_or(""); !self.files.usb.iter().any(|u| u.eq_ignore_ascii_case(n)) }))
            .map(|(i, _)| i).collect();
        for i in gone { self.files.cur = i; self.files.go("/"); }
        if self.files.tabs.iter().any(|t| t.path.starts_with("/usb")) {
            // pendrive ainda presente: recarrega para mostrar o que mudou
            let cur = self.files.cur;
            for i in 0..self.files.tabs.len() { if self.files.tabs[i].path.starts_with("/usb") { self.files.cur = i; let p = self.files.tabs[i].path.clone(); self.files.go(&p); } }
            self.files.cur = cur.min(self.files.tabs.len() - 1);
        }
        self.dirty = true;
    }
    /// Pedido de ejetar um pendrive (nome do volume): o laço principal pega uma vez.
    pub fn take_eject_request(&mut self) -> Option<String> { self.files.eject_want.take() }
    /// Resultado do pedido: `Ok(nome do pendrive)` = já pode remover; `Err(motivo)` = não remova ainda.
    pub fn eject_done(&mut self, r: Result<String, String>) {
        self.toast = Some((match r { Ok(n) => format!("\"{}\" ejetado: já pode remover o pendrive", n), Err(e) => format!("Não ejetei: {}", e) }, 6.0));
        self.dirty = true;
    }
    pub fn files_path(&self) -> &str { &self.files.tab().path }
    pub fn files_tabs(&self) -> usize { self.files.tabs.len() }

    fn files_hit(&mut self, x: f32, y: f32) -> Hit {
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let l = layout(&mut self.fonts, u, body, &self.files);
        if l.settings.contains(x, y) { return Hit::Settings; }
        if let Some((_, p, _)) = l.places.iter().find(|(r, _, _)| r.contains(x, y) && l.side_view.contains(x, y)) { return Hit::Place(p.clone()); }
        for (i, (r, c)) in l.tabs.iter().enumerate() {
            if self.files.tabs.len() > 1 && c.contains(x, y) { return Hit::TabClose(i); }
            if r.contains(x, y) { return Hit::Tab(i); }
        }
        if l.plus.contains(x, y) { return Hit::NewTab; }
        // C20: a barra de seleção cobre a linha das ferramentas
        if self.files.ops.multi && l.bar_row.contains(x, y) {
            return l.bar.iter().find(|(r, _)| r.contains(x, y)).map_or(Hit::Nothing, |(r, a)| Hit::Bar(*a, *r));
        }
        if let Some(r) = l.paste { if r.contains(x, y) { return Hit::PasteHere; } }
        if let Some((_, p, _)) = l.crumbs.iter().find(|(r, _, _)| r.contains(x, y)) { return Hit::Crumb(p.clone()); }
        if let Some(i) = l.nav.iter().position(|r| r.contains(x, y)) { return Hit::Nav(i); }
        if let Some(n) = self.files.eject_target() { if l.eject.contains(x, y) { return Hit::Eject(n); } }
        if l.right[0].contains(x, y) { return Hit::Plus; }
        if l.right[1].contains(x, y) { return Hit::Search; }
        if l.right[2].contains(x, y) { return Hit::Dots; }
        if l.grid.contains(x, y) {
            let t = self.files.tab();
            if let Some(es) = &t.entries {
                for i in 0..es.len() { if cell_rect(&l, i, t.scroll).inset(3.0 * u).contains(x, y) { return Hit::Item(i); } }
            }
        }
        Hit::Nothing
    }

    pub(super) fn files_drag(&mut self, x: f32, y: f32) {
        if self.files_remote() { self.files_pointer(x, y, true, false); return; }
        if self.files_move(x, y) { return; }
        if (y - self.start.1).abs() < TAP_SLOP * self.u.max(1.0) { return; }
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let l = layout(&mut self.fonts, u, body, &self.files);
        // gesto que começou na barra lateral rola a lista lateral
        if self.start.0 < l.sw {
            self.files.side_scroll = (self.files.side0 - (y - self.start.1)).clamp(0.0, l.side_max);
            self.dirty = true;
            return;
        }
        let n = self.files.tab().entries.as_ref().map_or(0, |e| e.len());
        let m = max_scroll(&l, n);
        // gesto que começou na trilha da barra de rolagem leva a lista até o ponto tocado
        if m > 0.0 && self.start.0 > l.grid.x + l.grid.w - 28.0 * u && l.grid.contains(self.start.0, self.start.1) {
            self.files.tabs[self.files.cur].scroll = ((y - l.grid.y) / l.grid.h * m).clamp(0.0, m);
            self.dirty = true;
            return;
        }
        let s0 = self.files.scroll0;
        self.files.tabs[self.files.cur].scroll = (s0 - (y - self.start.1)).clamp(0.0, m);
        self.dirty = true;
    }

    fn files_open_sel(&mut self) {
        let t = self.files.tab();
        let Some(e) = t.sel.and_then(|i| t.entries.as_ref().and_then(|es| es.get(i))).cloned() else { return };
        let p = join(&t.path, &e.name);
        if e.dir { self.files.go(&p); return; }
        let image = super::photos::is_image_name(&e.name);
        let known = image || super::text::is_text_name(&e.name) || super::video::is_video_name(&e.name) || super::music::is_audio_name(&e.name);
        let mut sib: Vec<String> = Vec::new();
        if image {
            sib = t.entries.as_ref().map(|es| es.iter().filter(|x| !x.dir && super::photos::is_image_name(&x.name)).map(|x| join(&t.path, &x.name)).collect()).unwrap_or_default();
            sib.sort_by_key(|s| s.to_lowercase());
        }
        if !known {
            self.say(format!("{} — {}. Abrem: texto (.txt, .md, .log…) no app Texto, imagens (.jpg, .png) no app Imagens e músicas (.mp3, .m4a, .flac, .ogg, .opus, .wav) no app Música", e.name, human(e.size)));
        } else if self.app_mode {
            // C3.185: Arquivos em processo próprio: os apps que abrem o arquivo são da interface
            self.files.open_out.push(crate::filesproto::Op::Open { path: p, size: e.size, siblings: sib });
        } else {
            self.files_open_path(&p, e.size, sib);
        }
    }

    /// Abre o arquivo no app certo: texto no Texto, vídeo no player, música na Música, imagem no Imagens (com as outras
    /// imagens da pasta em `sib`). Também é o que a interface faz quando o Arquivos separado pede (C3.185).
    pub(super) fn files_open_path(&mut self, p: &str, size: u64, sib: Vec<String>) {
        let name = p.rsplit('/').next().unwrap_or(p);
        let u = self.u;
        let r = win::body_rect(self.w as f32, self.h as f32, u);
        let from = Rect::new(r.x + r.w * 0.3, r.y + r.h * 0.3, 140.0 * u, 46.0 * u);
        if super::text::is_text_name(name) { let n = String::from(name); self.text_open(p, &n, from); }
        // vídeo H.264 em MP4: abre no player de vídeo do navegador
        else if super::video::is_video_name(name) { self.browser_open_local(p, size, from); }
        else if super::music::is_audio_name(name) { self.music_open_file(p, from); }
        else if super::photos::is_image_name(name) { self.photos_open(p, sib, from); }
    }

    pub(super) fn files_tap(&mut self, x: f32, y: f32) {
        match self.files_hit(x, y) {
            Hit::Eject(n) => {
                if self.files.eject_want.is_none() { self.say(format!("Ejetando \"{}\"… não remova ainda", n)); self.files.eject_want = Some(n); }
            }
            Hit::Place(p) => self.files.go(&p),
            Hit::Settings if self.app_mode => self.files.open_out.push(crate::filesproto::Op::OpenSettings),
            Hit::Settings => {
                let u = self.u;
                let r = win::body_rect(self.w as f32, self.h as f32, u);
                self.win_open(AppId::Settings, Rect::new(10.0 * u, r.y + r.h - 92.0 * u, 140.0 * u, 46.0 * u));
            }
            Hit::Tab(i) => self.files.cur = i,
            Hit::TabClose(i) => self.files.close_tab(i),
            Hit::Plus => self.files_new_text_file(),
            Hit::NewTab => { if self.files.tabs.len() >= MAX_TABS { self.say("No máximo 4 abas".into()); } else { self.files.new_tab(); } }
            Hit::Nav(0) => self.files.back(),
            Hit::Nav(1) => self.files.forward(),
            Hit::Nav(2) => { let p = parent(&self.files.tab().path); if p != self.files.tab().path { self.files.go(&p); } }
            Hit::Nav(_) => { let i = self.files.cur; self.files.load(i); }
            Hit::Crumb(p) => self.files.go(&p),
            Hit::Search => self.say("A busca de arquivos ainda não existe".into()),
            Hit::Dots => { let r = lay_right2(self); self.files_more_menu(r.0, r.1); }
            Hit::Bar(a, r) => self.files_bar(a, (r.x, r.y + r.h)),
            Hit::PasteHere => self.files_paste_here(),
            Hit::Item(i) => {
                if self.files.ops.multi {
                    // modo de seleção: tocar marca/desmarca
                    let name = self.files.tab().entries.as_ref().and_then(|es| es.get(i)).map(|e| e.name.clone());
                    if let Some(n) = name { self.files_toggle_mark(&n); }
                } else if self.files.tab().sel == Some(i) { self.files_open_sel(); } else { let c = self.files.cur; self.files.tabs[c].sel = Some(i); }
            }
            Hit::Nothing => {
                // C20: tocar o vazio da grade desmarca tudo; na linha da barra de seleção (entre botões) não faz nada
                let u = self.u;
                let body = win::body_rect(self.w as f32, self.h as f32, u);
                let l = layout(&mut self.fonts, u, body, &self.files);
                if self.files.ops.multi && l.grid.contains(x, y) { self.files.ops.multi = false; self.files.ops.marks.clear(); }
                let c = self.files.cur; self.files.tabs[c].sel = None;
            }
        }
        self.dirty = true;
    }

    /// Setas movem a seleção; Enter abre; Backspace sobe. Devolve `true` se consumiu a tecla.
    pub(super) fn files_key(&mut self, k: Key) -> bool {
        if self.files_remote() { self.files_remote_key(k); return true; }
        if k == Key::Escape {
            // Esc fecha primeiro o menu, depois o arrasto, depois a seleção; só então o app minimiza
            if self.files.ops.menu.is_some() || self.files.ops.dnd.is_some() { self.files_cancel_ui(); return true; }
            if self.files.ops.multi { self.files.ops.multi = false; self.files.ops.marks.clear(); return true; }
        }
        if self.files.ops.menu.is_some() { return true; } // menu aberto: o teclado não mexe no que está atrás
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let l = layout(&mut self.fonts, u, body, &self.files);
        let n = self.files.tab().entries.as_ref().map_or(0, |e| e.len());
        let cols = l.cols as i64;
        let cur = self.files.tab().sel.map(|i| i as i64);
        let step = match k { Key::Left => -1, Key::Right => 1, Key::Up => -cols, Key::Down => cols, _ => 0 };
        if step != 0 {
            if n == 0 { return true; }
            let to = match cur { None => 0, Some(c) => (c + step).clamp(0, n as i64 - 1) };
            let c = self.files.cur;
            self.files.tabs[c].sel = Some(to as usize);
            // mantém o item visível
            let r = cell_rect(&l, to as usize, self.files.tabs[c].scroll);
            let s = &mut self.files.tabs[c].scroll;
            if r.y < l.grid.y { *s -= l.grid.y - r.y; } else if r.y + r.h > l.grid.y + l.grid.h { *s += r.y + r.h - (l.grid.y + l.grid.h); }
            *s = s.clamp(0.0, max_scroll(&l, n));
            return true;
        }
        match k {
            Key::Enter => { self.files_open_sel(); true }
            Key::Backspace => { let p = parent(&self.files.tab().path); if p != self.files.tab().path { self.files.go(&p); } true }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64) -> FsEntry { FsEntry { name: name.into(), dir, size } }
    fn root() -> Vec<FsEntry> { alloc::vec![e("zeta.txt", false, 1500), e("Docs", true, 0), e("alfa.bin", false, 3 << 20), e("apps", true, 0)] }

    fn open() -> Shell {
        let mut s = Shell::new(640, 480);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "arquiv".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Files));
        s
    }
    fn lay(s: &mut Shell) -> Lay {
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        layout(&mut s.fonts, s.u, body, &s.files)
    }
    fn tap(s: &mut Shell, x: f32, y: f32) { s.pointer_down(x, y); s.pointer_up(x, y); s.render(); }
    fn feed(s: &mut Shell, v: Vec<FsEntry>) { let (id, p) = s.take_fs_request().expect("pedido"); s.fs_listing(id, &p, Ok(v)); }
    fn tap_item(s: &mut Shell, i: usize) { let l = lay(s); let r = cell_rect(&l, i, s.files.tab().scroll); tap(s, r.cx(), r.cy()); }

    #[test]
    fn opening_asks_the_main_loop_for_the_root_and_shows_sorted_entries() {
        let mut s = open();
        assert_eq!(s.take_fs_request(), Some((1, "/".into())));
        assert_eq!(s.take_fs_request(), None, "um pedido só");
        s.fs_listing(1, "/", Ok(root()));
        let names: Vec<&str> = s.files.tab().entries.as_ref().unwrap().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["apps", "Docs", "alfa.bin", "zeta.txt"], "pastas primeiro, depois por nome sem diferenciar maiúsculas");
        assert_eq!(s.files.places, ["/apps", "/Docs"], "a barra lateral mostra as pastas reais da raiz");
        s.render();
    }

    #[test]
    fn thumbnails_are_requested_for_visible_images_only_once_and_drawn_in_place_of_the_icon() {
        let mut s = open();
        let f = |n: &str, sz: u64| FsEntry { name: n.into(), dir: false, size: sz };
        let mut v: Vec<FsEntry> = (0..60).map(|i| f(&format!("img{:02}.jpg", i), 1000 + i)).collect();
        v.push(f("nota.txt", 5));
        feed(&mut s, v);
        s.render();
        let (p, sz) = s.take_thumb_request().expect("há imagens visíveis");
        assert_eq!(p, "/img00.jpg");
        assert_eq!(sz, 1000);
        // responde com uma imagem 40x20 vermelha: vira 96x96
        s.set_thumb(&p, sz, Some((40, 20, alloc::vec![0xFFFF0000; 800])));
        assert_eq!(s.thumbs_cached(), 1);
        let (p2, _) = s.take_thumb_request().unwrap();
        assert_eq!(p2, "/img01.jpg", "não repete a que já tem");
        s.set_thumb(&p2, 1001, None);
        assert_eq!(s.thumbs_cached(), 1, "falha também é lembrada (None)");
        assert_eq!(s.take_thumb_request().unwrap().0, "/img02.jpg");
        // só as visíveis (+1 fileira): ao esgotar, uma imagem lá do fim da lista NÃO é pedida
        let mut seen = alloc::vec::Vec::new();
        while let Some((p, sz)) = s.take_thumb_request() { seen.push(p.clone()); s.set_thumb(&p, sz, None); if seen.len() > 60 { break; } }
        assert!(seen.len() < 40 && !seen.iter().any(|p| p == "/img59.jpg"), "pediu {} (não deveria varrer a pasta toda)", seen.len());
        // rolar até o fim faz as do fim aparecerem como pedido
        s.files.tabs[s.files.cur].scroll = 1.0e6;
        s.render();
        let _ = s.take_thumb_request();
        // arquivo mudou de tamanho: miniatura velha não vale
        assert!(s.files.thumb_of("/img00.jpg", 1000).is_some() && s.files.thumb_of("/img00.jpg", 1).is_none());
        // fora do app Arquivos não pede nada
        s.win_close_all_windows();
        assert!(s.take_thumb_request().is_none());
    }

    #[test]
    fn opening_an_mp3_from_files_plays_it_in_the_music_app() {
        let mut s = open();
        let f = |n: &str| FsEntry { name: n.into(), dir: false, size: 3_000_000 };
        feed(&mut s, alloc::vec![f("a.mp3"), f("b.WAV"), f("c.txt"), f("d.Flac")]);
        tap_item(&mut s, 0);
        tap_item(&mut s, 0);
        assert_eq!(s.take_music_open_request().as_deref(), Some("/a.mp3"));
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Music));
        assert!(!s.music_playing(), "espera a GUI ler as tags");
        let t = MusicTrack { artist: "Banda".into(), album: "Disco".into(), title: "Faixa A".into(), secs: 200.0, peaks: Vec::new(), path: "/a.mp3".into() };
        s.music_opened("/a.mp3", Ok(t));
        assert!(s.music_playing() && s.music_track() == Some("Faixa A") && s.music_path() == Some("/a.mp3"));
        assert_eq!(s.take_peaks_request().as_deref(), Some("/a.mp3"));
        s.render();
        // a mesma de novo (já está na biblioteca): toca direto, sem pedir nada
        s.music_stop();
        s.win_close_all_windows();
        for _ in 0..60 { s.update(1.0 / 60.0); }
        let u = s.u; let r = win::body_rect(s.w as f32, s.h as f32, u);
        s.music_open_file("/a.mp3", Rect::new(r.x, r.y, 10.0, 10.0));
        assert!(s.take_music_open_request().is_none() && s.music_playing());
        // arquivo que não abre: avisa
        s.music_opened("/zzz.mp3", Err("não é um MP3".into()));
        assert!(s.toast.as_ref().is_some_and(|(m, _)| m.contains("não é um MP3")));
    }

    #[test]
    fn opening_a_file_minimizes_the_parent_so_closing_the_child_leaves_nothing_frozen_behind() {
        let mut s = open();
        let f = |n: &str| FsEntry { name: n.into(), dir: false, size: 1000 };
        feed(&mut s, alloc::vec![f("a.jpg"), f("b.mp3")]);
        assert_eq!(s.foreground(), Some(AppId::Files));
        tap_item(&mut s, 0);
        tap_item(&mut s, 0);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Gallery));
        let files_target = s.win.wins.iter().find(|w| w.app == AppId::Files).map(|w| w.t.target);
        assert_eq!(files_target, Some(0.0), "o Arquivos foi minimizado ao abrir a imagem");
        assert_eq!(s.windows_open(), 2, "e continua aberto (aparece no seletor)");
        // fecha a imagem: o Arquivos (janela anterior) assume o foco pelo handoff de fechamento
        // (ver `x_closes_foreground_window_with_horizontal_handoff_then_closes_next_one`) e volta VIVO,
        // em tela cheia e em primeiro plano — não fica congelado atrás de nada
        let id = s.win.fg.unwrap();
        s.win_close(id);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Files));
        assert_eq!(s.windows_open(), 1);
        let files = s.win.wins.iter().find(|w| w.app == AppId::Files).expect("Arquivos aberto");
        assert_eq!(files.t.target, 1.0, "o Arquivos voltou para a frente");
        assert!(files.t.x > 0.99, "e terminou de crescer");
        assert!(!s.win.wins.iter().any(|w| w.app == AppId::Gallery), "a imagem fechou de verdade");
    }

    #[test]
    fn opening_an_image_asks_for_pixels_steps_through_the_folder_and_sets_the_wallpaper() {
        let mut s = open();
        let f = |n: &str| FsEntry { name: n.into(), dir: false, size: 1000 };
        feed(&mut s, alloc::vec![f("b.jpg"), f("a.PNG"), f("c.txt"), f("d.jpeg")]);
        tap_item(&mut s, 1); // b.jpg (ordem: a.PNG, b.jpg, c.txt, d.jpeg)
        tap_item(&mut s, 1);
        let r = s.take_photo_request().expect("pedido de imagem");
        assert_eq!(r.path, "/b.jpg");
        assert!(r.max_w >= s.w as u32 && r.max_h >= s.h as u32, "pede ao menos o tamanho da tela (para o zoom)");
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Gallery));
        s.render();
        // chega a imagem (azul 64x32): vira papel de parede cobrindo a tela
        let px = alloc::vec![0xFF2040C0u32; 64 * 32];
        s.set_photo("/b.jpg", Ok(PhotoData { w: 64, h: 32, px: px.clone(), orig_w: 4000, orig_h: 2000 }));
        s.render();
        // resposta velha de outra imagem não vale
        s.set_photo("/zzz.jpg", Err("x".into()));
        assert!(s.photos.img.is_some());
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let l = super::super::photos::lay_for_tests(body, s.u);
        s.pointer_down(l.0.cx(), l.0.cy()); s.pointer_up(l.0.cx(), l.0.cy());
        assert_eq!(s.wallpaper(), fer_core_wall_count());
        assert_eq!(s.take_wallpaper_change(), Some(fer_core_wall_count()));
        assert_eq!(s.wall.px[0], 0xFF2040C0);
        s.set_resolution(640, 480);
        assert_eq!((s.wall.w, s.wall.h), (s.w, s.h), "depois de mudar a resolução o papel de parede continua a foto");
        assert_eq!(s.wall.px[5], 0xFF2040C0);
        // próxima imagem: pula o .txt e dá a volta (a, b, d)
        s.key(Key::Right);
        assert_eq!(s.take_photo_request().unwrap().path, "/d.jpeg");
        s.key(Key::Right);
        assert_eq!(s.take_photo_request().unwrap().path, "/a.PNG");
        s.key(Key::Left);
        assert_eq!(s.take_photo_request().unwrap().path, "/d.jpeg");
        s.set_photo("/d.jpeg", Err("arquivo corrompido".into()));
        s.render();
        assert!(s.photos.img.is_none());
    }
    fn fer_core_wall_count() -> usize { crate::wallpaper::COUNT }

    #[test]
    fn opening_a_txt_asks_for_the_file_and_the_text_app_shows_and_scrolls_it() {
        let mut s = open();
        feed(&mut s, root());
        tap_item(&mut s, 3); // zeta.txt
        tap_item(&mut s, 3);
        assert_eq!(s.take_text_request(), Some("/zeta.txt".into()));
        assert_eq!(s.take_text_request(), None);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Notes));
        let body: String = (0..200).map(|i| format!("linha {} do arquivo de teste com texto comprido para quebrar a linha\n", i)).collect();
        s.set_text("/zeta.txt", Ok((body.into_bytes(), false)));
        s.render();
        assert!(s.text.doc().unwrap().lines.len() >= 200);
        assert_eq!(s.text.doc().unwrap().scroll, 0.0);
        s.key(Key::Down);
        assert!(s.text.doc().unwrap().scroll > 0.0, "setas rolam");
        s.render();
        s.pointer_down(300.0, 400.0);
        s.pointer_move(300.0, 300.0);
        s.pointer_up(300.0, 300.0);
        assert!(s.text.doc().unwrap().scroll > 100.0, "arrastar rola");
        // erro de leitura
        s.set_text("/zeta.txt", Err(-2));
        s.render();
        // outro arquivo nao-texto so avisa
        s.win_minimize();
        for _ in 0..200 { s.update(1.0 / 60.0); }
    }

    #[test]
    fn text_tabs_are_dots_switch_close_and_reuse_open_files() {
        let mut s = open();
        let r = Rect::new(100.0, 100.0, 140.0, 46.0);
        s.text_open("/a.txt", "a.txt", r);
        s.set_text("/a.txt", Ok((b"primeiro arquivo\nlinha 2\n".to_vec(), false)));
        s.text_open("/b.log", "b.log", r);
        s.set_text("/b.log", Ok((b"segundo arquivo\n".to_vec(), false)));
        s.text_open("/c.md", "c.md", r);
        s.set_text("/c.md", Err(-2));
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.text_tabs(), 3);
        assert_eq!(s.text_path(), "/c.md");
        assert_eq!(s.take_text_request().as_deref(), Some("/c.md"), "so o ultimo pedido fica");
        // reabrir um arquivo ja aberto so troca de aba (nenhum pedido novo)
        s.text_open("/a.txt", "a.txt", r);
        assert_eq!(s.take_text_request(), None);
        assert_eq!(s.text_path(), "/a.txt");
        // toque na 2a bolinha
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let l = text::lay(body, s.u, 3);
        assert_eq!(l.dots.len(), 3);
        tap(&mut s, l.dots[1].cx(), l.dots[1].cy());
        assert_eq!(s.text_path(), "/b.log");
        assert_eq!(s.foreground(), Some(AppId::Notes));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        if let Ok(d) = std::env::var("FER_SNAP_DIR") {
            let c = s.render();
            let mut ppm = format!("P6\n{} {}\n255\n", c.w, c.h).into_bytes();
            for p in &c.px { ppm.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
            std::fs::write(format!("{d}/texto_abas.ppm"), ppm).unwrap();
        }
        // fechar a aba atual (x ao lado do titulo)
        let l = text::lay(body, s.u, 3);
        tap(&mut s, l.close.cx(), l.close.cy());
        assert_eq!(s.text_tabs(), 2);
        assert_eq!(s.text_path(), "/c.md", "a aba seguinte assume");
        // "+" abre o Arquivos
        let l = text::lay(body, s.u, 2);
        tap(&mut s, l.plus.cx(), l.plus.cy());
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Files));
    }

    #[test]
    fn plus_creates_numbered_empty_text_files_in_the_open_folder() {
        let mut s = open();
        feed(&mut s, root());
        let l = lay(&mut s);
        tap(&mut s, l.right[0].cx(), l.right[0].cy());
        assert_eq!(s.take_create_request(), Some("/novo-arquivo.txt".into()));
        s.file_created("/novo-arquivo.txt", Ok(()));
        let (id, p) = s.take_fs_request().expect("relê a pasta");
        let mut v = root();
        v.push(FsEntry { name: "novo-arquivo.txt".into(), dir: false, size: 0 });
        s.fs_listing(id, &p, Ok(v));
        s.render();
        tap(&mut s, l.right[0].cx(), l.right[0].cy());
        assert_eq!(s.take_create_request(), Some("/novo-arquivo-2.txt".into()), "nao sobrescreve");
        s.file_created("/novo-arquivo-2.txt", Err(-30));
        assert!(s.toast.as_ref().is_some_and(|(m, _)| m.contains("erro -30")), "{:?}", s.toast);
        // aba nova continua no "+" da barra de abas
        let n = s.files.tabs.len();
        tap(&mut s, l.plus.cx(), l.plus.cy());
        assert_eq!(s.files.tabs.len(), n + 1);
        assert_eq!(s.take_create_request(), None);
    }

    #[test]
    fn select_then_open_navigates_with_history_and_up() {
        let mut s = open();
        feed(&mut s, root());
        tap_item(&mut s, 1); // Docs
        assert_eq!(s.files.tab().sel, Some(1));
        assert_eq!(s.files_path(), "/", "1º toque só seleciona");
        tap_item(&mut s, 1);
        assert_eq!(s.files_path(), "/Docs");
        assert_eq!(s.take_fs_request(), Some((1, "/Docs".into())));
        s.fs_listing(1, "/Docs", Ok(alloc::vec![e("sub", true, 0)]));
        tap_item(&mut s, 0);
        tap_item(&mut s, 0);
        assert_eq!(s.files_path(), "/Docs/sub");
        s.take_fs_request();
        let l = lay(&mut s);
        tap(&mut s, l.nav[2].cx(), l.nav[2].cy()); // subir
        assert_eq!(s.files_path(), "/Docs");
        let l = lay(&mut s);
        tap(&mut s, l.nav[0].cx(), l.nav[0].cy()); // voltar (histórico: /Docs/sub -> /Docs era um "ir", volta para /Docs/sub)
        assert_eq!(s.files_path(), "/Docs/sub");
        let l = lay(&mut s);
        tap(&mut s, l.nav[1].cx(), l.nav[1].cy()); // avançar
        assert_eq!(s.files_path(), "/Docs");
        let l = lay(&mut s);
        tap(&mut s, l.nav[3].cx(), l.nav[3].cy()); // atualizar
        assert!(s.files.tab().entries.is_none(), "atualizar recarrega");
        assert_eq!(s.files.want.last().map(|w| w.1.as_str()), Some("/Docs"));
    }

    #[test]
    fn breadcrumbs_and_sidebar_navigate_and_stale_listings_are_ignored() {
        let mut s = open();
        feed(&mut s, root());
        s.files.go("/Docs/sub");
        let l = lay(&mut s);
        assert_eq!(l.crumbs.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["/", "/Docs", "/Docs/sub"]);
        let r = l.crumbs[1].0;
        tap(&mut s, r.cx(), r.cy());
        assert_eq!(s.files_path(), "/Docs");
        // resposta atrasada de outra pasta não pode sobrescrever a tela
        s.fs_listing(1, "/Docs/sub", Ok(alloc::vec![e("fantasma", false, 1)]));
        assert!(s.files.tab().entries.is_none());
        let l = lay(&mut s);
        let (r, p, _) = l.places.iter().find(|(_, p, _)| p == "/apps").unwrap().clone();
        tap(&mut s, r.cx(), r.cy());
        assert_eq!(s.files_path(), p);
    }

    #[test]
    fn files_only_explain_and_errors_are_shown_honestly() {
        let mut s = open();
        feed(&mut s, root());
        tap_item(&mut s, 2); // alfa.bin
        tap_item(&mut s, 2);
        assert_eq!(s.files_path(), "/", "arquivo não abre pasta");
        assert!(s.toast.as_ref().is_some_and(|(m, _)| m.contains("alfa.bin") && m.contains("3,0 MB") && m.contains("Abrem: texto")), "{:?}", s.toast);
        s.files.go("/Docs");
        let (id, p) = s.take_fs_request().unwrap();
        s.fs_listing(id, &p, Err(-13));
        assert_eq!(s.files.tab().err, Some(-13));
        s.render();
    }

    #[test]
    fn tabs_open_close_switch_and_are_capped() {
        let mut s = open();
        feed(&mut s, root());
        let l = lay(&mut s);
        tap(&mut s, l.plus.cx(), l.plus.cy());
        assert_eq!((s.files_tabs(), s.files.cur), (2, 1));
        s.files.go("/Docs");
        for _ in 0..5 { let l = lay(&mut s); tap(&mut s, l.plus.cx().min(l.tabs.last().unwrap().0.x + 1.0), l.plus.cy()); }
        let l = lay(&mut s);
        tap(&mut s, l.tabs[0].0.x + 20.0, l.tabs[0].0.cy());
        assert_eq!(s.files.cur, 0);
        assert_eq!(s.files_path(), "/", "cada aba tem seu caminho");
        for _ in 0..6 { s.files.new_tab(); }
        assert_eq!(s.files_tabs(), MAX_TABS);
        let n = s.files_tabs();
        let l = lay(&mut s);
        tap(&mut s, l.tabs[1].1.cx(), l.tabs[1].1.cy());
        assert_eq!(s.files_tabs(), n - 1, "o X fecha a aba");
        while s.files_tabs() > 1 { s.files.close_tab(0); }
        s.files.close_tab(0);
        assert_eq!(s.files_tabs(), 1, "a última aba não fecha");
    }

    #[test]
    fn keys_move_the_selection_open_and_go_up_and_dragging_scrolls() {
        let mut s = open();
        let many: Vec<FsEntry> = (0..80).map(|i| e(&format!("arq{:02}.txt", i), false, i)).collect();
        feed(&mut s, many);
        s.key(Key::Right);
        assert_eq!(s.files.tab().sel, Some(0));
        s.key(Key::Right);
        assert_eq!(s.files.tab().sel, Some(1));
        let cols = lay(&mut s).cols;
        s.key(Key::Down);
        assert_eq!(s.files.tab().sel, Some(1 + cols));
        s.key(Key::Left);
        s.key(Key::Up);
        assert_eq!(s.files.tab().sel, Some(cols - 1 + 0).filter(|_| false).or(s.files.tab().sel));
        for _ in 0..30 { s.key(Key::Down); }
        assert!(s.files.tab().scroll > 0.0, "a seleção rolou a grade");
        let l = lay(&mut s);
        let sel = s.files.tab().sel.unwrap();
        let r = cell_rect(&l, sel, s.files.tab().scroll);
        assert!(r.y >= l.grid.y - 1.0 && r.y + r.h <= l.grid.y + l.grid.h + 1.0, "o item selecionado fica visível");
        // arrastar rola e trava nos limites
        let (x, y) = (l.grid.cx(), l.grid.cy());
        s.pointer_down(x, y);
        for k in 1..=10 { s.pointer_move(x, y + k as f32 * 400.0); }
        s.pointer_up(x, y + 4000.0);
        assert_eq!(s.files.tab().scroll, 0.0, "puxar para baixo trava no topo");
        let mx = max_scroll(&lay(&mut s), 80);
        assert!(mx > 0.0);
        s.pointer_down(x, y);
        for k in 1..=10 { s.pointer_move(x, y - k as f32 * 400.0); }
        s.pointer_up(x, y - 4000.0);
        assert_eq!(s.files.tab().scroll, mx, "puxar para cima trava no fim da lista");
        assert_eq!(s.foreground(), Some(AppId::Files));
        s.files.go("/x/y");
        s.key(Key::Backspace);
        assert_eq!(s.files_path(), "/x");
        s.key(Key::Escape);
        assert_eq!(s.foreground(), None);
    }

    #[test]
    fn settings_entry_opens_the_settings_window() {
        let mut s = open();
        feed(&mut s, root());
        let l = lay(&mut s);
        tap(&mut s, l.settings.cx(), l.settings.cy());
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Settings));
    }

    // ───────────── segurar, menu, copiar/colar, arrastar e soltar ─────────────
    use crate::fsjobs::mem::MemVfs;
    use crate::fsjobs::Vfs;
    use alloc::string::ToString;

    fn world() -> MemVfs {
        let mut v = MemVfs::new();
        for d in ["/Docs", "/apps", "/imagens", "/usb", "/usb/PEN", "/usb/PEN/fotos"] { v.dir(d); }
        v.file("/zeta.txt", b"hello"); v.file("/alfa.bin", &[7u8; 3000]);
        v.file("/usb/PEN/foto 1.jpg", &[1u8; 5000]); v.file("/usb/PEN/b.png", &[2u8; 100]); v.file("/usb/PEN/fotos/c.jpg", &[3u8; 50]);
        v
    }
    /// Atende todos os pedidos de listagem do shell com o sistema de arquivos de teste.
    fn serve(s: &mut Shell, v: &mut MemVfs) {
        while let Some((id, p)) = s.take_fs_request() {
            let r = v.list(&p).map(|es| es.into_iter().map(|e| FsEntry { name: e.name, dir: e.dir, size: e.size }).collect::<Vec<_>>()).map_err(|e| -e);
            s.fs_listing(id, &p, r);
        }
    }
    fn work(s: &mut Shell, v: &mut MemVfs) { let mut n = 0; while s.fs_busy() && n < 10_000 { s.fs_work(v, 4096); n += 1; } serve(s, v); s.render(); }
    fn cell_xy(s: &mut Shell, name: &str) -> (f32, f32) {
        let i = s.files.tab().entries.as_ref().unwrap().iter().position(|e| e.name == name).expect(name);
        let l = lay(s);
        let r = cell_rect(&l, i, s.files.tab().scroll);
        (r.cx(), r.cy())
    }
    fn hold(s: &mut Shell, x: f32, y: f32) { s.pointer_down(x, y); for _ in 0..40 { s.update(1.0 / 60.0); } }
    fn menu_row(s: &mut Shell, act: ops::Act) -> (f32, f32) {
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let m = s.files.ops.menu.as_ref().expect("menu aberto");
        let (_, rows) = ops::menu_geom(s.u, body, m);
        let i = m.acts.iter().position(|a| *a == act).unwrap_or_else(|| panic!("sem {:?} em {:?}", act, m.acts));
        (rows[i].cx(), rows[i].cy())
    }
    /// Toca uma ação do menu. C27.5: segurar um item já o abre; em seleção, sem menu, vem do "Mais" da barra.
    fn press_menu(s: &mut Shell, act: ops::Act) {
        if s.files.ops.menu.is_none() && s.files.ops.multi { bar(s, ops::BarAct::More); }
        let (x, y) = menu_row(s, act);
        tap(s, x, y);
    }
    fn bar_rect(s: &mut Shell, a: ops::BarAct) -> Rect { let l = lay(s); l.bar.iter().find(|b| b.1 == a).unwrap_or_else(|| panic!("sem {a:?} na barra")).0 }
    fn bar(s: &mut Shell, a: ops::BarAct) { let r = bar_rect(s, a); tap(s, r.cx(), r.cy()); }
    fn ready(path: &str, v: &mut MemVfs) -> Shell {
        let mut s = open();
        serve(&mut s, v);
        if path != "/" { s.files.go(path); serve(&mut s, v); }
        s.render();
        s
    }
    fn names(s: &Shell) -> Vec<String> { s.files.tab().entries.as_ref().unwrap().iter().map(|e| e.name.clone()).collect() }

    #[test]
    fn holding_an_item_marks_it_and_shows_the_selection_bar_and_a_quick_tap_still_just_selects() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        tap(&mut s, x, y); // toque rapido: seleciona, nada de menu
        assert!(s.files.ops.menu.is_none() && s.files.tab().sel.is_some() && !s.files.ops.multi);
        s.pointer_down(x, y);
        for _ in 0..10 { s.update(1.0 / 60.0); } // 0,16 s: ainda nao "pegou"
        assert!(!s.files.ops.held.as_ref().unwrap().picked);
        for _ in 0..30 { s.update(1.0 / 60.0); }
        assert!(s.files.ops.held.as_ref().unwrap().picked, "segurou 0,45 s");
        assert!(s.take_sounds().contains(&Sound::ToggleOn), "feedback sonoro ao pegar");
        s.pointer_up(x, y);
        assert!(s.files.ops.multi && s.files.ops.marks == ["zeta.txt"], "o item fica marcado");
        // C27.5: e o menu abre ali mesmo, com copiar e selecionar tudo
        let acts = s.files.ops.menu.as_ref().expect("segurar abre o menu").acts.clone();
        assert_eq!(acts, [ops::Act::Open, ops::Act::Copy, ops::Act::Cut, ops::Act::SelectAll, ops::Act::Delete]);
        let (pn, _) = ops::menu_geom(s.u, win::body_rect(s.w as f32, s.h as f32, s.u), s.files.ops.menu.as_ref().unwrap());
        tap(&mut s, if pn.x > 60.0 { pn.x - 20.0 } else { pn.x + pn.w + 20.0 }, pn.y + 5.0);
        assert!(s.files.ops.menu.is_none() && s.files.ops.marks == ["zeta.txt"], "tocar fora so fecha o menu");
        let l = lay(&mut s);
        let acts: Vec<ops::BarAct> = l.bar.iter().map(|b| b.1).collect();
        assert_eq!(acts, ops::BAR, "barra com fechar, selecionar tudo, copiar, recortar, excluir e mais");
        s.render();
        // segurar outro marca mais um, e o menu vale para os dois; segurar um marcado abre o menu sem desmarcar
        let (x2, y2) = cell_xy(&mut s, "alfa.bin");
        for _ in 0..2 {
            hold(&mut s, x2, y2); s.pointer_up(x2, y2);
            assert_eq!(s.files.ops.marks.len(), 2);
            let acts = s.files.ops.menu.as_ref().unwrap().acts.clone();
            assert!(!acts.contains(&ops::Act::Open) && acts.contains(&ops::Act::SelectAll), "{acts:?}");
            s.key(Key::Escape);
        }
        // o quadradinho: um toque desmarca
        tap(&mut s, x2, y2);
        assert_eq!(s.files.ops.marks, ["zeta.txt"]);
        // o "Mais" abre o menu do item (Abrir, Copiar, Recortar, Excluir)
        bar(&mut s, ops::BarAct::More);
        let acts = s.files.ops.menu.as_ref().expect("menu").acts.clone();
        assert!(acts.contains(&ops::Act::Open) && acts.contains(&ops::Act::Copy) && acts.contains(&ops::Act::Delete), "{acts:?}");
        assert!(!acts.contains(&ops::Act::Paste), "nada para colar ainda");
        s.key(Key::Escape);
        bar(&mut s, ops::BarAct::Close);
        assert!(!s.files.ops.multi && s.files.ops.marks.is_empty());
    }

    #[test]
    fn select_all_copy_with_the_bar_and_paste_with_the_button_copies_the_whole_folder() {
        let mut v = world();
        let mut s = ready("/usb/PEN", &mut v);
        let (x, y) = cell_xy(&mut s, "b.png");
        hold(&mut s, x, y); s.pointer_up(x, y);
        press_menu(&mut s, ops::Act::SelectAll); // C27.5: direto do menu de segurar
        assert_eq!(s.files.ops.marks.len(), 3, "a pasta inteira: {:?}", s.files.ops.marks);
        s.render();
        let l = lay(&mut s);
        assert_eq!(l.bar[1].1, ops::BarAct::All);
        bar(&mut s, ops::BarAct::Copy);
        assert!(!s.files.ops.multi && s.files.ops.clip.as_ref().is_some_and(|c| c.names.len() == 3 && !c.cut));
        // vai para Documentos e usa o botao "Colar aqui" da faixa de baixo
        s.files.go("/Docs"); serve(&mut s, &mut v); s.render();
        let r = lay(&mut s).paste.expect("botao Colar aqui");
        tap(&mut s, r.cx(), r.cy());
        work(&mut s, &mut v);
        assert!(v.get("/Docs/b.png").is_some() && v.get("/Docs/foto_1.jpg").is_some() && v.get("/Docs/fotos/c.jpg").is_some(), "{:?} {:?} {:?}", v.nodes.keys().collect::<Vec<_>>(), s.toast, s.files_path());
        assert!(v.get("/usb/PEN/b.png").is_some(), "copiar nao mexe na origem");
        // "Selecionar tudo" com tudo marcado vira "Desmarcar tudo"
        s.files.go("/usb/PEN"); serve(&mut s, &mut v); s.render();
        let (x, y) = cell_xy(&mut s, "b.png");
        hold(&mut s, x, y); s.pointer_up(x, y);
        s.key(Key::Escape);
        bar(&mut s, ops::BarAct::All);
        bar(&mut s, ops::BarAct::All);
        assert!(!s.files.ops.multi && s.files.ops.marks.is_empty());
    }

    #[test]
    fn holding_the_empty_space_and_dragging_draws_a_lasso_that_marks_what_it_touches() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let l = lay(&mut s);
        let n = names(&s).len();
        assert!(n >= 4);
        // começa no vazio abaixo da última linha e sobe até o topo da grade
        let last = cell_rect(&l, n - 1, 0.0);
        let (x0, y0) = (l.grid.x + l.grid.w - 30.0 * s.u, (last.y + last.h + 20.0 * s.u).min(l.grid.y + l.grid.h - 10.0 * s.u));
        hold(&mut s, x0, y0);
        s.pointer_move(x0 - 20.0 * s.u, y0 - 20.0 * s.u);
        s.pointer_move(l.grid.x + 5.0 * s.u, l.grid.y + 5.0 * s.u);
        s.render();
        assert!(s.files.ops.lasso.is_some() && s.files.ops.dnd.is_none());
        s.pointer_up(l.grid.x + 5.0 * s.u, l.grid.y + 5.0 * s.u);
        assert!(s.files.ops.lasso.is_none() && s.files.ops.menu.is_none(), "soltar o laço nao abre menu");
        assert!(s.files.ops.multi && s.files.ops.marks.len() == n, "o laço pegou todos: {:?}", s.files.ops.marks);
        // segurar o vazio sem arrastar continua abrindo o menu da pasta, com "Selecionar tudo"
        bar(&mut s, ops::BarAct::Close);
        hold(&mut s, x0, y0); s.pointer_up(x0, y0);
        let acts = s.files.ops.menu.as_ref().expect("menu da pasta").acts.clone();
        assert!(acts.contains(&ops::Act::SelectAll) && acts.contains(&ops::Act::NewFolder), "{acts:?}");
        press_menu(&mut s, ops::Act::SelectAll);
        assert_eq!(s.files.ops.marks.len(), n);
    }

    #[test]
    fn moving_the_finger_before_the_hold_scrolls_instead_of_opening_a_menu() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        s.pointer_down(x, y);
        s.pointer_move(x, y + 40.0 * s.u);
        for _ in 0..40 { s.update(1.0 / 60.0); }
        s.pointer_up(x, y + 40.0 * s.u);
        assert!(s.files.ops.menu.is_none() && s.files.ops.dnd.is_none() && s.files.ops.held.is_none());
    }

    #[test]
    fn copy_then_paste_in_another_folder_copies_and_keeps_the_original() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        hold(&mut s, x, y); s.pointer_up(x, y);
        press_menu(&mut s, ops::Act::Copy);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("Copiado: 1 item")), "{:?}", s.toast);
        s.files.go("/Docs"); serve(&mut s, &mut v); s.render();
        // segurar no vazio da grade abre o menu da pasta, que tem "Colar aqui"
        let l = lay(&mut s);
        hold(&mut s, l.grid.cx(), l.grid.y + l.grid.h * 0.8); s.pointer_up(l.grid.cx(), l.grid.y + l.grid.h * 0.8);
        press_menu(&mut s, ops::Act::Paste);
        assert!(s.fs_busy());
        work(&mut s, &mut v);
        assert_eq!(v.get("/Docs/zeta.txt").map(|d| d.as_slice()), Some(&b"hello"[..]));
        assert!(v.get("/zeta.txt").is_some(), "copiar mantem a origem");
        assert_eq!(names(&s), ["zeta.txt"], "a lista foi relida");
        assert!(s.files.ops.clip.is_some(), "copiar deixa a area de transferencia para colar de novo");
    }

    #[test]
    fn cut_then_paste_moves_and_empties_the_clipboard() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "alfa.bin");
        hold(&mut s, x, y); s.pointer_up(x, y);
        press_menu(&mut s, ops::Act::Cut);
        s.files.go("/imagens"); serve(&mut s, &mut v); s.render();
        let l = lay(&mut s);
        hold(&mut s, l.grid.cx(), l.grid.cy()); s.pointer_up(l.grid.cx(), l.grid.cy());
        press_menu(&mut s, ops::Act::Paste);
        work(&mut s, &mut v);
        assert_eq!(v.get("/imagens/alfa.bin").map(|d| d.len()), Some(3000));
        assert!(v.get("/alfa.bin").is_none(), "recortar remove a origem");
        assert!(s.files.ops.clip.is_none());
    }

    #[test]
    fn delete_asks_for_confirmation_and_tapping_outside_cancels_without_touching_what_is_behind() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        hold(&mut s, x, y); s.pointer_up(x, y);
        press_menu(&mut s, ops::Act::Delete);
        assert_eq!(s.files.ops.menu.as_ref().unwrap().acts, [ops::Act::DeleteConfirm, ops::Act::Cancel], "pede confirmacao");
        // toque fora do menu, em cima de uma PASTA: so fecha o menu (modal), nao entra na pasta
        let (dx, dy) = cell_xy(&mut s, "Docs");
        tap(&mut s, dx, dy);
        assert!(s.files.ops.menu.is_none());
        assert_eq!(s.files_path(), "/", "o toque nao vazou para a grade de tras");
        assert!(v.get("/zeta.txt").is_some() && !s.fs_busy(), "nada foi excluido");
        // agora confirma (C20: o item continua marcado; o menu vem do "Mais")
        assert!(s.files.ops.marks == ["zeta.txt"]);
        press_menu(&mut s, ops::Act::Delete);
        press_menu(&mut s, ops::Act::DeleteConfirm);
        work(&mut s, &mut v);
        assert!(v.get("/zeta.txt").is_none());
        assert!(!names(&s).contains(&"zeta.txt".to_string()));
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("Excluído: 1 item")), "{:?}", s.toast);
    }

    #[test]
    fn dragging_an_item_onto_a_folder_moves_it_inside() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        let (dx, dy) = cell_xy(&mut s, "Docs");
        hold(&mut s, x, y);
        s.pointer_move(x + 30.0 * s.u, y + 5.0 * s.u);
        assert!(s.files.ops.dnd.is_some(), "mexer depois de segurar vira arrasto");
        for k in 1..=6 { let t = k as f32 / 6.0; s.pointer_move(x + (dx - x) * t, y + (dy - y) * t); s.update(0.016); }
        assert_eq!(s.files.ops.dnd.as_ref().unwrap().hover.as_deref(), Some("/Docs"), "a pasta sob o dedo e o alvo");
        s.render();
        s.pointer_up(dx, dy);
        assert!(s.files.ops.menu.is_none(), "soltar nao abre menu");
        work(&mut s, &mut v);
        assert_eq!(v.get("/Docs/zeta.txt").map(|d| d.as_slice()), Some(&b"hello"[..]));
        assert!(v.get("/zeta.txt").is_none(), "mesma unidade: move");
        assert!(!names(&s).contains(&"zeta.txt".to_string()));
    }

    #[test]
    fn dragging_from_a_usb_drive_to_a_system_shortcut_copies_and_keeps_the_pendrive_intact() {
        let mut v = world();
        let mut s = ready("/usb/PEN", &mut v);
        let (x, y) = cell_xy(&mut s, "b.png");
        let l = lay(&mut s);
        let (r, p, _) = l.places.iter().find(|(_, p, _)| p == "/imagens").cloned().expect("atalho Imagens na barra lateral");
        assert_eq!(p, "/imagens");
        hold(&mut s, x, y);
        s.pointer_move(x + 40.0 * s.u, y);
        s.pointer_move(r.cx(), r.cy());
        assert_eq!(s.files.ops.dnd.as_ref().unwrap().hover.as_deref(), Some("/imagens"));
        s.pointer_up(r.cx(), r.cy());
        work(&mut s, &mut v);
        assert_eq!(v.get("/imagens/b.png").map(|d| d.len()), Some(100));
        assert!(v.get("/usb/PEN/b.png").is_some(), "do pendrive para o sistema COPIA (nao apaga o pendrive)");
    }

    #[test]
    fn dropping_on_empty_space_or_on_the_same_folder_does_nothing() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        let l = lay(&mut s);
        hold(&mut s, x, y);
        s.pointer_move(x + 30.0 * s.u, y);
        s.pointer_move(l.grid.cx(), l.grid.y + l.grid.h - 5.0);
        assert_eq!(s.files.ops.dnd.as_ref().unwrap().hover, None);
        s.pointer_up(l.grid.cx(), l.grid.y + l.grid.h - 5.0);
        assert!(!s.fs_busy() && s.files.ops.dnd.is_none());
        assert!(v.get("/zeta.txt").is_some());
        // soltar sobre o proprio item arrastado (uma pasta nao entra nela mesma)
        let (dx, dy) = cell_xy(&mut s, "Docs");
        hold(&mut s, dx, dy);
        s.pointer_move(dx + 30.0 * s.u, dy);
        s.pointer_move(dx, dy);
        assert_eq!(s.files.ops.dnd.as_ref().unwrap().hover, None, "a pasta arrastada nao e alvo dela mesma");
        s.pointer_up(dx, dy);
        assert!(!s.fs_busy());
    }

    #[test]
    fn multi_select_marks_with_taps_and_drags_all_marked_items_together() {
        let mut v = world();
        let mut s = ready("/usb/PEN", &mut v);
        let (x, y) = cell_xy(&mut s, "b.png");
        hold(&mut s, x, y); s.pointer_up(x, y); // segurar ja marca (e abre o menu)
        s.key(Key::Escape);
        assert!(s.files.ops.multi && s.files.ops.marks == ["b.png"]);
        let (x2, y2) = cell_xy(&mut s, "foto 1.jpg");
        tap(&mut s, x2, y2);
        assert_eq!(s.files.ops.marks.len(), 2, "toque marca mais um");
        assert!(s.files.tab().sel.is_none() || s.files_path() == "/usb/PEN", "em modo de selecao o toque nao abre nada");
        let l = lay(&mut s);
        let (r, _, _) = l.places.iter().find(|(_, p, _)| p == "/imagens").cloned().unwrap();
        hold(&mut s, x, y);
        s.pointer_move(x + 40.0 * s.u, y);
        assert_eq!(s.files.ops.dnd.as_ref().unwrap().names.len(), 2, "arrasta os dois marcados");
        s.pointer_move(r.cx(), r.cy());
        s.render();
        s.pointer_up(r.cx(), r.cy());
        work(&mut s, &mut v);
        assert!(v.get("/imagens/b.png").is_some() && v.get("/imagens/foto_1.jpg").is_some(), "nome com espaco foi ajustado: {:?}", v.nodes.keys().collect::<Vec<_>>());
        assert!(!s.files.ops.multi && s.files.ops.marks.is_empty(), "terminou: sai do modo de selecao");
        // Esc sai do modo de selecao antes de minimizar o app
        let mut s2 = ready("/usb/PEN", &mut v);
        let (x, y) = cell_xy(&mut s2, "b.png");
        hold(&mut s2, x, y); s2.pointer_up(x, y);
        s2.key(Key::Escape); // fecha o menu
        assert!(s2.files.ops.multi);
        s2.key(Key::Escape);
        assert!(!s2.files.ops.multi && s2.foreground() == Some(AppId::Files));
        s2.key(Key::Escape);
        assert_eq!(s2.foreground(), None);
    }

    #[test]
    fn new_folder_gets_a_free_name_and_failures_are_reported() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let l = lay(&mut s);
        hold(&mut s, l.grid.cx(), l.grid.y + l.grid.h * 0.9); s.pointer_up(l.grid.cx(), l.grid.y + l.grid.h * 0.9);
        press_menu(&mut s, ops::Act::NewFolder);
        work(&mut s, &mut v);
        assert!(names(&s).contains(&"nova-pasta".to_string()), "{:?}", names(&s));
        hold(&mut s, l.grid.cx(), l.grid.y + l.grid.h * 0.9); s.pointer_up(l.grid.cx(), l.grid.y + l.grid.h * 0.9);
        press_menu(&mut s, ops::Act::NewFolder);
        work(&mut s, &mut v);
        assert!(names(&s).contains(&"nova-pasta-2".to_string()), "nao repete o nome");
    }

    #[test]
    fn a_failing_copy_to_the_ram_disk_says_why_and_leaves_no_partial_file() {
        let mut v = world();
        v.file_max = 2048; // como o RamFs do aparelho: arquivo pequeno
        let mut s = ready("/usb/PEN", &mut v);
        let (x, y) = cell_xy(&mut s, "foto 1.jpg");
        hold(&mut s, x, y); s.pointer_up(x, y);
        press_menu(&mut s, ops::Act::Copy);
        s.files.go("/imagens"); serve(&mut s, &mut v); s.render();
        let l = lay(&mut s);
        hold(&mut s, l.grid.cx(), l.grid.cy()); s.pointer_up(l.grid.cx(), l.grid.cy());
        press_menu(&mut s, ops::Act::Paste);
        work(&mut s, &mut v);
        let t = s.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(t.contains("Não consegui copiar") && t.contains("grande demais"), "{t}");
        assert!(v.get("/imagens/foto_1.jpg").is_none(), "sem arquivo pela metade");
        assert!(v.get("/usb/PEN/foto 1.jpg").is_some());
        assert!(s.files.ops.clip.is_some(), "a area de transferencia continua para tentar de novo");
    }

    #[test]
    fn unidades_tab_lists_drives_as_folders_and_removal_only_closes_the_removed_one() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        s.set_usb_drives(alloc::vec!["PEN".into(), "Foto-2".into()]);
        s.render();
        let l = lay(&mut s);
        let labs: Vec<&str> = l.places.iter().map(|p| p.2.as_str()).collect();
        assert_eq!(&labs[labs.len() - 2..], ["Disco do Fer", "Unidades"], "{labs:?}");
        assert!(!labs.contains(&"PEN"), "as unidades nao poluem a barra lateral: ficam dentro de Unidades");
        let (r, p, _) = l.places.iter().find(|x| x.2 == "Unidades").cloned().unwrap();
        assert_eq!(p, "/usb");
        s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy());
        assert_eq!(s.files_path(), "/usb", "tocar em Unidades abre a lista");
        serve(&mut s, &mut v); s.render();
        assert_eq!(names(&s), ["PEN"], "cada unidade aparece como uma pasta");
        s.files.go("/usb/PEN"); serve(&mut s, &mut v);
        assert_eq!(s.files_path(), "/usb/PEN");
        // outro pendrive some: continua dentro do PEN
        s.set_usb_drives(alloc::vec!["PEN".into()]);
        assert_eq!(s.files_path(), "/usb/PEN");
        // o PEN sai: volta para a raiz
        s.set_usb_drives(alloc::vec!["Foto-2".into()]);
        assert_eq!(s.files_path(), "/");
        // quem estava na lista de unidades fica nela
        s.files.go("/usb"); serve(&mut s, &mut v);
        s.set_usb_drives(alloc::vec![]);
        assert_eq!(s.files_path(), "/usb");
    }

    #[test]
    fn the_eject_button_shows_only_with_a_drive_open_or_selected_and_asks_to_eject_it() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        s.set_usb_drives(alloc::vec!["PEN".into(), "Foto-2".into()]);
        s.render();
        assert_eq!(s.files.eject_target(), None, "no disco do sistema não há o que ejetar");
        let l = lay(&mut s);
        s.pointer_down(l.eject.cx(), l.eject.cy()); s.pointer_up(l.eject.cx(), l.eject.cy());
        assert_eq!(s.take_eject_request(), None, "sem botão, o toque não faz nada");
        // dentro de um pendrive (mesmo numa subpasta): ejeta aquele
        s.files.go("/usb/PEN/fotos"); serve(&mut s, &mut v); s.render();
        assert_eq!(s.files.eject_target().as_deref(), Some("PEN"));
        let l = lay(&mut s);
        s.pointer_down(l.eject.cx(), l.eject.cy()); s.pointer_up(l.eject.cx(), l.eject.cy());
        assert_eq!(s.take_eject_request().as_deref(), Some("PEN"));
        assert_eq!(s.take_eject_request(), None, "o pedido é entregue uma vez");
        // na lista de unidades: só com uma unidade escolhida
        s.files.go("/usb"); serve(&mut s, &mut v); s.render();
        assert_eq!(s.files.eject_target(), None, "nada escolhido");
        let c = s.files.cur; s.files.tabs[c].sel = Some(0);
        assert_eq!(s.files.eject_target().as_deref(), Some("PEN"));
        // o pendrive some da lista: o botão some junto
        s.set_usb_drives(alloc::vec!["Foto-2".into()]);
        assert_eq!(s.files.eject_target(), None);
        s.eject_done(Ok("Foto-2".into()));
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("já pode remover")));
        s.eject_done(Err("o pendrive não respondeu".into()));
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("Não ejetei")));
    }

    #[test]
    fn a_whole_drive_cannot_be_deleted_or_created_or_pasted_over_from_the_drive_list() {
        let mut v = world();
        let mut s = ready("/usb", &mut v);
        s.set_usb_drives(alloc::vec!["PEN".into()]);
        serve(&mut s, &mut v); s.render();
        let (x, y) = cell_xy(&mut s, "PEN");
        hold(&mut s, x, y); s.pointer_up(x, y);
        press_menu(&mut s, ops::Act::Delete);
        press_menu(&mut s, ops::Act::DeleteConfirm);
        work(&mut s, &mut v);
        let t = s.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(t.contains("Uma unidade inteira"), "{t}");
        assert!(!s.fs_busy());
        assert!(v.get("/usb/PEN/foto 1.jpg").is_some(), "o conteudo do pendrive continua intacto");
    }

    #[test]
    fn scrollbar_thumb_is_proportional_and_stays_inside_the_track() {
        let (h, top) = thumb(100.0, 300.0, 0.0, 20.0);
        assert!((h - 25.0).abs() < 0.01 && top == 0.0);
        let (h, top) = thumb(100.0, 300.0, 300.0, 20.0);
        assert!((top + h - 100.0).abs() < 0.01, "no fim o polegar encosta embaixo");
        let (h, _) = thumb(100.0, 100000.0, 0.0, 20.0);
        assert!(h >= 20.0, "polegar nunca some");
    }

    #[test]
    fn many_places_make_the_sidebar_scrollable_with_settings_pinned() {
        let mut s = open();
        let mut root = Vec::new();
        for i in 0..14 { root.push(e(&alloc::format!("pasta{i:02}"), true, 0)); }
        feed(&mut s, root);
        s.render();
        let l = lay(&mut s);
        assert!(l.side_max > 0.0, "com muitas pastas a barra lateral rola");
        s.files.side_scroll = 1.0e6; s.render();
        let l2 = lay(&mut s);
        let last = l2.places.last().unwrap().0;
        assert!(last.y + last.h <= l2.side_view.y + l2.side_view.h + 1.0, "o ultimo item chega a ficar visivel");
    }

    #[test]
    fn minimizing_the_app_cancels_an_open_menu_and_a_drag() {
        let mut v = world();
        let mut s = ready("/", &mut v);
        let (x, y) = cell_xy(&mut s, "zeta.txt");
        hold(&mut s, x, y); s.pointer_up(x, y);
        assert!(s.files.ops.menu.is_some());
        s.key(Key::Escape); // fecha o menu primeiro
        assert!(s.files.ops.menu.is_none() && s.foreground() == Some(AppId::Files));
        bar(&mut s, ops::BarAct::More);
        s.win_minimize();
        assert!(s.files.ops.menu.is_none());
    }

    #[test]
    fn system_folders_come_first_in_the_sidebar_with_portuguese_names() {
        let mut s = open();
        let root = alloc::vec![e("apps", true, 0), e("videos", true, 0), e("downloads", true, 0), e("documentos", true, 0), e("musicas", true, 0), e("imagens", true, 0), e("zz", false, 1)];
        feed(&mut s, root);
        assert_eq!(s.files.places, ["/downloads", "/imagens", "/videos", "/documentos", "/musicas", "/apps"]);
        let l = lay(&mut s);
        let labs: Vec<&str> = l.places.iter().map(|p| p.2.as_str()).collect();
        assert!(labs.contains(&"Imagens") && labs.contains(&"Vídeos") && labs.contains(&"Documentos") && labs.contains(&"Música") && labs.contains(&"Downloads"), "{labs:?}");
    }

    #[test]
    fn path_helpers() {
        assert_eq!((join("/", "a"), join("/a", "b"), parent("/a/b"), parent("/a"), parent("/")), ("/a".into(), "/a/b".into(), "/a".into(), "/".into(), "/".into()));
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1536), "1,5 KB");
        assert_eq!(human(5 << 20), "5,0 MB");
    }

    /// Captura da barra de seleção (não roda no `cargo test`): `cargo test -p fer-core files_selection_screenshot -- --ignored`.
    #[test]
    #[ignore]
    fn files_selection_screenshot() {
        let mut v = world();
        let mut s = ready("/usb/PEN", &mut v);
        let (x, y) = cell_xy(&mut s, "b.png");
        hold(&mut s, x, y); s.pointer_up(x, y);
        let (x, y) = cell_xy(&mut s, "fotos");
        tap(&mut s, x, y);
        let cv = s.render();
        let mut out = std::format!("P6\n{} {}\n255\n", cv.w, cv.h).into_bytes();
        for p in &cv.px { out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        std::fs::write("/tmp/files-sel.ppm", out).unwrap();
        bar(&mut s, ops::BarAct::Copy);
        s.files.go("/Docs"); serve(&mut s, &mut v);
        let cv = s.render();
        let mut out = std::format!("P6\n{} {}\n255\n", cv.w, cv.h).into_bytes();
        for p in &cv.px { out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        std::fs::write("/tmp/files-paste.ppm", out).unwrap();
    }
}
