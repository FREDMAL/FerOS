//! Arquivos: **segurar** um item entra na seleção (ou, se o dedo andar, arrasta), copiar/recortar/colar, excluir, nova
//! pasta, seleção de vários itens, **arrastar e soltar** em pastas/atalhos e o executor das tarefas (`fs_work`).
//!
//! Segurar ~0,45 s "pega" o item. Se o dedo SOLTAR sem se mexer, o item fica MARCADO, cada item ganha um quadradinho de
//! seleção, aparece a barra de seleção (Selecionar tudo, Copiar, Recortar, Excluir, Mais) e (C27.5) abre o menu ali mesmo,
//! com Copiar, Recortar, Selecionar tudo e Excluir. Fechado o menu, cada toque marca ou desmarca mais um, e segurar um
//! item já marcado abre o menu de todos os marcados. Se o dedo
//! SE MEXER, o item (com os marcados) vira um "fantasma" que é solto numa pasta, num atalho, no caminho ou numa aba. Mesma
//! pasta/unidade => move; de uma unidade removível (`/usb/...`) para o sistema => copia. Segurar no ESPAÇO VAZIO e soltar
//! abre o menu da pasta; segurar no vazio e arrastar desenha um laço que marca tudo o que tocar.
use super::*;
use crate::fsjobs::{self, Job, Kind, Status, Vfs};

/// Quanto tempo segurar (parado) para "pegar" o item.
pub(in crate::shell) const LONG_PRESS: f32 = 0.45;
const MENU_W: f32 = 258.0;
const MENU_ITEM_H: f32 = 48.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act { Open, Copy, Cut, Paste, PasteInto, Delete, DeleteConfirm, Cancel, NewFolder, NewText, SelectMode, SelectAll, Refresh }

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Act::Open => "Abrir",
            Act::Copy => "Copiar",
            Act::Cut => "Recortar",
            Act::Paste => "Colar aqui",
            Act::PasteInto => "Colar dentro da pasta",
            Act::Delete => "Excluir",
            Act::DeleteConfirm => "Excluir de vez",
            Act::Cancel => "Cancelar",
            Act::NewFolder => "Nova pasta",
            Act::NewText => "Novo arquivo de texto",
            Act::SelectMode => "Selecionar vários",
            Act::SelectAll => "Selecionar tudo",
            Act::Refresh => "Atualizar",
        }
    }
}

/// Área de transferência. C27.5: um nome que começa com `/` é o caminho inteiro (vem do Vídeos, de pastas diferentes).
pub(super) struct Clip { pub dir: String, pub names: Vec<String>, pub cut: bool }
pub(super) struct Menu { pub at: (f32, f32), pub acts: Vec<Act>, pub item: Option<String> }
pub(super) struct Held { pub t0: f32, pub name: Option<String>, pub x: f32, pub y: f32, pub picked: bool }
pub(super) struct Dnd { pub names: Vec<String>, pub from: String, pub x: f32, pub y: f32, pub hover: Option<String> }
/// C20: laço de seleção: começo (`y` em coordenadas do conteúdo, para valer depois de rolar), ponto atual e o que já
/// estava marcado antes (o laço soma).
pub(super) struct Lasso { pub x0: f32, pub y0: f32, pub x: f32, pub y: f32, pub base: Vec<String> }

/// C20: botões da barra de seleção.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BarAct { Close, All, Copy, Cut, Delete, More }
impl BarAct {
    pub fn label(self, all: bool) -> &'static str {
        match self { BarAct::Close => "", BarAct::All => if all { "Desmarcar tudo" } else { "Selecionar tudo" }, BarAct::Copy => "Copiar", BarAct::Cut => "Recortar", BarAct::Delete => "Excluir", BarAct::More => "Mais" }
    }
}
pub const BAR: [BarAct; 6] = [BarAct::Close, BarAct::All, BarAct::Copy, BarAct::Cut, BarAct::Delete, BarAct::More];

#[derive(Default)]
pub(super) struct Ops {
    pub clip: Option<Clip>,
    pub menu: Option<Menu>,
    pub held: Option<Held>,
    pub dnd: Option<Dnd>,
    pub lasso: Option<Lasso>,
    pub multi: bool,
    pub marks: Vec<String>,
    pub job: Option<Job>,
    /// A tarefa em curso é um "colar" de itens recortados (limpa a área de transferência quando termina bem).
    pub job_is_cut_paste: bool,
}

/// Geometria do menu: o painel e a linha de cada ação (a mesma conta serve para desenhar e para tocar).
pub(super) fn menu_geom(u: f32, body: Rect, m: &Menu) -> (Rect, Vec<Rect>) {
    let (w, ih, pad) = (MENU_W * u, MENU_ITEM_H * u, 6.0 * u);
    let h = m.acts.len() as f32 * ih + 2.0 * pad;
    let x = m.at.0.min(body.x + body.w - w - 8.0 * u).max(body.x + 8.0 * u);
    let y = m.at.1.min(body.y + body.h - h - 8.0 * u).max(body.y + 8.0 * u);
    let rows = (0..m.acts.len()).map(|i| Rect::new(x + pad, y + pad + i as f32 * ih, w - 2.0 * pad, ih)).collect();
    (Rect::new(x, y, w, h), rows)
}

