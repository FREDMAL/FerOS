//! A pilha de janelas do servidor: posição, ordem, foco, **abas nas bordas** e **empilhamento por abas**, o teste de
//! toque e a máquina de estados do ponteiro (mover pela aba, deslizar a aba ao longo da borda, trocar a borda,
//! redimensionar pela moldura, empilhar soltando a aba sobre a aba de outra janela).
//!
//! Abas nas bordas (como no BeOS, que as tinha só em cima, e no Haiku, que as deixa deslizar): cada janela tem a aba
//! numa das quatro bordas, num deslocamento ao longo dela. Toque duplo na aba gira a borda (cima → direita → baixo →
//! esquerda); arrastar a aba com Shift (ou o botão secundário) a desliza ao longo da borda; arrastar sem Shift move a
//! janela; soltá-la sobre a aba de outra janela empilha as duas (mesma moldura, abas lado a lado, uma visível).
use crate::region::{Rect, Region};
use alloc::string::String;
use alloc::vec::Vec;

pub const BORDER: i32 = 4;
pub const TAB_T: i32 = 20;
pub const CLOSE_BOX: i32 = 14;
pub const MIN_W: i32 = 80;
pub const MIN_H: i32 = 48;
pub const DOUBLE_TAP_MS: u64 = 400;
/// O dono `SERVER` é o próprio servidor (janela de informações).
pub const SERVER: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge { Top, Right, Bottom, Left }
impl Edge {
    pub const fn next(self) -> Edge { match self { Edge::Top => Edge::Right, Edge::Right => Edge::Bottom, Edge::Bottom => Edge::Left, Edge::Left => Edge::Top } }
    pub const fn vertical(self) -> bool { matches!(self, Edge::Left | Edge::Right) }
    pub const fn code(self) -> u8 { self as u8 }
    pub const fn from_code(c: u8) -> Edge { match c & 3 { 0 => Edge::Top, 1 => Edge::Right, 2 => Edge::Bottom, _ => Edge::Left } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub id: u32,
    /// Porta do cliente dono (ou [`SERVER`]).
    pub owner: i32,
    pub title: String,
    /// Área de conteúdo na tela.
    pub content: Rect,
    /// Tamanho do buffer do cliente: o conteúdo não passa disso.
    pub buf_w: i32,
    pub buf_h: i32,
    pub edge: Edge,
    /// Deslocamento da aba ao longo da borda (pixels a partir do canto).
    pub tab_off: i32,
    /// Grupo de empilhamento (o id da primeira janela do grupo; sozinha = o próprio id).
    pub stack: u32,
}

impl Window {
    pub fn tab_len(&self) -> i32 { (crate::font::width(&self.title) + 16 + CLOSE_BOX).clamp(56, 240) }
    /// Moldura (conteúdo + borda), sem a aba.
    pub fn border_rect(&self) -> Rect { self.content.inset(-BORDER) }
    fn edge_len(&self) -> i32 { let b = self.border_rect(); if self.edge.vertical() { b.h } else { b.w } }
    /// Retângulo da aba com deslocamento `off` (o do grupo, já somado às abas anteriores).
    pub fn tab_rect_at(&self, off: i32) -> Rect {
        let b = self.border_rect();
        let len = self.tab_len();
        match self.edge {
            Edge::Top => Rect::new(b.x + off, b.y - TAB_T, len, TAB_T),
            Edge::Bottom => Rect::new(b.x + off, b.bottom(), len, TAB_T),
            Edge::Left => Rect::new(b.x - TAB_T, b.y + off, TAB_T, len),
            Edge::Right => Rect::new(b.right(), b.y + off, TAB_T, len),
        }
    }
    /// Caixa de fechar dentro da aba (no fim dela).
    pub fn close_rect(tab: Rect, edge: Edge) -> Rect {
        let m = (TAB_T - CLOSE_BOX) / 2;
        if edge.vertical() { Rect::new(tab.x + m, tab.bottom() - CLOSE_BOX - m, CLOSE_BOX, CLOSE_BOX) } else { Rect::new(tab.right() - CLOSE_BOX - m, tab.y + m, CLOSE_BOX, CLOSE_BOX) }
    }
}

/// Título cortado em `MAX_TITLE` bytes sem partir um caractere.
pub fn clip_title(t: &str) -> String {
    let mut n = t.len().min(crate::proto::MAX_TITLE);
    while !t.is_char_boundary(n) { n -= 1; }
    String::from(&t[..n])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit { Content { id: u32, lx: i32, ly: i32 }, Tab { id: u32 }, Close { id: u32 }, Border { id: u32, edges: u8 }, Desktop }

pub const E_LEFT: u8 = 1;
pub const E_RIGHT: u8 = 2;
pub const E_TOP: u8 = 4;
pub const E_BOTTOM: u8 = 8;

/// Eventos que o servidor manda aos donos das janelas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// `transit`: 0 = apertou, 1 = moveu apertado, 2 = soltou.
    Mouse { id: u32, owner: i32, x: i32, y: i32, buttons: u8, transit: u8 },
    Key { id: u32, owner: i32, code: u16, pressed: bool },
    QuitRequested { id: u32, owner: i32 },
    Resized { id: u32, owner: i32, w: i32, h: i32 },
    Activated { id: u32, owner: i32, on: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    Move { id: u32, last: (i32, i32), moved: bool },
    Slide { id: u32, last: (i32, i32) },
    Resize { id: u32, edges: u8, orig: Rect, start: (i32, i32) },
    Content { id: u32 },
}

#[derive(Clone, Debug)]
pub struct Desktop {
    pub screen: Rect,
    /// Ordem de empilhamento: a última está por cima.
    pub wins: Vec<Window>,
    pub focus: Option<u32>,
    pub damage: Region,
    next: u32,
    drag: Drag,
    buttons: u8,
    last_tab_tap: (u32, u64),
}

impl Desktop {
    pub fn new(screen: Rect) -> Desktop {
        Desktop { screen, wins: Vec::new(), focus: None, damage: Region::from_rect(screen), next: 1, drag: Drag::None, buttons: 0, last_tab_tap: (0, 0) }
    }

    pub fn get(&self, id: u32) -> Option<&Window> { self.wins.iter().find(|w| w.id == id) }

    /// C3.176: a tela mudou de tamanho (o servidor passou a ser dono da tela, ou voltou à superfície): as janelas
    /// ficam dentro dela e tudo é redesenhado.
    pub fn set_screen(&mut self, screen: Rect) {
        self.screen = screen;
        let stacks: Vec<u32> = { let mut s: Vec<u32> = self.wins.iter().map(|w| w.stack).collect(); s.sort(); s.dedup(); s };
        for st in stacks {
            let Some(first) = self.members(st).first().map(|w| w.id) else { continue };
            let c = self.get(first).unwrap().content;
            let dx = if c.right() > screen.right() - BORDER { screen.right() - BORDER - c.right() } else { 0 }.max(screen.x + BORDER - c.x);
            let dy = if c.bottom() > screen.bottom() - BORDER { screen.bottom() - BORDER - c.bottom() } else { 0 }.max(screen.y + TAB_T + BORDER - c.y);
            if dx != 0 || dy != 0 { for w in self.wins.iter_mut().filter(|w| w.stack == st) { w.content = w.content.offset(dx, dy); } }
        }
        self.damage = Region::from_rect(screen);
    }
    /// Retângulos que as janelas cobrem (para o mapa da tela).
    pub fn covered_rects(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        for w in self.visible() { out.extend(self.shape(w.id).rects().iter().copied()); }
        out
    }
    /// Tira o foco das janelas (toque no fundo da GUI). Devolve o evento para o dono que perdeu o foco.
    pub fn unfocus(&mut self) -> Option<Out> {
        let id = self.focus.take()?;
        let w = self.get(id)?;
        let (owner, stack) = (w.owner, w.stack);
        self.damage_group(stack);
        Some(Out::Activated { id, owner, on: false })
    }
    fn idx(&self, id: u32) -> Option<usize> { self.wins.iter().position(|w| w.id == id) }

    /// Janelas do grupo de `stack` na ordem das abas (a de criação).
    pub fn members(&self, stack: u32) -> Vec<&Window> {
        let mut m: Vec<&Window> = self.wins.iter().filter(|w| w.stack == stack).collect();
        m.sort_by_key(|w| w.id);
        m
    }
    /// A janela visível de cada grupo (a mais alta), de baixo para cima.
    pub fn visible(&self) -> Vec<&Window> {
        let mut v: Vec<&Window> = Vec::new();
        for (i, w) in self.wins.iter().enumerate() {
            if !self.wins[i + 1..].iter().any(|o| o.stack == w.stack) { v.push(w); }
        }
        v
    }
    pub fn is_visible(&self, id: u32) -> bool { self.visible().iter().any(|w| w.id == id) }

    /// As abas de um grupo: `(id, retângulo)`, lado a lado ao longo da borda a partir do deslocamento do grupo.
    pub fn tabs(&self, stack: u32) -> Vec<(u32, Rect)> {
        let m = self.members(stack);
        let Some(first) = m.first() else { return Vec::new() };
        let mut off = first.tab_off;
        let mut out = Vec::new();
        for w in &m {
            let mut g = (*w).clone();
            g.edge = first.edge;
            g.content = first.content;
            out.push((w.id, g.tab_rect_at(off)));
            off += g.tab_len();
        }
        out
    }
    /// Forma da janela (moldura + abas do grupo): é o que ela cobre na tela.
    pub fn shape(&self, id: u32) -> Region {
        let Some(w) = self.get(id) else { return Region::new() };
        let mut g = Region::from_rect(w.border_rect());
        for (_, t) in self.tabs(w.stack) { g.add(t); }
        g
    }
    /// Parte visível de uma janela (a forma menos o que está por cima): o recorte dela.
    pub fn visible_region(&self, id: u32) -> Region {
        let mut g = self.shape(id);
        let vis = self.visible();
        let Some(pos) = vis.iter().position(|w| w.id == id) else { return Region::new() };
        for above in &vis[pos + 1..] { g.subtract_region(&self.shape(above.id)); }
        g
    }

    fn damage_win(&mut self, id: u32) { let s = self.shape(id); self.damage.add_region(&s); }
    fn damage_group(&mut self, stack: u32) {
        let ids: Vec<u32> = self.members(stack).iter().map(|w| w.id).collect();
        for id in ids { self.damage_win(id); }
    }

    /// Cria uma janela (em cascata) com conteúdo `w`x`h`. Devolve o id.
    pub fn add(&mut self, owner: i32, title: &str, w: i32, h: i32) -> u32 {
        let id = self.next;
        self.next += 1;
        let n = self.wins.len() as i32;
        let (cw, ch) = (w.clamp(MIN_W, self.screen.w - 2 * BORDER - TAB_T), h.clamp(MIN_H, self.screen.h - 2 * BORDER - TAB_T));
        let x = (self.screen.x + 40 + 36 * (n % 8)).min(self.screen.right() - cw - BORDER).max(self.screen.x + BORDER);
        let y = (self.screen.y + TAB_T + 30 + 30 * (n % 8)).min(self.screen.bottom() - ch - BORDER).max(self.screen.y + TAB_T + BORDER);
        let t = clip_title(title);
        self.wins.push(Window { id, owner, title: t, content: Rect::new(x, y, cw, ch), buf_w: w, buf_h: h, edge: Edge::Top, tab_off: 0, stack: id });
        self.damage_win(id);
        id
    }

    /// Remove a janela; no grupo dela a próxima fica visível.
    pub fn remove(&mut self, id: u32) -> bool {
        let Some(i) = self.idx(id) else { return false };
        let stack = self.wins[i].stack;
        self.damage_group(stack);
        let w = self.wins.remove(i);
        // se era a "primeira" do grupo, o grupo passa a ter o id da seguinte (mantem borda e deslocamento)
        if stack == id {
            let rest: Vec<u32> = self.members(stack).iter().map(|w| w.id).collect();
            if let Some(&new) = rest.first() {
                for x in self.wins.iter_mut().filter(|x| x.stack == stack) { x.stack = new; x.edge = w.edge; x.tab_off = w.tab_off; }
            }
        }
        if self.focus == Some(id) { self.focus = self.visible().last().map(|w| w.id); }
        true
    }
    /// Remove todas as janelas de um cliente (porta fechada, processo morto).
    pub fn remove_owner(&mut self, owner: i32) -> Vec<u32> {
        let ids: Vec<u32> = self.wins.iter().filter(|w| w.owner == owner).map(|w| w.id).collect();
        for &id in &ids { self.remove(id); }
        ids
    }

    /// Traz o grupo para cima com `id` visível e em foco. Devolve os eventos de ativação.
    pub fn activate(&mut self, id: u32) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(i) = self.idx(id) else { return out };
        let stack = self.wins[i].stack;
        let was_top = self.wins.last().map(|w| w.id) == Some(id);
        if !was_top {
            let mut group: Vec<Window> = Vec::new();
            let mut k = 0;
            while k < self.wins.len() { if self.wins[k].stack == stack { group.push(self.wins.remove(k)); } else { k += 1; } }
            group.sort_by_key(|w| (w.id == id) as u8);
            self.wins.extend(group);
            self.damage_group(stack);
        }
        if self.focus != Some(id) {
            if let Some(old) = self.focus.and_then(|f| self.get(f)) { out.push(Out::Activated { id: old.id, owner: old.owner, on: false }); let s = old.stack; self.damage_group(s); }
            self.focus = Some(id);
            let w = self.get(id).unwrap();
            out.push(Out::Activated { id, owner: w.owner, on: true });
        }
        out
    }

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        for w in self.visible().iter().rev() {
            for (tid, t) in self.tabs(w.stack) {
                if t.contains(x, y) {
                    if Window::close_rect(t, w.edge).inset(-2).contains(x, y) { return Hit::Close { id: tid }; }
                    return Hit::Tab { id: tid };
                }
            }
            let b = w.border_rect();
            if w.content.contains(x, y) { return Hit::Content { id: w.id, lx: x - w.content.x, ly: y - w.content.y }; }
            if b.contains(x, y) {
                let mut e = 0;
                if x < w.content.x { e |= E_LEFT; }
                if x >= w.content.right() { e |= E_RIGHT; }
                if y < w.content.y { e |= E_TOP; }
                if y >= w.content.bottom() { e |= E_BOTTOM; }
                return Hit::Border { id: w.id, edges: e };
            }
        }
        Hit::Desktop
    }

