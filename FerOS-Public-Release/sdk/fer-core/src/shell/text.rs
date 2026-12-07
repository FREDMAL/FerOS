//! App **Texto** (Bloco de Notas escuro): lê arquivos `.txt` e parecidos escolhidos no Arquivos. **Só leitura.**
//!
//! O núcleo é puro: o shell PEDE o arquivo (`take_text_request`) e o laço principal da GUI entrega o conteúdo (`set_text`).
use super::*;

/// Maior arquivo lido (o resto é cortado e o app avisa).
pub const MAX_TEXT: usize = 256 * 1024;

/// Máximo de abas (bolinhas) abertas ao mesmo tempo.
pub const MAX_TABS: usize = 6;

/// Um arquivo aberto (uma aba).
pub(super) struct Doc {
    pub path: String,
    pub name: String,
    pub raw: Option<String>,
    pub err: Option<i64>,
    pub truncated: bool,
    pub bytes: usize,
    /// Linhas já quebradas para `cols` colunas (recalculadas quando a largura muda).
    pub lines: Vec<String>,
    cols: usize,
    pub scroll: f32,
    pub scroll0: f32,
    pub phys_lines: usize,
}

impl Doc {
    fn new(path: &str, name: &str) -> Doc {
        Doc { path: path.into(), name: name.into(), raw: None, err: None, truncated: false, bytes: 0, lines: Vec::new(), cols: 0, scroll: 0.0, scroll0: 0.0, phys_lines: 0 }
    }
}

pub(super) struct TextState {
    pub docs: Vec<Doc>,
    pub cur: usize,
    want: Option<String>,
}

impl TextState {
    pub fn new() -> TextState { TextState { docs: Vec::new(), cur: 0, want: None } }
    pub fn doc(&self) -> Option<&Doc> { self.docs.get(self.cur) }
    fn doc_mut(&mut self) -> Option<&mut Doc> { self.docs.get_mut(self.cur) }
}

/// Extensões que o app abre como texto.
pub fn is_text_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["txt", "md", "log", "cfg", "conf", "ini", "csv", "json", "toml", "rs", "sh", "py", "html", "xml", "yaml", "yml"].iter().any(|e| n.ends_with(&format!(".{}", e)))
}

/// Quebra `s` em linhas de no máximo `cols` caracteres (respeita `\n`; tabulação vira 4 espaços).
pub fn wrap(s: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(8);
    let mut out = Vec::new();
    for raw in s.split('\n') {
        let raw = raw.trim_end_matches('\r').replace('\t', "    ");
        if raw.is_empty() { out.push(String::new()); continue; }
        let mut cur = String::new();
        let mut n = 0;
        for ch in raw.chars() {
            if ch.is_control() { continue; }
            if n == cols { out.push(core::mem::take(&mut cur)); n = 0; }
            cur.push(ch);
            n += 1;
        }
        out.push(cur);
    }
    out
}

const BG: Color = rgb(0x1f, 0x1f, 0x1f);
const BAR: Color = rgb(0x2b, 0x2b, 0x2b);