impl Shell {
    fn files_entry(&self, name: &str) -> Option<FsEntry> {
        self.files.tab().entries.as_ref().and_then(|es| es.iter().find(|e| e.name == name)).cloned()
    }

    /// Os itens que uma ação vale: todos os marcados (se o item tocado é um deles) ou só o tocado.
    fn files_targets(&self, name: &str) -> Vec<String> {
        if self.files.ops.multi && self.files.ops.marks.iter().any(|m| m == name) { self.files.ops.marks.clone() } else { alloc::vec![name.into()] }
    }

    /// Cancela menu, arrasto e toque preso (minimizar, fechar, cancelar o toque).
    pub(in crate::shell) fn files_cancel_ui(&mut self) {
        self.files.ops.menu = None;
        self.files.ops.dnd = None;
        self.files.ops.held = None;
        self.files.ops.lasso = None;
    }

    /// C20: marca ou desmarca `name` (entra no modo de seleção; sai quando não sobra nenhum marcado).
    pub(super) fn files_toggle_mark(&mut self, name: &str) {
        let o = &mut self.files.ops;
        if let Some(p) = o.marks.iter().position(|m| m == name) { o.marks.remove(p); } else { o.marks.push(name.into()); }
        o.multi = !o.marks.is_empty();
        self.dirty = true;
    }

    /// C20: todos os itens da pasta aberta.
    pub(super) fn files_all_names(&self) -> Vec<String> {
        self.files.tab().entries.as_ref().map(|es| es.iter().map(|e| e.name.clone()).collect()).unwrap_or_default()
    }

    /// C20: botão da barra de seleção.
    pub(super) fn files_bar(&mut self, a: BarAct, at: (f32, f32)) {
        let cur = self.files.tab().path.clone();
        match a {
            BarAct::Close => { self.files.ops.multi = false; self.files.ops.marks.clear(); }
            BarAct::All => {
                let all = self.files_all_names();
                if !all.is_empty() && self.files.ops.marks.len() == all.len() { self.files.ops.marks.clear(); self.files.ops.multi = false; }
                else { self.files.ops.marks = all; self.files.ops.multi = !self.files.ops.marks.is_empty(); }
            }
            BarAct::Copy | BarAct::Cut => {
                if self.files.ops.marks.is_empty() { self.say("Nada selecionado".into()); return; }
                let names = core::mem::take(&mut self.files.ops.marks);
                let k = names.len();
                let cut = a == BarAct::Cut;
                self.files.ops.clip = Some(Clip { dir: cur, names, cut });
                self.files.ops.multi = false;
                self.say(format!("{} {} — abra a pasta de destino e toque em \"Colar aqui\"", if cut { "Recortado:" } else { "Copiado:" }, if k == 1 { "1 item".into() } else { format!("{} itens", k) }));
            }
            BarAct::Delete => {
                let Some(first) = self.files.ops.marks.first().cloned() else { return };
                self.files.ops.menu = Some(Menu { at, acts: alloc::vec![Act::DeleteConfirm, Act::Cancel], item: Some(first) });
            }
            BarAct::More => {
                let first = self.files.ops.marks.first().cloned();
                self.open_menu(at.0, at.1, first);
            }
        }
        self.dirty = true;
    }

    /// C20: "Colar aqui" da faixa de baixo.
    pub(super) fn files_paste_here(&mut self) { let cur = self.files.tab().path.clone(); self.paste_into(&cur); self.dirty = true; }

    fn lasso_update(&mut self, x: f32, y: f32) {
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let l = layout(&mut self.fonts, u, body, &self.files);
        let scroll = self.files.tab().scroll;
        if self.files.ops.lasso.is_none() {
            let Some(h) = self.files.ops.held.as_ref() else { return };
            let base = self.files.ops.marks.clone();
            self.files.ops.lasso = Some(Lasso { x0: h.x, y0: h.y + scroll, x, y, base });
        }
        let Some(lz) = self.files.ops.lasso.as_mut() else { return };
        lz.x = x;
        lz.y = y;
        let r = Rect::new(lz.x0.min(x), (lz.y0 - scroll).min(y), (lz.x0 - x).abs(), (lz.y0 - scroll - y).abs());
        let mut marks = lz.base.clone();
        if let Some(es) = &self.files.tab().entries {
            for (i, e) in es.iter().enumerate() {
                let c = cell_rect(&l, i, scroll).inset(10.0 * u);
                let hit = c.x < r.x + r.w && c.x + c.w > r.x && c.y < r.y + r.h && c.y + c.h > r.y;
                if hit && !marks.contains(&e.name) { marks.push(e.name.clone()); }
            }
        }
        self.files.ops.multi = !marks.is_empty();
        self.files.ops.marks = marks;
        self.dirty = true;
    }