    /// Move o grupo inteiro (as janelas empilhadas dividem a moldura).
    pub fn move_by(&mut self, id: u32, dx: i32, dy: i32) {
        let Some(stack) = self.get(id).map(|w| w.stack) else { return };
        self.damage_group(stack);
        for w in self.wins.iter_mut().filter(|w| w.stack == stack) { w.content = w.content.offset(dx, dy); }
        // a aba nunca sai da tela por inteiro
        let t = self.tabs(stack)[0].1;
        let keep = Rect::new(self.screen.x - t.w + 24, self.screen.y, self.screen.w + t.w - 48, self.screen.h - 12);
        let (cx, cy) = (t.x.clamp(keep.x, keep.right()) - t.x, t.y.clamp(keep.y, keep.bottom()) - t.y);
        if cx != 0 || cy != 0 { for w in self.wins.iter_mut().filter(|w| w.stack == stack) { w.content = w.content.offset(cx, cy); } }
        self.damage_group(stack);
    }

    /// Troca a borda da aba do grupo (`None` = a próxima no sentido horário). A aba volta ao começo da borda.
    pub fn set_edge(&mut self, id: u32, edge: Option<Edge>) {
        let Some(stack) = self.get(id).map(|w| w.stack) else { return };
        self.damage_group(stack);
        let e = edge.unwrap_or_else(|| self.members(stack)[0].edge.next());
        for w in self.wins.iter_mut().filter(|w| w.stack == stack) { w.edge = e; w.tab_off = 0; }
        self.damage_group(stack);
    }
    /// Desliza as abas do grupo ao longo da borda (sem passar das pontas).
    pub fn slide_tab(&mut self, id: u32, delta: i32) {
        let Some(stack) = self.get(id).map(|w| w.stack) else { return };
        let m = self.members(stack);
        let total: i32 = m.iter().map(|w| w.tab_len()).sum();
        let max = (m[0].edge_len() - total).max(0);
        let off = (m[0].tab_off + delta).clamp(0, max);
        self.damage_group(stack);
        for w in self.wins.iter_mut().filter(|w| w.stack == stack) { w.tab_off = off; }
        self.damage_group(stack);
    }
    pub fn set_tab(&mut self, id: u32, edge: Edge, off: i32) {
        self.set_edge(id, Some(edge));
        self.slide_tab(id, off);
    }