pub(super) struct Lay { pub tab: Rect, pub menu: Rect, pub items: [Rect; 3], pub area: Rect, pub status: Rect, pub line_h: f32, pub px: f32, pub dots: Vec<Rect>, pub plus: Rect, pub close: Rect }
pub(super) fn lay(body: Rect, u: f32, n: usize) -> Lay {
    let tab = Rect::new(body.x, body.y, body.w, 46.0 * u);
    let menu = Rect::new(body.x, tab.y + tab.h, body.w, 40.0 * u);
    let items = [0, 1, 2].map(|i| Rect::new(body.x + 8.0 * u + i as f32 * 84.0 * u, menu.y + 3.0 * u, 80.0 * u, 34.0 * u));
    let status = Rect::new(body.x, body.y + body.h - 30.0 * u, body.w, 30.0 * u);
    let area = Rect::new(body.x, menu.y + menu.h, body.w, status.y - menu.y - menu.h);
    // Abas como bolinhas, à direita (igual ao navegador): [+] ● ● ○
    let dot_w = 26.0 * u;
    let dots_x = tab.x + tab.w - 12.0 * u - n as f32 * dot_w;
    let dots = (0..n).map(|i| Rect::new(dots_x + i as f32 * dot_w, tab.y, dot_w, tab.h)).collect();
    let plus = Rect::new(dots_x - 34.0 * u, tab.y, 34.0 * u, tab.h);
    let close = Rect::new(tab.x + tab.w.min(520.0 * u) - 44.0 * u, tab.y, 44.0 * u, tab.h);
    Lay { tab, menu, items, area, status, line_h: 22.0 * u, px: 15.0 * u, dots, plus, close }
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &TextState) {
    let l = lay(body, u, st.docs.len());
    cv.rrect(body, 0.0, Paint::Solid(BG), 1.0);
    // barra minimalista: nome do arquivo à esquerda, "+" e abas em bolinhas à direita (como no navegador)
    cv.rrect(l.tab, 0.0, Paint::Solid(rgb(0x20, 0x20, 0x20)), 1.0);
    let ic = Rect::new(l.tab.x + 16.0 * u, l.tab.y + 12.0 * u, 16.0 * u, 20.0 * u);
    cv.rrect(ic, 3.0 * u, Paint::Solid(rgb(0x4d, 0xb6, 0xe8)), 1.0);
    for k in 0..3 { cv.line(ic.x + 3.0 * u, ic.y + 6.0 * u + k as f32 * 5.0 * u, ic.x + ic.w - 3.0 * u, ic.y + 6.0 * u + k as f32 * 5.0 * u, 1.4 * u, rgb(0x1b, 0x4a, 0x66)); }
    let doc = st.doc();
    let title = match doc { Some(d) if !d.name.is_empty() => d.name.clone(), _ => String::from("Sem título") };
    let tw = (l.plus.x - l.tab.x - 44.0 * u - 52.0 * u).max(40.0 * u);
    let title = fonts.fit(Weight::Regular, 14.0 * u, &title, tw.min(l.close.x - ic.x - 60.0 * u).max(40.0 * u));
    cv.text(fonts, Weight::Regular, 14.0 * u, &title, ic.x + 28.0 * u, l.tab.y + 14.0 * u, Align::Left, TEXT);
    if doc.is_some() {
        let tx = ic.x + 28.0 * u + fonts.width(Weight::Regular, 14.0 * u, &title) + 14.0 * u;
        let (cx, cy, r) = (tx + 6.0 * u, l.tab.cy(), 4.5 * u);
        cv.line(cx - r, cy - r, cx + r, cy + r, 1.5 * u, DIM);
        cv.line(cx - r, cy + r, cx + r, cy - r, 1.5 * u, DIM);
    }
    if st.docs.len() < MAX_TABS {
        cv.line(l.plus.cx() - 6.0 * u, l.plus.cy(), l.plus.cx() + 6.0 * u, l.plus.cy(), 1.8 * u, TEXT);
        cv.line(l.plus.cx(), l.plus.cy() - 6.0 * u, l.plus.cx(), l.plus.cy() + 6.0 * u, 1.8 * u, TEXT);
    }
    for (i, d) in l.dots.iter().enumerate() {
        if i == st.cur { cv.circle(d.cx(), d.cy(), 7.5 * u, Paint::Solid(ACCENT), 1.0); }
        else { cv.circle(d.cx(), d.cy(), 6.0 * u, Paint::Solid(rgb(0x5c, 0x5c, 0x68)), 1.0); }
    }
    // menu
    cv.rrect(l.menu, 0.0, Paint::Solid(BAR), 1.0);
    for (r, n) in l.items.iter().zip(["Arquivo", "Editar", "Exibir"]) { cv.text(fonts, Weight::Regular, 15.0 * u, n, r.cx(), r.y + 8.0 * u, Align::Center, TEXT); }
    // texto
    cv.set_clip(None);
    cv.clip_intersect(l.area);
    let (raw, err, scroll, lines) = match doc { Some(d) => (&d.raw, d.err, d.scroll, &d.lines[..]), None => (&None, None, 0.0, &[][..]) };
    match (raw, err) {
        (_, Some(e)) => { cv.text(fonts, Weight::Regular, 16.0 * u, &format!("Não consegui ler o arquivo (erro {})", e), l.area.cx(), l.area.y + 40.0 * u, Align::Center, rgb(0xff, 0x8a, 0x7a)); }
        (None, None) if doc.is_some() => { cv.text(fonts, Weight::Regular, 16.0 * u, "Lendo…", l.area.cx(), l.area.y + 40.0 * u, Align::Center, DIM); }
        (None, None) => {
            cv.text(fonts, Weight::Light, 24.0 * u, "Nenhum arquivo aberto", l.area.cx(), l.area.y + 50.0 * u, Align::Center, TEXT);
            cv.text(fonts, Weight::Regular, 15.0 * u, "Abra um .txt pelo app Arquivos (toque duas vezes) ou use Arquivo → Abrir.", l.area.cx(), l.area.y + 92.0 * u, Align::Center, DIM);
        }
        (Some(_), None) => {
            let first = (scroll / l.line_h) as usize;
            let mut y = l.area.y + 8.0 * u - (scroll - first as f32 * l.line_h);
            for (i, ln) in lines.iter().enumerate().skip(first) {
                if y > l.area.y + l.area.h { break; }
                let _ = i;
                if !ln.is_empty() { cv.text(fonts, Weight::Mono, l.px, ln, l.area.x + 16.0 * u, y, Align::Left, rgb(0xe6, 0xe6, 0xe6)); }
                y += l.line_h;
            }
        }
    }
    cv.set_clip(None);
    cv.clip_intersect(body);
    // barra de status
    cv.rrect(l.status, 0.0, Paint::Solid(BAR), 1.0);
    let info = match doc {
        Some(d) if d.raw.is_some() => format!("{} linhas · {} bytes{} · UTF-8 · somente leitura", d.phys_lines, d.bytes, if d.truncated { " (cortado em 256 KiB)" } else { "" }),
        _ => "somente leitura".into(),
    };
    cv.text(fonts, Weight::Regular, 12.0 * u, &info, l.status.x + 14.0 * u, l.status.y + 8.0 * u, Align::Left, DIM);
    // barra de rolagem
    if raw.is_some() && lines.len() as f32 * l.line_h > l.area.h {
        let total = lines.len() as f32 * l.line_h;
        let th = (l.area.h / total * l.area.h).max(30.0 * u);
        let ty = l.area.y + (scroll / (total - l.area.h)).clamp(0.0, 1.0) * (l.area.h - th);
        cv.rrect(Rect::new(l.area.x + l.area.w - 7.0 * u, ty, 4.0 * u, th), 2.0 * u, Paint::Solid(argb(110, 255, 255, 255)), 1.0);
    }
}