    // ───────────── gesto: segurar / arrastar ─────────────
    /// Toque novo dentro do app Arquivos: guarda scroll e, se caiu num item (ou no vazio da grade), começa a contar o "segurar".
    pub(in crate::shell) fn files_press(&mut self, x: f32, y: f32) {
        if self.files_remote() { self.files_pointer(x, y, true, false); return; }
        self.files.scroll0 = self.files.tab().scroll;
        self.files.side0 = self.files.side_scroll;
        self.files.ops.held = None;
        if self.files.ops.menu.is_some() { return; }
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let l = layout(&mut self.fonts, u, body, &self.files);
        if !l.grid.contains(x, y) { return; }
        let name = match self.files_hit(x, y) {
            Hit::Item(i) => self.files.tab().entries.as_ref().and_then(|es| es.get(i)).map(|e| e.name.clone()),
            _ => None,
        };
        self.files.ops.held = Some(Held { t0: self.time, name, x, y, picked: false });
    }

    /// Chamado a cada quadro: "pega" o item quando o dedo ficou parado o bastante e rola a lista se o item é arrastado até a borda.
    pub(in crate::shell) fn files_update(&mut self, dt: f32) {
        if !self.files_active() || self.files_remote() { return; }
        if let Some(h) = self.files.ops.held.as_mut() {
            if self.down && !h.picked && self.time - h.t0 >= LONG_PRESS {
                h.picked = true;
                self.dirty = true;
                self.sound(Sound::ToggleOn);
            }
        }
        if let Some((lx, ly)) = self.files.ops.lasso.as_ref().map(|l| (l.x, l.y)) {
            // o laço perto da borda rola a lista (e continua marcando)
            let u = self.u;
            let body = win::body_rect(self.w as f32, self.h as f32, u);
            let l = layout(&mut self.fonts, u, body, &self.files);
            let n = self.files.tab().entries.as_ref().map_or(0, |e| e.len());
            let edge = 56.0 * u;
            let dy = if ly < l.grid.y + edge { -1.0 } else if ly > l.grid.y + l.grid.h - edge { 1.0 } else { 0.0 };
            if dy != 0.0 {
                let m = max_scroll(&l, n);
                let c = self.files.cur;
                let s0 = self.files.tabs[c].scroll;
                self.files.tabs[c].scroll = (s0 + dy * 420.0 * u * dt).clamp(0.0, m);
                if self.files.tabs[c].scroll != s0 { self.lasso_update(lx, ly); }
            }
        }
        if let Some(d) = &self.files.ops.dnd {
            let u = self.u;
            let body = win::body_rect(self.w as f32, self.h as f32, u);
            let l = layout(&mut self.fonts, u, body, &self.files);
            let n = self.files.tab().entries.as_ref().map_or(0, |e| e.len());
            let edge = 56.0 * u;
            let dy = if d.y < l.grid.y + edge { -1.0 } else if d.y > l.grid.y + l.grid.h - edge { 1.0 } else { 0.0 };
            if dy != 0.0 && l.grid.contains(d.x, d.y) {
                let m = max_scroll(&l, n);
                let c = self.files.cur;
                let s = &mut self.files.tabs[c].scroll;
                *s = (*s + dy * 420.0 * u * dt).clamp(0.0, m);
                self.dirty = true;
            }
        }
    }

    /// O dedo andou dentro do app Arquivos. `true` = o gesto é do Arquivos (arrasto ou menu), não rolagem.
    pub(super) fn files_move(&mut self, x: f32, y: f32) -> bool {
        if self.files.ops.menu.is_some() { return true; }
        let slop = TAP_SLOP * self.u;
        if let Some(h) = self.files.ops.held.as_ref() {
            let moved = (x - h.x).abs() > slop || (y - h.y).abs() > slop;
            if h.picked {
                // C20: segurou no vazio e arrastou: laço de seleção; segurou num item: arrasta para soltar numa pasta
                if h.name.is_none() { if moved || self.files.ops.lasso.is_some() { self.lasso_update(x, y); } }
                else if moved || self.files.ops.dnd.is_some() { self.dnd_update(x, y); }
                return true;
            }
            if moved { self.files.ops.held = None; } // era rolagem, não "segurar"
        }
        false
    }

    fn dnd_update(&mut self, x: f32, y: f32) {
        if self.files.ops.dnd.is_none() {
            let Some(name) = self.files.ops.held.as_ref().and_then(|h| h.name.clone()) else { return }; // arrastar o vazio não faz nada
            let names = self.files_targets(&name);
            let from = self.files.tab().path.clone();
            self.files.ops.dnd = Some(Dnd { names, from, x, y, hover: None });
        }
        let hover = self.hover_target(x, y);
        if let Some(d) = self.files.ops.dnd.as_mut() { d.x = x; d.y = y; d.hover = hover; }
        self.dirty = true;
    }