    /// Empilha o grupo de `id` no grupo de `onto`: mesma moldura e borda, abas lado a lado, `id` visível.
    pub fn stack_onto(&mut self, id: u32, onto: u32) -> bool {
        let (Some(a), Some(b)) = (self.get(id).map(|w| w.stack), self.get(onto).map(|w| (w.stack, w.content, w.edge, w.tab_off))) else { return false };
        if a == b.0 { return false; }
        self.damage_group(a);
        let (target, content, edge, off) = b;
        for w in self.wins.iter_mut().filter(|w| w.stack == a) {
            w.stack = target;
            w.content = Rect::new(content.x, content.y, content.w.min(w.buf_w), content.h.min(w.buf_h));
            w.edge = edge;
            w.tab_off = off;
        }
        self.activate(id);
        self.damage_group(target);
        true
    }
    /// Tira `id` do grupo (fica sozinha, deslocada para o lado).
    pub fn unstack(&mut self, id: u32) {
        let Some(i) = self.idx(id) else { return };
        let stack = self.wins[i].stack;
        if self.members(stack).len() < 2 { return; }
        self.damage_group(stack);
        if stack == id {
            let new = self.members(stack).iter().map(|w| w.id).find(|&x| x != id).unwrap();
            for w in self.wins.iter_mut().filter(|w| w.stack == stack && w.id != id) { w.stack = new; }
        }
        let w = &mut self.wins[i];
        w.stack = id;
        w.content = w.content.offset(40, 40);
        self.damage_win(id);
    }