impl Shell {
    pub(super) fn text_active(&self) -> bool { self.foreground() == Some(AppId::Notes) }

    /// Pede ao laço principal para ler `path` e abre a janela do app Texto. Arquivo já aberto: só troca para a aba dele.
    pub(super) fn text_open(&mut self, path: &str, name: &str, from: Rect) {
        if let Some(i) = self.text.docs.iter().position(|d| d.path == path) {
            self.text.cur = i;
        } else {
            let d = Doc::new(path, name);
            if self.text.docs.len() < MAX_TABS { self.text.docs.push(d); self.text.cur = self.text.docs.len() - 1; }
            else { let c = self.text.cur; self.text.docs[c] = d; }
            self.text.want = Some(path.into());
        }
        self.win_open(AppId::Notes, from);
        self.dirty = true;
    }
    pub fn take_text_request(&mut self) -> Option<String> { self.text.want.take() }
    /// Conteúdo pedido por `take_text_request`: `Ok((bytes, cortado))` ou `Err(errno)`.
    pub fn set_text(&mut self, path: &str, res: Result<(Vec<u8>, bool), i64>) {
        let Some(d) = self.text.docs.iter_mut().find(|d| d.path == path) else { return };
        match res {
            Ok((b, cut)) => {
                d.bytes = b.len();
                d.truncated = cut;
                d.raw = Some(String::from_utf8_lossy(&b).into_owned());
                d.err = None;
            }
            Err(e) => { d.raw = None; d.err = Some(e); }
        }
        d.cols = 0;
        self.dirty = true;
    }
    pub fn text_path(&self) -> &str { self.text.doc().map(|d| d.path.as_str()).unwrap_or("") }
    /// Quantas abas (bolinhas) o app Texto tem abertas.
    pub fn text_tabs(&self) -> usize { self.text.docs.len() }