    /// Onde soltar: pasta da grade (que não seja um dos itens arrastados), atalho da barra lateral, caminho ou aba.
    fn hover_target(&mut self, x: f32, y: f32) -> Option<String> {
        let (names, from) = { let d = self.files.ops.dnd.as_ref()?; (d.names.clone(), d.from.clone()) };
        let cur = self.files.tab().path.clone();
        let t = match self.files_hit(x, y) {
            Hit::Place(p) | Hit::Crumb(p) => Some(p),
            Hit::Tab(i) => self.files.tabs.get(i).map(|t| t.path.clone()),
            Hit::Item(i) => self.files.tab().entries.as_ref().and_then(|es| es.get(i)).filter(|e| e.dir && !names.contains(&e.name)).map(|e| join(&cur, &e.name)),
            _ => None,
        };
        t.filter(|p| *p != from)
    }

    /// Soltou o arrasto: copia (outra unidade) ou move (mesma unidade) os itens para o alvo.
    fn drop_dnd(&mut self, d: ops::Dnd) {
        let Some(target) = d.hover else { return };
        let srcs: Vec<String> = d.names.iter().map(|n| join(&d.from, n)).collect();
        let copy = srcs.iter().any(|s| fsjobs::volume(s) != fsjobs::volume(&target));
        self.start_job(if copy { Kind::Copy } else { Kind::Move }, srcs, &target, false);
    }

    // ───────────── soltar o dedo ─────────────
    /// O dedo levantou dentro do app Arquivos. `true` = o Arquivos tratou (menu, soltar do arrasto ou abrir menu); não é um "toque".
    pub(in crate::shell) fn files_release(&mut self, x: f32, y: f32) -> bool {
        if self.files_remote() {
            let tap = self.is_tap(x, y);
            self.files_pointer(x, y, false, tap);
            return true;
        }
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        self.files.ops.held.as_ref().map(|_| ());
        if let Some(m) = self.files.ops.menu.take() {
            self.files.ops.held = None;
            let (_, rows) = menu_geom(u, body, &m);
            if let Some(i) = rows.iter().position(|r| r.contains(x, y)) { let a = m.acts[i]; self.run_act(a, m); }
            self.dirty = true;
            return true; // modal: o toque fora do menu só fecha o menu, nunca age no que está atrás
        }
        if let Some(d) = self.files.ops.dnd.take() {
            self.files.ops.held = None;
            self.drop_dnd(d);
            self.dirty = true;
            return true;
        }
        if self.files.ops.lasso.take().is_some() {
            self.files.ops.held = None;
            self.dirty = true;
            return true;
        }
        if let Some(h) = self.files.ops.held.take() {
            if h.picked {
                // C20: segurar um item marca (e entra na seleção); segurar o vazio abre o menu da pasta
                match h.name {
                    // C27.5: e o menu abre junto (antes o item só ficava marcado). Já marcado: não desmarca, o menu vale
                    // para todos os marcados
                    Some(n) => {
                        if !self.files.ops.marks.contains(&n) { self.files_toggle_mark(&n); }
                        self.open_menu(h.x, h.y, Some(n));
                    }
                    None => self.open_menu(h.x, h.y, None),
                }
                return true;
            }
        }
        false
    }

    // ───────────── menu ─────────────
    fn open_menu(&mut self, x: f32, y: f32, item: Option<String>) {
        let has_clip = self.files.ops.clip.is_some();
        let multi = self.files.ops.multi;
        let mut acts = Vec::new();
        match &item {
            Some(n) => {
                let single = !(multi && self.files.ops.marks.len() > 1 && self.files.ops.marks.contains(n));
                if single { acts.push(Act::Open); }
                acts.push(Act::Copy);
                acts.push(Act::Cut);
                if has_clip { acts.push(Act::Paste); }
                if has_clip && single && self.files_entry(n).is_some_and(|e| e.dir) { acts.push(Act::PasteInto); }
                // C27.5: já em seleção, falta só "todos"
                if !multi { acts.push(Act::SelectMode); }
                if !multi || self.files.ops.marks.len() < self.files_all_names().len() { acts.push(Act::SelectAll); }
                acts.push(Act::Delete);
            }
            None => {
                if has_clip { acts.push(Act::Paste); }
                acts.push(Act::NewFolder);
                acts.push(Act::NewText);
                acts.push(Act::SelectAll);
                acts.push(Act::Refresh);
            }
        }
        self.files.ops.menu = Some(Menu { at: (x, y), acts, item });
        self.dirty = true;
    }

    /// "⋯" da barra de ferramentas: o mesmo menu do espaço vazio, ancorado no botão.
    pub(super) fn files_more_menu(&mut self, x: f32, y: f32) { self.open_menu(x, y, None); }