    fn resize(&mut self, id: u32, edges: u8, orig: Rect, dx: i32, dy: i32) -> bool {
        let Some(stack) = self.get(id).map(|w| w.stack) else { return false };
        self.damage_group(stack);
        let mut r = orig;
        if edges & E_LEFT != 0 { r.x += dx; r.w -= dx; }
        if edges & E_RIGHT != 0 { r.w += dx; }
        if edges & E_TOP != 0 { r.y += dy; r.h -= dy; }
        if edges & E_BOTTOM != 0 { r.h += dy; }
        let mut changed = false;
        for w in self.wins.iter_mut().filter(|w| w.stack == stack) {
            let (nw, nh) = (r.w.clamp(MIN_W, w.buf_w.max(MIN_W)), r.h.clamp(MIN_H, w.buf_h.max(MIN_H)));
            let nx = if edges & E_LEFT != 0 { orig.right() - nw } else { orig.x };
            let ny = if edges & E_TOP != 0 { orig.bottom() - nh } else { orig.y };
            let n = Rect::new(nx, ny, nw, nh);
            changed |= n != w.content;
            w.content = n;
        }
        self.damage_group(stack);
        changed
    }

    /// Ponteiro (coordenadas da tela do servidor). `alt`: Shift/botão secundário (desliza a aba em vez de mover).
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8, now_ms: u64, alt: bool) -> Vec<Out> {
        let mut out = Vec::new();
        let pressed = buttons & 1 != 0 || buttons & 2 != 0;
        let was = self.buttons & 3 != 0;
        let alt = alt || buttons & 2 != 0;
        self.buttons = buttons;
        if pressed && !was {
            match self.hit(x, y) {
                Hit::Tab { id } => {
                    out.extend(self.activate(id));
                    let (last_id, t) = self.last_tab_tap;
                    if last_id == id && now_ms.saturating_sub(t) <= DOUBLE_TAP_MS {
                        self.set_edge(id, None);
                        self.last_tab_tap = (0, 0);
                        self.drag = Drag::None;
                    } else {
                        self.last_tab_tap = (id, now_ms);
                        self.drag = if alt { Drag::Slide { id, last: (x, y) } } else { Drag::Move { id, last: (x, y), moved: false } };
                    }
                }
                Hit::Close { id } => { if let Some(w) = self.get(id) { out.push(Out::QuitRequested { id, owner: w.owner }); } self.drag = Drag::None; }
                Hit::Border { id, edges } => {
                    out.extend(self.activate(id));
                    let orig = self.get(id).unwrap().content;
                    self.drag = Drag::Resize { id, edges, orig, start: (x, y) };
                }
                Hit::Content { id, lx, ly } => {
                    out.extend(self.activate(id));
                    let w = self.get(id).unwrap();
                    out.push(Out::Mouse { id, owner: w.owner, x: lx, y: ly, buttons, transit: 0 });
                    self.drag = Drag::Content { id };
                }
                Hit::Desktop => self.drag = Drag::None,
            }
            return out;
        }
        match self.drag {
            Drag::Move { id, last, moved } if pressed => {
                let (dx, dy) = (x - last.0, y - last.1);
                if dx != 0 || dy != 0 {
                    // arrastar uma aba empilhada para fora do grupo a desempilha
                    if !moved && self.get(id).is_some_and(|w| self.members(w.stack).len() > 1 && self.members(w.stack)[0].id != id) { self.unstack(id); }
                    self.move_by(id, dx, dy);
                    self.drag = Drag::Move { id, last: (x, y), moved: true };
                }
            }
            Drag::Slide { id, last } if pressed => {
                let edge = self.get(id).map(|w| self.members(w.stack)[0].edge).unwrap_or(Edge::Top);
                let d = if edge.vertical() { y - last.1 } else { x - last.0 };
                if d != 0 { self.slide_tab(id, d); }
                self.drag = Drag::Slide { id, last: (x, y) };
            }
            Drag::Resize { id, edges, orig, start } if pressed => { self.resize(id, edges, orig, x - start.0, y - start.1); }
            Drag::Content { id } => {
                if let Some(w) = self.get(id) {
                    let (lx, ly) = (x - w.content.x, y - w.content.y);
                    out.push(Out::Mouse { id, owner: w.owner, x: lx, y: ly, buttons, transit: if pressed { 1 } else { 2 } });
                }
                if !pressed { self.drag = Drag::None; }
            }
            Drag::Move { id, moved, .. } if !pressed => {
                self.drag = Drag::None;
                if moved {
                    // soltou a aba sobre a aba de outro grupo: empilha
                    let my = self.get(id).map(|w| w.stack);
                    let target = self.visible().iter().rev().filter(|w| Some(w.stack) != my)
                        .find(|w| self.tabs(w.stack).iter().any(|(_, t)| t.contains(x, y))).map(|w| w.id);
                    if let Some(t) = target { self.stack_onto(id, t); }
                }
            }
            Drag::Resize { id, .. } if !pressed => {
                self.drag = Drag::None;
                let ids: Vec<(u32, i32, i32, i32)> = self.get(id).map(|w| self.members(w.stack).iter().map(|m| (m.id, m.owner, m.content.w, m.content.h)).collect()).unwrap_or_default();
                for (id, owner, w, h) in ids { out.push(Out::Resized { id, owner, w, h }); }
            }
            _ if !pressed => self.drag = Drag::None,
            _ => {}
        }
        out
    }

    pub fn key(&self, code: u16, pressed: bool) -> Option<Out> {
        let w = self.get(self.focus?)?;
        Some(Out::Key { id: w.id, owner: w.owner, code, pressed })
    }

    /// O cliente redesenhou `r` (coordenadas do conteúdo): só a parte visível vira dano.
    pub fn invalidate(&mut self, id: u32, r: Rect) {
        let Some(w) = self.get(id) else { return };
        let r = r.offset(w.content.x, w.content.y).intersect(&w.content);
        let vis = self.visible_region(id).intersect_rect(r);
        self.damage.add_region(&vis);
    }
    pub fn set_title(&mut self, id: u32, title: &str) {
        let Some(i) = self.idx(id) else { return };
        let stack = self.wins[i].stack;
        self.damage_group(stack);
        self.wins[i].title = clip_title(title);
        self.damage_group(stack);
    }
    pub fn take_damage(&mut self) -> Region { let d = self.damage.intersect_rect(self.screen); self.damage.clear(); d }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> Desktop { Desktop::new(Rect::new(0, 0, 1280, 800)) }

    #[test]
    fn tabs_live_on_any_edge_slide_and_hit() {
        let mut d = desk();
        let a = d.add(10, "Demo", 300, 200);
        let w = d.get(a).unwrap().clone();
        let t = d.tabs(w.stack)[0].1;
        assert_eq!(t.bottom(), w.content.y - BORDER, "aba em cima, encostada na moldura");
        assert_eq!(d.hit(t.x + 5, t.y + 5), Hit::Tab { id: a });
        let c = Window::close_rect(t, Edge::Top);
        assert_eq!(d.hit(c.x + 3, c.y + 3), Hit::Close { id: a });
        assert_eq!(d.hit(w.content.x + 10, w.content.y + 12), Hit::Content { id: a, lx: 10, ly: 12 });
        assert_eq!(d.hit(w.content.x - 2, w.content.y + 50), Hit::Border { id: a, edges: E_LEFT });
        for e in [Edge::Right, Edge::Bottom, Edge::Left] {
            d.set_edge(a, Some(e));
            let t = d.tabs(a)[0].1;
            let b = d.get(a).unwrap().border_rect();
            match e {
                Edge::Right => assert_eq!((t.x, t.y, t.w), (b.right(), b.y, TAB_T)),
                Edge::Bottom => assert_eq!((t.y, t.x, t.h), (b.bottom(), b.x, TAB_T)),
                _ => assert_eq!((t.right(), t.y, t.w), (b.x, b.y, TAB_T)),
            }
            assert_eq!(d.hit(t.x + 3, t.y + 10), Hit::Tab { id: a });
        }
        // desliza ao longo da borda esquerda, sem passar da ponta
        d.slide_tab(a, 50);
        assert_eq!(d.tabs(a)[0].1.y, d.get(a).unwrap().border_rect().y + 50);
        d.slide_tab(a, 10_000);
        let (t, b) = (d.tabs(a)[0].1, d.get(a).unwrap().border_rect());
        assert_eq!(t.bottom(), b.bottom(), "para no fim da borda");
    }

    #[test]
    fn pointer_moves_by_tab_double_tap_turns_edge_shift_slides() {
        let mut d = desk();
        let a = d.add(10, "Demo", 300, 200);
        let t = d.tabs(a)[0].1;
        let c0 = d.get(a).unwrap().content;
        let (x, y) = (t.x + 8, t.y + 8);
        d.pointer(x, y, 1, 1000, false);
        d.pointer(x + 100, y + 50, 1, 1010, false);
        d.pointer(x + 100, y + 50, 0, 1020, false);
        assert_eq!(d.get(a).unwrap().content, c0.offset(100, 50));
        // toque duplo na aba: vai para a direita
        let t = d.tabs(a)[0].1;
        d.pointer(t.x + 8, t.y + 8, 1, 5000, false); d.pointer(t.x + 8, t.y + 8, 0, 5050, false);
        d.pointer(t.x + 8, t.y + 8, 1, 5200, false); d.pointer(t.x + 8, t.y + 8, 0, 5250, false);
        assert_eq!(d.get(a).unwrap().edge, Edge::Right);
        // Shift + arrastar: desliza para baixo ao longo da borda direita, a janela fica parada
        let (t, c) = (d.tabs(a)[0].1, d.get(a).unwrap().content);
        d.pointer(t.x + 5, t.y + 5, 1, 9000, true);
        d.pointer(t.x + 5, t.y + 45, 1, 9010, true);
        d.pointer(t.x + 5, t.y + 45, 0, 9020, true);
        assert_eq!(d.get(a).unwrap().content, c);
        assert_eq!(d.get(a).unwrap().tab_off, 40);
    }

    #[test]
    fn dropping_a_tab_on_another_stacks_and_dragging_out_unstacks() {
        let mut d = desk();
        let a = d.add(10, "Um", 300, 200);
        let b = d.add(11, "Dois", 300, 200);
        let ta = d.tabs(a)[0].1;
        let tb = d.tabs(b)[0].1;
        d.pointer(tb.x + 8, tb.y + 8, 1, 100, false);
        d.pointer(ta.x + 10, ta.y + 8, 1, 110, false);
        d.pointer(ta.x + 10, ta.y + 8, 0, 120, false);
        let (wa, wb) = (d.get(a).unwrap().clone(), d.get(b).unwrap().clone());
        assert_eq!(wb.stack, wa.stack, "empilhadas");
        assert_eq!(wb.content, wa.content, "mesma moldura");
        assert_eq!(d.visible().len(), 1, "uma so visivel por grupo");
        assert_eq!(d.visible()[0].id, b);
        let tabs = d.tabs(wa.stack);
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[1].1.x, tabs[0].1.right(), "abas lado a lado");
        // toque na aba de "Um": ela fica visivel
        d.pointer(tabs[0].1.x + 5, tabs[0].1.y + 5, 1, 2000, false);
        d.pointer(tabs[0].1.x + 5, tabs[0].1.y + 5, 0, 2010, false);
        assert_eq!(d.visible()[0].id, a);
        // arrastar a aba de "Dois" para fora: desempilha
        let tb = d.tabs(wa.stack)[1].1;
        d.pointer(tb.x + 5, tb.y + 5, 1, 4000, false);
        d.pointer(tb.x + 300, tb.y + 300, 1, 4010, false);
        d.pointer(tb.x + 300, tb.y + 300, 0, 4020, false);
        assert_ne!(d.get(b).unwrap().stack, d.get(a).unwrap().stack);
        assert_eq!(d.visible().len(), 2);
        // fechar a janela de baixo libera so ela
        assert!(d.remove(a));
        assert_eq!(d.visible().len(), 1);
    }

    #[test]
    fn content_events_go_to_the_owner_and_clipping_follows_z_order() {
        let mut d = desk();
        let a = d.add(10, "Um", 300, 200);
        let b = d.add(11, "Dois", 300, 200);
        let (ca, cb) = (d.get(a).unwrap().content, d.get(b).unwrap().content);
        let overlap = ca.intersect(&cb);
        assert!(!overlap.is_empty());
        let va = d.visible_region(a);
        assert!(!va.contains(overlap.x + overlap.w - 1, overlap.y + overlap.h - 1), "a de baixo nao pinta sob a de cima");
        assert_eq!(d.visible_region(b), d.shape(b));
        let out = d.pointer(ca.x + 5, ca.y + 5, 1, 0, false);
        assert!(out.contains(&Out::Activated { id: a, owner: 10, on: true }));
        assert!(out.contains(&Out::Mouse { id: a, owner: 10, x: 5, y: 5, buttons: 1, transit: 0 }));
        assert_eq!(d.wins.last().unwrap().id, a, "foi para cima");
        let out = d.pointer(ca.x + 9, ca.y + 7, 0, 10, false);
        assert_eq!(out, alloc::vec![Out::Mouse { id: a, owner: 10, x: 9, y: 7, buttons: 0, transit: 2 }]);
        assert_eq!(d.key(0x1C, true), Some(Out::Key { id: a, owner: 10, code: 0x1C, pressed: true }));
        assert_eq!(d.remove_owner(10), alloc::vec![a]);
        assert_eq!(d.focus, Some(b));
    }

    #[test]
    fn resize_by_border_is_limited_by_the_client_buffer() {
        let mut d = desk();
        let a = d.add(10, "Um", 300, 200);
        let c = d.get(a).unwrap().content;
        d.pointer(c.right() + 1, c.y + 50, 1, 0, false);
        d.pointer(c.right() - 99, c.y + 50, 1, 10, false);
        let out = d.pointer(c.right() - 99, c.y + 50, 0, 20, false);
        assert_eq!(d.get(a).unwrap().content.w, 200);
        assert_eq!(out, alloc::vec![Out::Resized { id: a, owner: 10, w: 200, h: 200 }]);
        d.pointer(c.x + 200 + 1, c.y + 50, 1, 30, false);
        d.pointer(c.x + 900, c.y + 50, 1, 40, false);
        d.pointer(c.x + 900, c.y + 50, 0, 50, false);
        assert_eq!(d.get(a).unwrap().content.w, 300, "nao passa do buffer do cliente");
    }
}