    /// Quebra o texto para a largura atual (chamado antes de desenhar).
    pub(super) fn text_prepare(&mut self) {
        let (u, w) = (self.u, self.w as f32);
        let px = 15.0 * u;
        let cw = self.fonts.width(Weight::Mono, px, "M").max(1.0);
        let cols = (((w - 40.0 * u) / cw) as usize).max(8);
        let Some(d) = self.text.doc_mut() else { return };
        let Some(raw) = &d.raw else { return };
        if cols != d.cols || d.lines.is_empty() {
            d.lines = wrap(raw, cols);
            d.phys_lines = raw.split('\n').count();
            d.cols = cols;
        }
    }
    fn text_max_scroll(&self) -> f32 {
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = lay(body, self.u, self.text.docs.len());
        let n = self.text.doc().map(|d| d.lines.len()).unwrap_or(0);
        (n as f32 * l.line_h - l.area.h + 16.0 * self.u).max(0.0)
    }
    pub(super) fn text_down(&mut self) { if let Some(d) = self.text.doc_mut() { d.scroll0 = d.scroll; } }
    pub(super) fn text_drag(&mut self, y: f32) {
        let m = self.text_max_scroll();
        let dy = y - self.start.1;
        if let Some(d) = self.text.doc_mut() { d.scroll = (d.scroll0 - dy).clamp(0.0, m); }
        self.dirty = true;
    }
    pub(super) fn text_tap(&mut self, x: f32, y: f32) {
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = lay(body, self.u, self.text.docs.len());
        let u = self.u;
        if let Some(i) = l.dots.iter().position(|r| r.contains(x, y)) {
            self.text.cur = i;
        } else if self.text.docs.len() < MAX_TABS && l.plus.contains(x, y) {
            self.win_open(AppId::Files, Rect::new(10.0 * u, l.menu.y, 140.0 * u, 46.0 * u));
        } else if !self.text.docs.is_empty() && l.close.contains(x, y) {
            self.text.docs.remove(self.text.cur);
            if self.text.cur >= self.text.docs.len() { self.text.cur = self.text.docs.len().saturating_sub(1); }
        } else if let Some(i) = l.items.iter().position(|r| r.contains(x, y)) {
            if i == 0 { self.win_open(AppId::Files, Rect::new(10.0 * u, l.menu.y, 140.0 * u, 46.0 * u)); }
            else { self.say("Editar e Exibir: o app Texto é somente leitura".into()); }
        }
        self.dirty = true;
    }
    pub(super) fn text_key(&mut self, k: Key) -> bool {
        let m = self.text_max_scroll();
        let page = self.h as f32 * 0.6;
        let line = 22.0 * self.u;
        let Some(d) = self.text.doc_mut() else { return false };
        let s = d.scroll;
        let n = match k {
            Key::Down => s + line * 3.0,
            Key::Up => s - line * 3.0,
            Key::Char(' ') => s + page,
            _ => return false,
        };
        d.scroll = n.clamp(0.0, m);
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrap_respects_newlines_columns_and_tabs() {
        assert_eq!(wrap("ab\n\ncd", 10), ["ab", "", "cd"]);
        assert_eq!(wrap("abcdefghij", 8).len(), 2);
        assert_eq!(wrap("a\tb", 20), ["a    b"]);
        assert_eq!(wrap("x\r\ny", 20), ["x", "y"]);
    }
    #[test]
    fn text_names() {
        assert!(is_text_name("LEIAME.TXT") && is_text_name("a.log") && !is_text_name("a.png") && !is_text_name("txt"));
    }
}