    fn run_act(&mut self, act: Act, m: Menu) {
        let cur = self.files.tab().path.clone();
        let item = m.item.clone();
        match act {
            Act::Cancel => {}
            Act::Open => {
                if let Some(i) = item.as_ref().and_then(|n| self.files.tab().entries.as_ref().and_then(|es| es.iter().position(|e| e.name == *n))) {
                    let c = self.files.cur;
                    self.files.tabs[c].sel = Some(i);
                    self.files_open_sel();
                }
            }
            Act::Copy | Act::Cut => {
                let Some(n) = item else { return };
                let names = self.files_targets(&n);
                let k = names.len();
                self.files.ops.clip = Some(Clip { dir: cur, names, cut: act == Act::Cut });
                self.say(format!("{} {}", if act == Act::Cut { "Recortado:" } else { "Copiado:" }, if k == 1 { "1 item".into() } else { format!("{} itens", k) }));
            }
            Act::Paste => self.paste_into(&cur),
            Act::PasteInto => { if let Some(n) = item { let p = join(&cur, &n); self.paste_into(&p); } }
            Act::Delete => {
                // pede confirmação: o menu vira "Excluir de vez / Cancelar" no mesmo lugar
                self.files.ops.menu = Some(Menu { at: m.at, acts: alloc::vec![Act::DeleteConfirm, Act::Cancel], item });
            }
            Act::DeleteConfirm => {
                let Some(n) = item else { return };
                let srcs = self.files_targets(&n).iter().map(|x| join(&cur, x)).collect();
                self.start_job(Kind::Delete, srcs, &cur, false);
            }
            Act::NewFolder => {
                let name = self.unused_name("nova-pasta", "");
                let p = join(&cur, &name);
                self.start_job(Kind::NewDir, alloc::vec![p], &cur, false);
            }
            Act::NewText => self.files_new_text_file(),
            Act::SelectMode => {
                self.files.ops.multi = true;
                self.files.ops.marks = item.into_iter().collect();
            }
            Act::SelectAll => {
                self.files.ops.marks = self.files_all_names();
                self.files.ops.multi = !self.files.ops.marks.is_empty();
            }
            Act::Refresh => { let c = self.files.cur; self.files.load(c); }
        }
        self.dirty = true;
    }

    /// `base`, `base-2`, `base-3`… (com `ext`) que ainda não existe na pasta aberta.
    fn unused_name(&self, base: &str, ext: &str) -> String {
        let has = |n: &str| self.files.tab().entries.as_ref().is_some_and(|es| es.iter().any(|e| fold(&e.name) == fold(n)));
        let mut name = format!("{}{}", base, ext);
        let mut k = 2;
        while has(&name) { name = format!("{}-{}{}", base, k, ext); k += 1; }
        name
    }

    fn paste_into(&mut self, dest: &str) {
        let Some(c) = &self.files.ops.clip else { self.say("A área de transferência está vazia".into()); return };
        let (srcs, cut): (Vec<String>, bool) = (c.names.iter().map(|n| if n.starts_with('/') { n.clone() } else { join(&c.dir, n) }).collect(), c.cut);
        self.start_job(if cut { Kind::Move } else { Kind::Copy }, srcs, dest, cut);
    }

    /// C27.5: "Copiar" do app Vídeos: os caminhos entram na área de transferência do Arquivos ("Colar aqui").
    pub(in crate::shell) fn files_clip_paths(&mut self, paths: Vec<String>) {
        let paths: Vec<String> = paths.into_iter().filter(|p| crate::filesproto::path_ok(p)).collect();
        if paths.is_empty() { return; }
        self.files.ops.clip = Some(Clip { dir: String::from("/"), names: paths, cut: false });
        self.dirty = true;
    }
    /// O que está na área de transferência (nomes, recortado?).
    #[cfg(test)]
    pub(in crate::shell) fn files_clip_names(&self) -> Option<(Vec<String>, bool)> { self.files.ops.clip.as_ref().map(|c| (c.names.clone(), c.cut)) }
    /// C27.5: "Excluir" do app Vídeos (já confirmado lá): a mesma tarefa do Arquivos. `false` = outra ainda está em curso.
    pub(in crate::shell) fn files_delete_paths(&mut self, paths: Vec<String>) -> bool {
        let paths: Vec<String> = paths.into_iter().filter(|p| crate::filesproto::path_ok(p)).collect();
        if paths.is_empty() || self.files.ops.job.is_some() { return false; }
        self.start_job(Kind::Delete, paths, "/", false);
        self.files.ops.job.is_some()
    }

    fn start_job(&mut self, kind: Kind, srcs: Vec<String>, dest: &str, cut_paste: bool) {
        // "/usb" e "/usb/<unidade>" são as próprias unidades: não se apaga, não se cria nada nelas e nada é colado na lista de unidades
        let is_drive = |p: &str| p == "/usb" || p.strip_prefix("/usb/").is_some_and(|r| !r.contains('/'));
        if matches!(kind, Kind::Delete | Kind::NewDir) && srcs.iter().any(|s| is_drive(s)) {
            self.say("Uma unidade inteira não pode ser excluída nem criada aqui; abra a unidade primeiro".into());
            return;
        }
        if matches!(kind, Kind::Copy | Kind::Move) && dest == "/usb" {
            self.say("Solte dentro de uma unidade, não na lista de unidades".into());
            return;
        }
        if self.files.ops.job.is_some() { self.say("Espere terminar a operação atual".into()); return; }
        self.files.ops.job = Some(Job::new(kind, srcs, dest));
        self.files.ops.job_is_cut_paste = cut_paste;
        self.dirty = true;
    }

    // ───────────── executor ─────────────
    /// Há uma operação de arquivos em andamento (o laço principal não deve dormir).
    pub fn fs_busy(&self) -> bool { self.files.ops.job.is_some() }

    /// Avança a operação em andamento em uma fatia (~`budget` bytes). O laço principal chama a cada volta enquanto `fs_busy()`.
    pub fn fs_work<V: Vfs>(&mut self, v: &mut V, budget: usize) {
        let Some(job) = self.files.ops.job.as_mut() else { return };
        let st = job.step(v, budget);
        self.dirty = true;
        if st == Status::Running { return; }
        let job = self.files.ops.job.take().unwrap();
        let ok = st == Status::Done;
        let msg = job.summary();
        if ok && self.files.ops.job_is_cut_paste { self.files.ops.clip = None; }
        self.files.ops.job_is_cut_paste = false;
        self.files.ops.multi = false;
        self.files.ops.marks.clear();
        self.say(msg);
        // a origem e o destino mudaram: relê todas as abas (sem perder a rolagem)
        for i in 0..self.files.tabs.len() { self.files.refresh(i); }
        self.vids_files_changed(); // C27.5
    }
}

// ───────────── desenho ─────────────
const MENU_BG: Color = rgb(0x2c, 0x2c, 0x32);
const DANGER: Color = rgb(0xff, 0x6b, 0x6b);

fn icon_of(e: &FsEntry) -> Icon { if e.dir { Icon::Folder } else { Icon::for_file(&e.name) } }

/// C27.5: o quadradinho de seleção (Arquivos e Vídeos), com o meio em `(x, y)`.
pub(in crate::shell) fn checkbox(cv: &mut Canvas, x: f32, y: f32, u: f32, on: bool, color: Color) {
    let k = 11.0 * u;
    let r = Rect::new(x - k, y - k, 2.0 * k, 2.0 * k);
    cv.rrect(r, 5.0 * u, Paint::Solid(if on { color } else { argb(190, 0x1c, 0x1c, 0x22) }), 1.0);
    cv.rrect_stroke(r, 5.0 * u, 1.8 * u, if on { WHITE } else { rgb(0xd2, 0xd2, 0xdc) });
    if on { cv.polyline(&[(x - 5.2 * u, y + 0.2 * u), (x - 1.4 * u, y + 4.2 * u), (x + 5.8 * u, y - 4.2 * u)], 2.4 * u, WHITE); }
}

/// Marcas de seleção, destinos do arrasto, fantasma, menu e a barra de progresso. Desenhado por cima de tudo.
pub(super) fn draw_overlay(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &FilesState, l: &Lay) {
    let t = st.tab();
    let o = &st.ops;
    let hover = o.dnd.as_ref().and_then(|d| d.hover.as_deref());
    // itens: marcados, "pegado" (segurando) e destino do arrasto
    if let Some(es) = &t.entries {
        let saved = cv.get_clip();
        cv.clip_intersect(l.grid);
        for (i, e) in es.iter().enumerate() {
            let r = cell_rect(l, i, t.scroll);
            if r.y + r.h < l.grid.y || r.y > l.grid.y + l.grid.h { continue; }
            let marked = o.marks.iter().any(|m| *m == e.name);
            let held = o.held.as_ref().is_some_and(|h| h.picked && h.name.as_deref() == Some(e.name.as_str()));
            let drop_here = e.dir && hover == Some(join(&t.path, &e.name).as_str());
            let dragged = o.dnd.as_ref().is_some_and(|d| d.names.contains(&e.name));
            if marked { cv.rrect(r.inset(3.0 * u), 6.0 * u, Paint::Solid(ACCENT), 0.22); }
            if held || marked { cv.rrect_stroke(r.inset(3.0 * u), 6.0 * u, 2.0 * u, ACCENT); }
            if drop_here {
                cv.rrect(r.inset(3.0 * u), 6.0 * u, Paint::Solid(ACCENT), 0.38);
                cv.rrect_stroke(r.inset(3.0 * u), 6.0 * u, 3.0 * u, ACCENT);
            }
            if dragged { cv.rrect(r.inset(3.0 * u), 6.0 * u, Paint::Solid(BG), 0.55); } // o original fica esmaecido
            if o.multi {
                checkbox(cv, r.x + 20.0 * u, r.y + 20.0 * u, u, marked, ACCENT);
            }
        }
        cv.set_clip_raw(saved);
    }
    // C20: laço de seleção
    if let Some(lz) = &o.lasso {
        let y0 = lz.y0 - t.scroll;
        let r = Rect::new(lz.x0.min(lz.x), y0.min(lz.y), (lz.x0 - lz.x).abs(), (y0 - lz.y).abs());
        let saved = cv.get_clip();
        cv.clip_intersect(l.grid);
        cv.rrect(r, 4.0 * u, Paint::Solid(ACCENT), 0.16);
        cv.rrect_stroke(r, 4.0 * u, 1.5 * u, ACCENT);
        cv.set_clip_raw(saved);
    }
    // C20: barra de seleção (no lugar da barra de ferramentas)
    if o.multi {
        let all = t.entries.as_ref().is_some_and(|es| !es.is_empty() && o.marks.len() == es.len());
        let row = l.bar_row;
        cv.rrect(row, 10.0 * u, Paint::Solid(rgb(0x2a, 0x2c, 0x36)), 1.0);
        for (r, a) in &l.bar {
            match a {
                BarAct::Close => {
                    let (cx, cy, k) = (r.cx(), r.cy(), 7.0 * u);
                    cv.line(cx - k, cy - k, cx + k, cy + k, 2.0 * u, TEXT);
                    cv.line(cx + k, cy - k, cx - k, cy + k, 2.0 * u, TEXT);
                }
                _ => {
                    let danger = *a == BarAct::Delete;
                    cv.rrect(*r, 8.0 * u, Paint::Solid(if danger { rgb(0x4a, 0x2a, 0x30) } else { rgb(0x38, 0x3b, 0x48) }), 1.0);
                    cv.text(fonts, Weight::Semi, 15.0 * u, a.label(all), r.cx(), r.cy() - 9.0 * u, Align::Center, if danger { DANGER } else { TEXT });
                }
            }
        }
        let s = format!("{} selecionado{}", o.marks.len(), if o.marks.len() == 1 { "" } else { "s" });
        let x = l.bar.first().map_or(row.x, |b| b.0.x + b.0.w + 8.0 * u);
        let maxw = l.bar.get(1).map_or(row.w, |b| b.0.x - x - 8.0 * u);
        let s = fit(fonts, Weight::Semi, 17.0 * u, &s, maxw.max(40.0 * u));
        cv.text(fonts, Weight::Semi, 17.0 * u, &s, x, row.cy() - 10.0 * u, Align::Left, TEXT);
    }
    // destinos fora da grade: atalhos, caminho, abas
    if let Some(h) = hover {
        for (r, p, _) in &l.places { if p == h { cv.rrect(r.inset(4.0 * u), 8.0 * u, Paint::Solid(ACCENT), 0.35); cv.rrect_stroke(r.inset(4.0 * u), 8.0 * u, 2.5 * u, ACCENT); } }
        for (r, p, _) in &l.crumbs { if p == h { cv.rrect(*r, 6.0 * u, Paint::Solid(ACCENT), 0.35); } }
        for (i, (r, _)) in l.tabs.iter().enumerate() { if st.tabs.get(i).is_some_and(|tb| tb.path == h) { cv.rrect(*r, 6.0 * u, Paint::Solid(ACCENT), 0.35); } }
    }
    // barra de status: progresso da operação ou aviso da área de transferência/seleção
    let strip = Rect::new(l.sw, l.status_y - 2.0 * u, body.w - l.sw, body.y + body.h - (l.status_y - 2.0 * u));
    if let Some(j) = &o.job {
        cv.rrect(strip, 0.0, Paint::Solid(BG), 1.0);
        let verbo = match j.kind { Kind::Copy => "Copiando", Kind::Move => "Movendo", Kind::Delete => "Excluindo", Kind::NewDir => "Criando" };
        let pct = j.percent();
        let s = format!("{}… {}%   ({} de {})", verbo, pct, j.files_done.min(j.files_total), j.files_total);
        cv.text(fonts, Weight::Regular, 15.0 * u, &s, l.sw + 16.0 * u, l.status_y + 6.0 * u, Align::Left, TEXT);
        let bar = Rect::new(l.sw + 16.0 * u, l.status_y + 28.0 * u, (body.w - l.sw - 140.0 * u).max(40.0 * u), 4.0 * u);
        cv.rrect(bar, 2.0 * u, Paint::Solid(rgb(0x3a, 0x3a, 0x42)), 1.0);
        cv.rrect(Rect::new(bar.x, bar.y, (bar.w * pct as f32 / 100.0).max(4.0 * u), bar.h), 2.0 * u, Paint::Solid(ACCENT), 1.0);
    } else if o.multi || o.clip.is_some() {
        cv.rrect(strip, 0.0, Paint::Solid(BG), 1.0);
        let mut s = String::new();
        if o.multi { s.push_str(&format!("{} selecionado(s)", o.marks.len())); }
        if let Some(c) = &o.clip { if !s.is_empty() { s.push_str("   ·   "); } s.push_str(&format!("{} {}", c.names.len(), if c.cut { "para mover (Colar aqui)" } else { "para copiar (Colar aqui)" })); }
        let s = fit(fonts, Weight::Regular, 15.0 * u, &s, body.w - l.sw - 120.0 * u);
        cv.text(fonts, Weight::Regular, 15.0 * u, &s, l.sw + 16.0 * u, l.status_y + 6.0 * u, Align::Left, TEXT);
    }
    // C20: botão "Colar aqui" (sem precisar do menu), na linha das ferramentas
    if let Some(r) = l.paste {
        cv.rrect(r, r.h / 2.0, Paint::Solid(ACCENT), 1.0);
        let cut = o.clip.as_ref().is_some_and(|c| c.cut);
        cv.text(fonts, Weight::Semi, 15.0 * u, if cut { "Mover para cá" } else { "Colar aqui" }, r.cx(), r.cy() - 9.0 * u, Align::Center, WHITE);
    }
    // fantasma do arrasto
    if let Some(d) = &o.dnd {
        let first = t.entries.as_ref().and_then(|es| es.iter().find(|e| d.names.first() == Some(&e.name)));
        let (ic, label) = first.map_or((Icon::File, String::new()), |e| (icon_of(e), e.name.clone()));
        let gx = Rect::new(d.x - 52.0 * u, d.y - 62.0 * u, 104.0 * u, 108.0 * u);
        cv.shadow(gx, 12.0 * u, 14.0 * u, 4.0 * u, argb(150, 0, 0, 0));
        cv.rrect(gx, 12.0 * u, Paint::Solid(SELC), 0.94);
        cv.rrect_stroke(gx, 12.0 * u, 1.6 * u, ACCENT);
        fileicons::draw(cv, ic, gx.cx(), gx.y + 38.0 * u, 52.0 * u, 1.4, ic.color());
        let txt = fit(fonts, Weight::Regular, 13.0 * u, &label, gx.w - 12.0 * u);
        cv.text(fonts, Weight::Regular, 13.0 * u, &txt, gx.cx(), gx.y + 78.0 * u, Align::Center, TEXT);
        if d.names.len() > 1 {
            cv.circle(gx.x + gx.w - 6.0 * u, gx.y + 6.0 * u, 14.0 * u, Paint::Solid(ACCENT), 1.0);
            cv.text(fonts, Weight::Semi, 14.0 * u, &format!("{}", d.names.len()), gx.x + gx.w - 6.0 * u, gx.y - 3.0 * u, Align::Center, WHITE);
        }
        if let Some(h) = &d.hover {
            let copy = d.names.iter().any(|n| fsjobs::volume(&join(&d.from, n)) != fsjobs::volume(h));
            let s = format!("{} para {}", if copy { "Copiar" } else { "Mover" }, label_of(h));
            let s = fit(fonts, Weight::Semi, 15.0 * u, &s, 320.0 * u);
            let w = fonts.width(Weight::Semi, 15.0 * u, &s) + 28.0 * u;
            let pill = Rect::new((d.x - w * 0.5).clamp(8.0 * u, body.w - w - 8.0 * u), gx.y - 44.0 * u, w, 34.0 * u);
            cv.rrect(pill, 17.0 * u, Paint::Solid(ACCENT), 0.96);
            cv.text(fonts, Weight::Semi, 15.0 * u, &s, pill.cx(), pill.y + 7.0 * u, Align::Center, WHITE);
        }
    }
    // menu (modal)
    if let Some(m) = &o.menu {
        let (panel, rows) = menu_geom(u, body, m);
        cv.rrect(Rect::new(0.0, body.y, body.w, body.h), 0.0, Paint::Solid(rgb(0, 0, 0)), 0.30);
        cv.shadow(panel, 16.0 * u, 22.0 * u, 6.0 * u, argb(190, 0, 0, 0));
        cv.rrect(panel, 16.0 * u, Paint::Solid(MENU_BG), 1.0);
        cv.rrect_stroke(panel, 16.0 * u, 1.0 * u, rgb(0x46, 0x46, 0x50));
        for (r, a) in rows.iter().zip(&m.acts) {
            let danger = matches!(a, Act::Delete | Act::DeleteConfirm);
            cv.text(fonts, Weight::Regular, 18.0 * u, a.label(), r.x + 16.0 * u, r.cy() - 11.0 * u, Align::Left, if danger { DANGER } else { TEXT });
        }
    }
}

/// Nome amigável de um caminho para os rótulos.
pub(super) fn label_of(path: &str) -> String { super::label(path).into() }
