//! Cascata (C3.193): para cada elemento, junta as regras que casam (folha do navegador, da página e `style=`),
//! ordena por importância, origem, especificidade e ordem, herda o que é herdado e calcula o estilo final.
//! Variáveis (`--x` / `var(--x, padrão)`) são resolvidas aqui.
//!
//! C3.195: `::before`/`::after` com `content` viram caixas (pedidos em [`Styled::pseudos`], postos na árvore por
//! [`insert_pseudos`]); imagens de fundo (`background-image: url()`, `background-size`/`-position`/`-repeat`);
//! `clear`; e a família da fonte escolhe entre as fontes do Fer (FerUi, Ferlibri, FerCon).
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use super::css::{self, parse_color, parse_len, ElemInfo, Len, MatchCtx, Rgba, Sheet, Viewport};
use super::dom::{Dom, Node, NodeKind, MAX_NODES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display { None, Block, Inline, InlineBlock, Flex, InlineFlex, Grid, InlineGrid, ListItem, Table, TableRow, TableCell, Contents }
impl Display {
    pub fn is_inline_level(self) -> bool { matches!(self, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid) }
    pub fn is_flex(self) -> bool { matches!(self, Display::Flex | Display::InlineFlex) }
    pub fn is_grid(self) -> bool { matches!(self, Display::Grid | Display::InlineGrid) }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position { Static, Relative, Absolute, Fixed, Sticky }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Float { None, Left, Right }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign { Left, Center, Right }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhiteSpace { Normal, NoWrap, Pre, PreWrap, PreLine }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListStyle { Disc, Circle, Square, Decimal, None }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify { Start, Center, End, Between, Around, Evenly }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignItems { Stretch, Start, Center, End, Baseline }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight { Normal, Factor(f32), Px(f32) }
/// `background-size` como escrito (os comprimentos viram px no layout).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BgSizeSpec { Auto, Cover, Contain, Len(Option<Len>, Option<Len>) }
/// Família da fonte: as três do Fer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// FerUi: interface e sites (o padrão).
    Ui,
    /// Ferlibri: documentos (Calibri, Arial, Helvetica, Verdana, serifadas...).
    Doc,
    /// FerCon: monoespaçada (código, terminal).
    Mono,
}
/// Um pedaço do `content` de um pseudo-elemento.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentPart { Text(String), Url(String) }
/// Caixa `::before`/`::after` a criar dentro de `host`.
#[derive(Clone, Debug)]
pub struct PseudoBox { pub host: usize, pub after: bool, pub style: Style, pub parts: Vec<ContentPart> }

#[derive(Clone, Debug)]
pub struct Style {
    pub display: Display,
    pub position: Position,
    pub float: Float,
    pub width: Option<Len>, pub height: Option<Len>,
    pub min_w: Option<Len>, pub max_w: Option<Len>, pub min_h: Option<Len>, pub max_h: Option<Len>,
    /// `None` = `auto`.
    pub margin: [Option<Len>; 4],
    pub padding: [Len; 4],
    pub border_w: [f32; 4],
    pub border_c: [Rgba; 4],
    pub radius: Len,
    /// top, right, bottom, left (`None` = auto).
    pub inset: [Option<Len>; 4],
    pub border_box: bool,
    pub color: Rgba,
    pub bg: Rgba,
    /// Gradiente de fundo (topo, base); `linear-gradient` vira um gradiente vertical das duas pontas.
    pub grad: Option<(Rgba, Rgba)>,
    pub font_size: f32,
    pub weight: u16,
    pub italic: bool,
    pub mono: bool,
    /// Ferlibri (família de documento); `mono` vence.
    pub doc: bool,
    pub line_height: LineHeight,
    pub align: TextAlign,
    pub underline: bool,
    pub strike: bool,
    /// 0 nada, 1 maiúsculas, 2 minúsculas, 3 primeira letra.
    pub transform: u8,
    pub white_space: WhiteSpace,
    pub visible: bool,
    pub opacity: f32,
    pub clip: bool,
    pub list: ListStyle,
    pub flex_dir_col: bool, pub flex_reverse: bool, pub flex_wrap: bool,
    pub justify: Justify, pub align_items: AlignItems, pub align_self: Option<AlignItems>,
    pub gap_row: Len, pub gap_col: Len,
    pub grow: f32, pub shrink: f32, pub basis: Option<Len>, pub order: i32,
    /// Colunas do grid: larguras (`Len`) ou frações (`fr` como `pct` negativo... ver `GridTrack`).
    pub grid_cols: Rc<Vec<GridTrack>>,
    pub grid_span: u16,
    pub vertical_middle: bool,
    pub vars: Option<Rc<Vars>>,
    /// 0 nada, 1 esquerda, 2 direita, 3 os dois.
    pub clear: u8,
    /// Imagem de fundo (`url()` como escrito) e como ela se ajeita na caixa.
    pub bg_img: Option<Rc<str>>,
    pub bg_repeat: (bool, bool),
    pub bg_pos: [Len; 2],
    pub bg_size: BgSizeSpec,
}

/// Variáveis CSS herdadas: cada elemento que define alguma guarda só as dele e aponta para as do pai (sem copiar as
/// centenas de variáveis de um `:root` a cada elemento).
#[derive(Debug)]
pub struct Vars { parent: Option<Rc<Vars>>, own: Vec<(String, String)> }
impl Vars {
    pub fn get(&self, k: &str) -> Option<&str> {
        let mut cur = Some(self);
        while let Some(v) = cur {
            if let Some((_, x)) = v.own.iter().rev().find(|(n, _)| n == k) { return Some(x); }
            cur = v.parent.as_deref();
        }
        None
    }
}
fn var_get<'v>(vars: &'v Option<Rc<Vars>>, k: &str) -> Option<&'v str> { vars.as_deref().and_then(|v| v.get(k)) }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridTrack { Fixed(Len), Fr(f32), Auto }

impl Style {
    pub fn initial() -> Style {
        Style {
            display: Display::Inline, position: Position::Static, float: Float::None,
            width: None, height: None, min_w: None, max_w: None, min_h: None, max_h: None,
            margin: [Some(Len::px(0.0)); 4], padding: [Len::px(0.0); 4], border_w: [0.0; 4], border_c: [0xff00_0000; 4], radius: Len::px(0.0),
            inset: [None; 4], border_box: false, color: 0xff00_0000, bg: 0, grad: None,
            font_size: 16.0, weight: 400, italic: false, mono: false, line_height: LineHeight::Normal, align: TextAlign::Left,
            underline: false, strike: false, transform: 0, white_space: WhiteSpace::Normal, visible: true, opacity: 1.0, clip: false,
            list: ListStyle::Disc, flex_dir_col: false, flex_reverse: false, flex_wrap: false, justify: Justify::Start,
            align_items: AlignItems::Stretch, align_self: None, gap_row: Len::px(0.0), gap_col: Len::px(0.0),
            grow: 0.0, shrink: 1.0, basis: None, order: 0, grid_cols: Rc::new(Vec::new()), grid_span: 1, vertical_middle: false,
            vars: None, clear: 0, doc: false,
            bg_img: None, bg_repeat: (true, true), bg_pos: [Len::px(0.0); 2], bg_size: BgSizeSpec::Auto,
        }
    }
    /// Começa do pai: só as propriedades herdadas passam.
    pub(crate) fn inherit_from(p: &Style) -> Style {
        let mut s = Style::initial();
        s.color = p.color; s.font_size = p.font_size; s.weight = p.weight; s.italic = p.italic; s.mono = p.mono; s.doc = p.doc;
        s.line_height = p.line_height; s.align = p.align; s.transform = p.transform; s.white_space = p.white_space;
        s.visible = p.visible; s.list = p.list; s.vars = p.vars.clone();
        s
    }
    pub fn line_px(&self) -> f32 {
        match self.line_height { LineHeight::Normal => self.font_size * 1.25, LineHeight::Factor(f) => self.font_size * f, LineHeight::Px(p) => p }
    }
    pub fn is_out_of_flow(&self) -> bool { matches!(self.position, Position::Absolute | Position::Fixed) }
    pub fn family(&self) -> Family { if self.mono { Family::Mono } else if self.doc { Family::Doc } else { Family::Ui } }
}

/// Folha do navegador: o que um navegador faz sem CSS nenhum da página.
pub const UA_CSS: &str = r#"
html, address, blockquote, body, center, dd, details, dialog, dir, div, dl, dt, fieldset, figcaption, figure, footer, form, h1, h2, h3, h4, h5, h6,
header, hgroup, hr, legend, main, menu, nav, ol, p, pre, section, summary, ul, article, aside, search { display: block }
head, script, style, title, meta, link, template, noscript, datalist, area, param, base, [hidden], input[type=hidden], dialog:not([open]) { display: none }
body { margin: 8px; line-height: 1.25 }
p, dl, figure, blockquote, ul, ol, menu { margin-top: 1em; margin-bottom: 1em }
blockquote, figure { margin-left: 40px; margin-right: 40px }
h1 { font-size: 2em; margin: .67em 0; font-weight: bold }
h2 { font-size: 1.5em; margin: .83em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold }
h4 { margin: 1.33em 0; font-weight: bold }
h5 { font-size: .83em; margin: 1.67em 0; font-weight: bold }
h6 { font-size: .67em; margin: 2.33em 0; font-weight: bold }
ul, ol, menu, dir { padding-left: 40px }
ol { list-style-type: decimal }
ul ul, ol ul { list-style-type: circle }
li { display: list-item }
dd { margin-left: 40px }
b, strong, th { font-weight: bold }
i, em, cite, var, dfn, address { font-style: italic }
u, ins { text-decoration: underline }
s, strike, del { text-decoration: line-through }
small { font-size: .83em }
big { font-size: 1.17em }
sub, sup { font-size: .75em }
code, kbd, samp, pre, tt { font-family: monospace }
pre { white-space: pre; margin: 1em 0 }
center { text-align: center }
a:link { color: #0000ee; text-decoration: underline }
mark { background-color: yellow; color: black }
hr { border: 1px inset #c0c0c0; margin: .5em auto }
table { display: table; border-collapse: separate }
tr { display: table-row }
td, th { display: table-cell; padding: 1px }
th { text-align: center }
caption { display: block; text-align: center }
thead, tbody, tfoot { display: block }
img, video, canvas, iframe, embed, object, svg { display: inline-block }
input, button, select, textarea { display: inline-block; font-size: 13.33px; }
button, input[type=submit], input[type=button], input[type=reset] { padding: 2px 8px; border: 1px solid #767676; background-color: #efefef; border-radius: 3px }
input, textarea, select { padding: 2px 4px; border: 1px solid #767676; background-color: white }
textarea { white-space: pre-wrap }
fieldset { border: 2px groove #c0c0c0; padding: .35em .75em .625em; margin: 0 2px }
summary { display: block }
"#;

/// Origem da declaração na cascata.
const UA: u8 = 0;
const AUTHOR: u8 = 1;
const INLINE: u8 = 2;

pub struct Styled {
    pub styles: Vec<Option<Style>>,
    /// `::before`/`::after` com `content`, na ordem do documento (ainda fora da árvore: ver [`insert_pseudos`]).
    pub pseudos: Vec<PseudoBox>,
}

/// Elementos que não têm `::before`/`::after` (substituídos e vazios), como nos navegadores.
fn no_pseudo(tag: &str) -> bool {
    matches!(tag, "img" | "input" | "select" | "textarea" | "br" | "hr" | "video" | "iframe" | "canvas" | "svg" | "embed" | "object" | "audio" | "wbr" | "meter" | "progress")
}

/// Põe as caixas `::before` (primeiro filho) e `::after` (último filho) na árvore, com o texto do `content` como filho
/// e `url()` como uma imagem. Os nós novos ganham estilo na mesma posição de `styles`.
pub fn insert_pseudos(dom: &mut Dom, st: &mut Styled) {
    let reqs = core::mem::take(&mut st.pseudos);
    st.styles.resize(dom.nodes.len(), None);
    for p in reqs {
        if dom.nodes.len() + 1 + p.parts.len() >= MAX_NODES { break; }
        let id = dom.nodes.len();
        let tag = if p.after { "::after" } else { "::before" };
        dom.nodes.push(Node { kind: NodeKind::Element { tag: String::from(tag), attrs: Vec::new() }, parent: p.host, children: Vec::new() });
        st.styles.push(Some(p.style.clone()));
        for part in &p.parts {
            let cid = dom.nodes.len();
            match part {
                ContentPart::Text(t) => {
                    if t.is_empty() { continue; }
                    dom.nodes.push(Node { kind: NodeKind::Text(t.clone()), parent: id, children: Vec::new() });
                    st.styles.push(None);
                }
                ContentPart::Url(u) => {
                    dom.nodes.push(Node { kind: NodeKind::Element { tag: String::from("img"), attrs: alloc::vec![(String::from("src"), u.clone())] }, parent: id, children: Vec::new() });
                    st.styles.push(Some(Style { display: Display::InlineBlock, ..Style::inherit_from(&p.style) }));
                }
            }
            dom.nodes[id].children.push(cid);
        }
        if p.after { dom.nodes[p.host].children.push(id); } else { dom.nodes[p.host].children.insert(0, id); }
    }
}

/// `content:` -> pedaços (`None` = sem caixa: `none`, `normal` ou nada).
fn parse_content(v: &str, dom: &Dom, n: usize) -> Option<Vec<ContentPart>> {
    let v = v.trim();
    let lv = v.to_ascii_lowercase();
    if lv.is_empty() || lv == "none" || lv == "normal" { return None; }
    let mut out = Vec::new();
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() { i += 1; continue; }
        if c == b'/' { break; } // `content: "x" / "texto alternativo"`
        if c == b'"' || c == b'\'' {
            let mut j = i + 1;
            while j < b.len() && b[j] != c { if b[j] == b'\\' { j += 1; } j += 1; }
            out.push(ContentPart::Text(css_string(&v[i + 1..j.min(b.len())])));
            i = j + 1;
            continue;
        }
        // palavra ou função
        let mut j = i;
        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'(' { j += 1; }
        let name = v[i..j].to_ascii_lowercase();
        let mut arg = "";
        if j < b.len() && b[j] == b'(' {
            let mut d = 0;
            let mut k = j;
            while k < b.len() { if b[k] == b'(' { d += 1; } else if b[k] == b')' { d -= 1; if d == 0 { break; } } k += 1; }
            arg = &v[j + 1..k.min(b.len())];
            j = (k + 1).min(b.len());
        }
        match name.as_str() {
            "url" => { let u = arg.trim().trim_matches(|c| c == '"' || c == '\''); if !u.is_empty() { out.push(ContentPart::Url(String::from(u))); } }
            "attr" => { let k = arg.trim().split_whitespace().next().unwrap_or("").to_ascii_lowercase(); out.push(ContentPart::Text(String::from(dom.attr(n, &k).unwrap_or("")))); }
            "open-quote" => out.push(ContentPart::Text(String::from("\u{201c}"))),
            "close-quote" => out.push(ContentPart::Text(String::from("\u{201d}"))),
            _ => {} // counter(), counters(), no-open-quote, gradientes...
        }
        i = j.max(i + 1);
    }
    Some(out)
}

/// Texto de uma string CSS: `\201C` (hexa, até 6 dígitos, um espaço opcional depois), `\"`, e sem os caracteres de uso
/// privado (os ícones das fontes de ícones, que as fontes do Fer não têm: viram nada em vez de um quadrado).
fn css_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' { out.push(c); continue; }
        let mut hex = String::new();
        while hex.len() < 6 { match it.peek() { Some(h) if h.is_ascii_hexdigit() => { hex.push(*h); it.next(); } _ => break } }
        if hex.is_empty() {
            match it.next() { Some('\n') | None => {} Some(x) => out.push(x) }
            continue;
        }
        if it.peek().is_some_and(|w| w.is_whitespace()) { it.next(); }
        if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) { if ch != '\0' { out.push(ch); } }
    }
    out.chars().filter(|&c| !matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF)).collect()
}

/// Calcula o estilo de todos os elementos. `None` = sem caixa (`display: none` ou dentro de um).
pub fn compute(dom: &Dom, ua: &Sheet, author: &Sheet, vp: Viewport) -> Styled {
    let info: Vec<ElemInfo> = (0..dom.nodes.len()).map(|n| ElemInfo {
        id: dom.attr(n, "id").map(String::from),
        classes: dom.attr(n, "class").map(|c| c.split_whitespace().map(String::from).collect()).unwrap_or_default(),
    }).collect();
    let ctx = MatchCtx { dom, info: &info };
    let mut styles: Vec<Option<Style>> = alloc::vec![None; dom.nodes.len()];
    let root_style = Style { display: Display::Block, ..Style::initial() };
    // ordem do documento: o pai sempre antes do filho
    let mut stack: Vec<(usize, bool)> = alloc::vec![(0, true)];
    let mut cand = Vec::new();
    let mut matched: Vec<(u8, bool, u32, u32, u8, u32, u32)> = Vec::new(); // (importante, origem, espec, ordem, folha, bloco, indice)
    // as mesmas tuplas para `::before` e `::after`
    let mut pmatched: [Vec<(u8, bool, u32, u32, u8, u32, u32)>; 2] = [Vec::new(), Vec::new()];
    let mut pseudos: Vec<PseudoBox> = Vec::new();
    while let Some((n, parent_visible)) = stack.pop() {
        if !parent_visible { continue; }
        let NodeKind::Element { tag, attrs } = &dom.nodes[n].kind else {
            if n == 0 { for &c in dom.nodes[0].children.iter().rev() { stack.push((c, true)); } }
            continue;
        };
        let p = dom.nodes[n].parent;
        let parent = if p == n || p == 0 { &root_style } else { match styles[p].as_ref() { Some(s) => s, None => continue } };
        let mut st = Style::inherit_from(parent);
        // regras que casam
        matched.clear();
        pmatched[0].clear();
        pmatched[1].clear();
        for (si, sheet) in [(UA, ua), (AUTHOR, author)] {
            sheet.candidates(tag, info[n].id.as_deref(), &info[n].classes, attrs, &info[p].classes, &mut cand);
            for &r in &cand {
                let rule = &sheet.rules[r as usize];
                if ctx.matches(&rule.sel, n) {
                    let list = match rule.sel.pe { 0 => &mut matched, pe => &mut pmatched[(pe - 1).min(1) as usize] };
                    for (di, d) in sheet.blocks[rule.block as usize].iter().enumerate() {
                        list.push((d.important as u8, false, rule.spec, rule.order, si, rule.block, di as u32));
                    }
                }
            }
        }
        let inline = dom.attr(n, "style").map(css::parse_decls).unwrap_or_default();
        for (di, d) in inline.iter().enumerate() { matched.push((d.important as u8, true, u32::MAX, 0, INLINE, 0, di as u32)); }
        matched.sort_by_key(|m| (m.0, m.4.min(1) + m.1 as u8, m.2, m.3, m.6));
        presentational(dom, n, &mut st, vp);
        let decl = |m: &(u8, bool, u32, u32, u8, u32, u32)| -> &css::Decl {
            match m.4 { UA => &ua.blocks[m.5 as usize][m.6 as usize], AUTHOR => &author.blocks[m.5 as usize][m.6 as usize], _ => &inline[m.6 as usize] }
        };
        // variáveis primeiro (os valores normais as enxergam já resolvidas)
        if matched.iter().any(|m| decl(m).name.starts_with("--")) {
            let mut node = Vars { parent: st.vars.clone(), own: Vec::new() };
            for m in &matched {
                let d = decl(m);
                if d.name.starts_with("--") {
                    let v = if d.value.contains("var(") { let tmp = Some(Rc::new(Vars { parent: node.parent.clone(), own: node.own.clone() })); substitute(&d.value, &tmp, 0) } else { d.value.clone() };
                    node.own.push((d.name.clone(), v));
                }
            }
            st.vars = Some(Rc::new(node));
        }
        for m in &matched {
            let d = decl(m);
            if d.name.starts_with("--") { continue; }
            let v = if d.value.contains("var(") { substitute(&d.value, &st.vars, 0) } else { d.value.clone() };
            apply(&mut st, parent, &d.name, v.trim(), vp);
        }
        fixup(&mut st, tag);
        let visible = st.display != Display::None;
        // `::before` / `::after`: só quando alguma regra dá `content` (o `*::before { box-sizing }` de quase todo site
        // não custa nada)
        if visible && !no_pseudo(tag) {
            for k in 0..2 {
                if pmatched[k].is_empty() || !pmatched[k].iter().any(|m| decl(m).name == "content") { continue; }
                pmatched[k].sort_by_key(|m| (m.0, m.4.min(1) + m.1 as u8, m.2, m.3, m.6));
                let mut ps = Style::inherit_from(&st);
                let mut content: Option<String> = None;
                for m in &pmatched[k] {
                    let d = decl(m);
                    if d.name.starts_with("--") { continue; }
                    let v = if d.value.contains("var(") { substitute(&d.value, &st.vars, 0) } else { d.value.clone() };
                    if d.name == "content" { content = Some(v); } else { apply(&mut ps, &st, &d.name, v.trim(), vp); }
                }
                fixup(&mut ps, "::before");
                if ps.display == Display::None { continue; }
                if let Some(parts) = content.as_deref().and_then(|c| parse_content(c, dom, n)) {
                    if pseudos.len() < 20_000 { pseudos.push(PseudoBox { host: n, after: k == 1, style: ps, parts }); }
                }
            }
        }
        styles[n] = if visible { Some(st) } else { None };
        for &c in dom.nodes[n].children.iter().rev() { stack.push((c, visible)); }
    }
    Styled { styles, pseudos }
}

/// Atributos antigos de HTML que valem como CSS (com prioridade mais baixa que qualquer regra).
fn presentational(dom: &Dom, n: usize, st: &mut Style, _vp: Viewport) {
    let px = |k: &str| dom.attr(n, k).and_then(|v| { let v = v.trim(); if let Some(p) = v.strip_suffix('%') { p.parse::<f32>().ok().map(|x| Len { pct: x, ..Default::default() }) } else { v.trim_end_matches("px").parse::<f32>().ok().map(Len::px) } });
    let tag = dom.tag(n);
    if matches!(tag, "img" | "table" | "td" | "th" | "video" | "canvas" | "iframe" | "embed" | "object" | "col" | "svg") {
        if let Some(w) = px("width") { st.width = Some(w); }
        if let Some(h) = px("height") { st.height = Some(h); }
    }
    if let Some(c) = dom.attr(n, "bgcolor").and_then(parse_color) { st.bg = c; }
    if tag == "font" { if let Some(c) = dom.attr(n, "color").and_then(parse_color) { st.color = c; } }
    if let Some(a) = dom.attr(n, "align") {
        match a.to_ascii_lowercase().as_str() { "center" | "middle" => st.align = TextAlign::Center, "right" => st.align = TextAlign::Right, "left" => st.align = TextAlign::Left, _ => {} }
    }
    if tag == "table" { if let Some(b) = dom.attr(n, "border").and_then(|v| v.parse::<f32>().ok()) { if b > 0.0 { st.border_w = [b; 4]; st.border_c = [0xff80_8080; 4]; } } }
}

/// `var(--x, padrão)` -> valor (até 8 níveis de variável dentro de variável).
fn substitute(v: &str, vars: &Option<Rc<Vars>>, depth: u32) -> String {
    if depth > 8 || !v.contains("var(") { return String::from(v); }
    let mut out = String::new();
    let mut rest = v;
    while let Some(p) = rest.find("var(") {
        out.push_str(&rest[..p]);
        let after = &rest[p + 4..];
        let b = after.as_bytes();
        let (mut d, mut e) = (1, 0);
        while e < b.len() { if b[e] == b'(' { d += 1; } else if b[e] == b')' { d -= 1; if d == 0 { break; } } e += 1; }
        let inner = &after[..e.min(after.len())];
        let (name, fallback) = match css::split_top(inner, b',').as_slice() { [n] => (n.trim(), None), [n, ..] => (n.trim(), Some(inner[n.len() + 1..].trim())), _ => ("", None) };
        let val = var_get(vars, name).or(fallback).unwrap_or("");
        out.push_str(&substitute(val, vars, depth + 1));
        rest = if e < after.len() { &after[e + 1..] } else { "" };
    }
    out.push_str(rest);
    out
}

fn len_or_auto(v: &str) -> Option<Option<Len>> {
    let l = v.to_ascii_lowercase();
    if l == "auto" || l == "none" || l == "fit-content" || l == "max-content" || l == "min-content" || l == "initial" { return Some(None); }
    parse_len(v).map(Some)
}

fn sides<T: Copy>(vals: &[T]) -> Option<[T; 4]> {
    Some(match vals.len() { 1 => [vals[0]; 4], 2 => [vals[0], vals[1], vals[0], vals[1]], 3 => [vals[0], vals[1], vals[2], vals[1]], 4 => [vals[0], vals[1], vals[2], vals[3]], _ => return None })
}

fn border_width(v: &str) -> Option<f32> {
    match v { "thin" => Some(1.0), "medium" => Some(3.0), "thick" => Some(5.0), _ => parse_len(v).map(|l| l.px + l.em * 16.0 + l.rem * 16.0) }
}

/// `border: 1px solid #ccc` -> (largura, cor, estilo nenhum?)
fn border_parts(v: &str, current: Rgba) -> (Option<f32>, Option<Rgba>, bool) {
    let (mut w, mut c, mut none) = (None, None, false);
    for t in css::split_top(v, b' ') {
        let t = t.trim();
        if t.is_empty() { continue; }
        let tl = t.to_ascii_lowercase();
        match tl.as_str() {
            "none" | "hidden" => none = true,
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {}
            "currentcolor" => c = Some(current),
            _ => { if let Some(x) = border_width(&tl) { w = Some(x); } else if let Some(col) = parse_color(t) { c = Some(col); } }
        }
    }
    (w, c, none)
}

fn gradient(v: &str) -> Option<(Rgba, Rgba)> {
    let l = v.to_ascii_lowercase();
    let p = l.find("gradient(")?;
    let inner = &l[p + 9..l.rfind(')')?];
    let cols: Vec<Rgba> = css::split_top(inner, b',').into_iter().filter_map(|part| {
        let part = part.trim();
        css::split_top(part, b' ').into_iter().find_map(|t| parse_color(t.trim()))
    }).collect();
    match cols.as_slice() { [] => None, [a] => Some((*a, *a)), [a, .., b] => Some((*a, *b)) }
}

fn apply(st: &mut Style, parent: &Style, name: &str, v: &str, vp: Viewport) {
    let vl = v.to_ascii_lowercase();
    if vl == "inherit" {
        match name {
            "color" => st.color = parent.color, "font-size" => st.font_size = parent.font_size, "font-weight" => st.weight = parent.weight,
            "line-height" => st.line_height = parent.line_height, "text-align" => st.align = parent.align, "background-color" => st.bg = parent.bg,
            "display" => st.display = parent.display, "width" => st.width = parent.width, "height" => st.height = parent.height,
            _ => {}
        }
        return;
    }
    if vl == "initial" || vl == "unset" || vl == "revert" || vl == "revert-layer" {
        let ini = Style::initial();
        match name { "color" => st.color = parent.color, "background-color" | "background" => { st.bg = 0; st.grad = None; } "display" => st.display = ini.display, "width" => st.width = None, "height" => st.height = None, _ => {} }
        return;
    }
    let font = st.font_size;
    let px_of = |l: Len, base: f32| l.resolve(base, font, vp);
    match name {
        "display" => {
            let t = vl.split_whitespace().collect::<Vec<_>>();
            st.display = match t.as_slice() {
                ["none"] => Display::None, ["block"] | ["block", "flow"] | ["flow-root"] | ["block", "flow-root"] => Display::Block,
                ["inline"] | ["inline", "flow"] | ["ruby"] => Display::Inline, ["inline-block"] | ["inline", "flow-root"] => Display::InlineBlock,
                ["flex"] | ["block", "flex"] | ["-webkit-box"] | ["-webkit-flex"] | ["-ms-flexbox"] => Display::Flex,
                ["inline-flex"] | ["inline", "flex"] | ["-webkit-inline-box"] => Display::InlineFlex,
                ["grid"] | ["block", "grid"] => Display::Grid, ["inline-grid"] => Display::InlineGrid,
                ["list-item"] => Display::ListItem, ["table"] | ["inline-table"] => Display::Table, ["table-row"] => Display::TableRow,
                ["table-cell"] => Display::TableCell, ["contents"] => Display::Contents,
                ["table-row-group"] | ["table-header-group"] | ["table-footer-group"] | ["table-caption"] => Display::Block,
                ["table-column"] | ["table-column-group"] => Display::None,
                _ => st.display,
            };
        }
        "position" => st.position = match vl.as_str() { "relative" => Position::Relative, "absolute" => Position::Absolute, "fixed" => Position::Fixed, "sticky" | "-webkit-sticky" => Position::Sticky, "static" => Position::Static, _ => st.position },
        "float" => st.float = match vl.as_str() { "left" | "inline-start" => Float::Left, "right" | "inline-end" => Float::Right, "none" => Float::None, _ => st.float },
        "width" => if let Some(x) = len_or_auto(v) { st.width = x; },
        "height" => if let Some(x) = len_or_auto(v) { st.height = x; },
        "min-width" => if let Some(x) = len_or_auto(v) { st.min_w = x; },
        "max-width" => if let Some(x) = len_or_auto(v) { st.max_w = x; },
        "min-height" => if let Some(x) = len_or_auto(v) { st.min_h = x; },
        "max-height" => if let Some(x) = len_or_auto(v) { st.max_h = x; },
        "inline-size" => if let Some(x) = len_or_auto(v) { st.width = x; },
        "block-size" => if let Some(x) = len_or_auto(v) { st.height = x; },
        "max-inline-size" => if let Some(x) = len_or_auto(v) { st.max_w = x; },
        "margin" => {
            let vals: Option<Vec<Option<Len>>> = css::split_top(v, b' ').into_iter().filter(|t| !t.trim().is_empty()).map(|t| len_or_auto(t.trim())).collect();
            if let Some(s) = vals.and_then(|x| sides(&x)) { st.margin = s; }
        }
        "margin-top" | "margin-block-start" => if let Some(x) = len_or_auto(v) { st.margin[0] = x; },
        "margin-right" | "margin-inline-end" => if let Some(x) = len_or_auto(v) { st.margin[1] = x; },
        "margin-bottom" | "margin-block-end" => if let Some(x) = len_or_auto(v) { st.margin[2] = x; },
        "margin-left" | "margin-inline-start" => if let Some(x) = len_or_auto(v) { st.margin[3] = x; },
        "margin-inline" => { let t: Vec<Option<Len>> = css::split_top(v, b' ').into_iter().filter_map(|t| len_or_auto(t.trim())).collect(); if let Some(&a) = t.first() { st.margin[3] = a; st.margin[1] = *t.get(1).unwrap_or(&a); } }
        "margin-block" => { let t: Vec<Option<Len>> = css::split_top(v, b' ').into_iter().filter_map(|t| len_or_auto(t.trim())).collect(); if let Some(&a) = t.first() { st.margin[0] = a; st.margin[2] = *t.get(1).unwrap_or(&a); } }
        "padding" => {
            let vals: Option<Vec<Len>> = css::split_top(v, b' ').into_iter().filter(|t| !t.trim().is_empty()).map(|t| parse_len(t.trim())).collect();
            if let Some(s) = vals.and_then(|x| sides(&x)) { st.padding = s; }
        }
        "padding-top" | "padding-block-start" => if let Some(x) = parse_len(v) { st.padding[0] = x; },
        "padding-right" | "padding-inline-end" => if let Some(x) = parse_len(v) { st.padding[1] = x; },
        "padding-bottom" | "padding-block-end" => if let Some(x) = parse_len(v) { st.padding[2] = x; },
        "padding-left" | "padding-inline-start" => if let Some(x) = parse_len(v) { st.padding[3] = x; },
        "padding-inline" => { let t: Vec<Len> = css::split_top(v, b' ').into_iter().filter_map(|t| parse_len(t.trim())).collect(); if let Some(&a) = t.first() { st.padding[3] = a; st.padding[1] = *t.get(1).unwrap_or(&a); } }
        "padding-block" => { let t: Vec<Len> = css::split_top(v, b' ').into_iter().filter_map(|t| parse_len(t.trim())).collect(); if let Some(&a) = t.first() { st.padding[0] = a; st.padding[2] = *t.get(1).unwrap_or(&a); } }
        "border" => { let (w, c, none) = border_parts(v, st.color); let w = if none { 0.0 } else { w.unwrap_or(3.0) }; st.border_w = [w; 4]; st.border_c = [c.unwrap_or(st.color); 4]; }
        "border-top" | "border-right" | "border-bottom" | "border-left" | "border-block-start" | "border-inline-end" | "border-block-end" | "border-inline-start" => {
            let i = match name { "border-top" | "border-block-start" => 0, "border-right" | "border-inline-end" => 1, "border-bottom" | "border-block-end" => 2, _ => 3 };
            let (w, c, none) = border_parts(v, st.color);
            st.border_w[i] = if none { 0.0 } else { w.unwrap_or(3.0) };
            st.border_c[i] = c.unwrap_or(st.color);
        }
        "border-width" => { let t: Vec<f32> = v.split_whitespace().filter_map(border_width).collect(); if let Some(s) = sides(&t) { st.border_w = s; } }
        "border-top-width" => if let Some(x) = border_width(&vl) { st.border_w[0] = x; },
        "border-right-width" => if let Some(x) = border_width(&vl) { st.border_w[1] = x; },
        "border-bottom-width" => if let Some(x) = border_width(&vl) { st.border_w[2] = x; },
        "border-left-width" => if let Some(x) = border_width(&vl) { st.border_w[3] = x; },
        "border-color" => { let t: Vec<Rgba> = css::split_top(v, b' ').into_iter().filter_map(|t| parse_color(t.trim())).collect(); if let Some(s) = sides(&t) { st.border_c = s; } }
        "border-top-color" => if let Some(c) = parse_color(v) { st.border_c[0] = c; },
        "border-right-color" => if let Some(c) = parse_color(v) { st.border_c[1] = c; },
        "border-bottom-color" => if let Some(c) = parse_color(v) { st.border_c[2] = c; },
        "border-left-color" => if let Some(c) = parse_color(v) { st.border_c[3] = c; },
        "border-style" => { if vl.split_whitespace().all(|t| t == "none" || t == "hidden") { st.border_w = [0.0; 4]; } }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            if vl == "none" || vl == "hidden" { let i = match name { "border-top-style" => 0, "border-right-style" => 1, "border-bottom-style" => 2, _ => 3 }; st.border_w[i] = 0.0; }
        }
        "border-radius" => { if let Some(l) = v.split(['/', ' ']).find(|t| !t.is_empty()).and_then(parse_len) { st.radius = l; } }
        "border-top-left-radius" | "border-top-right-radius" => { if st.radius == Len::px(0.0) { if let Some(l) = v.split_whitespace().next().and_then(parse_len) { st.radius = l; } } }
        "box-sizing" => st.border_box = vl == "border-box",
        "top" | "inset-block-start" => if let Some(x) = len_or_auto(v) { st.inset[0] = x; },
        "right" | "inset-inline-end" => if let Some(x) = len_or_auto(v) { st.inset[1] = x; },
        "bottom" | "inset-block-end" => if let Some(x) = len_or_auto(v) { st.inset[2] = x; },
        "left" | "inset-inline-start" => if let Some(x) = len_or_auto(v) { st.inset[3] = x; },
        "inset" => { let t: Option<Vec<Option<Len>>> = v.split_whitespace().map(len_or_auto).collect(); if let Some(s) = t.and_then(|x| sides(&x)) { st.inset = s; } }
        "color" => { if vl == "currentcolor" { st.color = parent.color; } else if let Some(c) = parse_color(v) { st.color = c; } }
        "background-color" => { if vl == "currentcolor" { st.bg = st.color; } else if let Some(c) = parse_color(v) { st.bg = c; } }
        "background" | "background-image" => {
            let short = name == "background";
            if short { st.bg_repeat = (true, true); st.bg_pos = [Len::px(0.0); 2]; st.bg_size = BgSizeSpec::Auto; }
            if vl == "none" { if short { st.bg = 0; } st.grad = None; st.bg_img = None; return; }
            // a primeira camada com imagem fica por cima; um gradiente nas outras fica embaixo dela
            st.bg_img = first_url(v).map(Rc::from);
            st.grad = gradient(v);
            if short {
                // a cor é o último pedaço que é cor (fora de url()/gradiente); o resto: repetição, posição / tamanho
                let last_layer = css::split_top(v, b',').last().copied().unwrap_or(v);
                let mut col = None;
                let (mut pos, mut size): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
                let mut after_slash = false;
                let flat = last_layer.replace('/', " / ");
                for t in css::split_top(&flat, b' ') {
                    let t = t.trim();
                    if t.is_empty() { continue; }
                    let tl = t.to_ascii_lowercase();
                    if t == "/" { after_slash = true; continue; }
                    if tl.starts_with("url(") || tl.contains("gradient(") || tl.starts_with("image-set(") { continue; }
                    if let Some(r) = repeat_of(&tl) { st.bg_repeat = r; continue; }
                    if matches!(tl.as_str(), "fixed" | "scroll" | "local" | "border-box" | "padding-box" | "content-box" | "text") { continue; }
                    if let Some(c) = parse_color(t) { col = Some(c); continue; }
                    if after_slash { size.push(t); } else { pos.push(t); }
                }
                st.bg = if st.grad.is_some() && st.bg_img.is_none() { 0 } else { col.unwrap_or(0) };
                if !pos.is_empty() { st.bg_pos = bg_position(&pos); }
                if !size.is_empty() { st.bg_size = bg_size(&size); }
            }
        }
        "background-repeat" => { if let Some(r) = repeat_of(vl.split(',').next().unwrap_or("").trim()) { st.bg_repeat = r; } }
        "background-position" => { let first = css::split_top(v, b',').first().copied().unwrap_or(v); let t: Vec<&str> = first.split_whitespace().collect(); if !t.is_empty() { st.bg_pos = bg_position(&t); } }
        "background-position-x" => { if let Some(l) = pos_len(vl.trim()) { st.bg_pos[0] = l; } }
        "background-position-y" => { if let Some(l) = pos_len(vl.trim()) { st.bg_pos[1] = l; } }
        "background-size" => { let first = css::split_top(v, b',').first().copied().unwrap_or(v); let t: Vec<&str> = first.split_whitespace().collect(); if !t.is_empty() { st.bg_size = bg_size(&t); } }
        "clear" => st.clear = match vl.as_str() { "left" | "inline-start" => 1, "right" | "inline-end" => 2, "both" => 3, _ => 0 },
        "font-size" => {
            st.font_size = match vl.as_str() {
                "xx-small" => 9.0, "x-small" => 10.0, "small" => 13.0, "medium" => 16.0, "large" => 18.0, "x-large" => 24.0, "xx-large" => 32.0, "xxx-large" => 48.0,
                "smaller" => parent.font_size / 1.2, "larger" => parent.font_size * 1.2,
                _ => match parse_len(v) { Some(l) => l.resolve(parent.font_size, parent.font_size, vp).max(1.0), None => st.font_size },
            }.clamp(4.0, 200.0);
        }
        "font-weight" => st.weight = match vl.as_str() { "bold" | "bolder" => 700, "normal" => 400, "lighter" => 300, _ => vl.parse::<f32>().map(|x| x as u16).unwrap_or(st.weight) },
        "font-style" => st.italic = vl.starts_with("italic") || vl.starts_with("oblique"),
        "font-family" => set_family(st, &vl),
        "font" => font_shorthand(st, parent, &vl, vp),
        "line-height" => {
            st.line_height = if vl == "normal" { LineHeight::Normal } else if let Ok(f) = vl.parse::<f32>() { LineHeight::Factor(f.clamp(0.5, 5.0)) }
                else { match parse_len(v) { Some(l) if l.pct != 0.0 => LineHeight::Factor(l.pct / 100.0), Some(l) => LineHeight::Px(l.resolve(0.0, font, vp).clamp(1.0, 400.0)), None => st.line_height } };
        }
        "text-align" => st.align = match vl.as_str() { "center" | "-webkit-center" => TextAlign::Center, "right" | "end" | "-webkit-right" => TextAlign::Right, "left" | "start" | "justify" | "-webkit-left" => TextAlign::Left, _ => st.align },
        "text-decoration" | "text-decoration-line" => { st.underline = vl.contains("underline"); st.strike = vl.contains("line-through"); }
        "text-transform" => st.transform = match vl.as_str() { "uppercase" => 1, "lowercase" => 2, "capitalize" => 3, _ => 0 },
        "white-space" | "white-space-collapse" | "text-wrap" | "text-wrap-mode" => {
            st.white_space = match vl.as_str() { "nowrap" => WhiteSpace::NoWrap, "pre" => WhiteSpace::Pre, "pre-wrap" | "break-spaces" | "preserve" => WhiteSpace::PreWrap, "pre-line" => WhiteSpace::PreLine, "normal" | "wrap" | "collapse" => WhiteSpace::Normal, _ => st.white_space };
        }
        "visibility" => st.visible = vl == "visible",
        "opacity" => { if let Ok(o) = vl.trim_end_matches('%').parse::<f32>() { st.opacity = if vl.ends_with('%') { o / 100.0 } else { o }.clamp(0.0, 1.0); } }
        "overflow" | "overflow-x" | "overflow-y" | "overflow-clip-margin" => { if name != "overflow-clip-margin" { st.clip = matches!(vl.split_whitespace().next(), Some("hidden" | "clip" | "auto" | "scroll")); } }
        "list-style-type" | "list-style" => {
            for t in vl.split_whitespace() {
                match t { "none" => st.list = ListStyle::None, "disc" => st.list = ListStyle::Disc, "circle" => st.list = ListStyle::Circle, "square" => st.list = ListStyle::Square,
                    "decimal" | "decimal-leading-zero" | "lower-alpha" | "upper-alpha" | "lower-roman" | "upper-roman" | "lower-latin" | "upper-latin" => st.list = ListStyle::Decimal, _ => {} }
            }
        }
        "flex-direction" | "-webkit-flex-direction" => { st.flex_dir_col = vl.starts_with("column"); st.flex_reverse = vl.ends_with("reverse"); }
        "-webkit-box-orient" => st.flex_dir_col = vl == "vertical",
        "flex-wrap" => st.flex_wrap = vl.starts_with("wrap"),
        "flex-flow" => { for t in vl.split_whitespace() { match t { "row" | "row-reverse" => { st.flex_dir_col = false; st.flex_reverse = t.ends_with("reverse"); } "column" | "column-reverse" => { st.flex_dir_col = true; st.flex_reverse = t.ends_with("reverse"); } "wrap" | "wrap-reverse" => st.flex_wrap = true, "nowrap" => st.flex_wrap = false, _ => {} } } }
        "justify-content" | "-webkit-justify-content" | "-webkit-box-pack" => st.justify = justify(&vl).unwrap_or(st.justify),
        "align-items" | "-webkit-align-items" | "-webkit-box-align" => st.align_items = align(&vl).unwrap_or(st.align_items),
        "align-self" => st.align_self = align(&vl),
        "place-items" => { if let Some(a) = vl.split_whitespace().next().and_then(align) { st.align_items = a; } }
        "place-content" => { let mut it = vl.split_whitespace(); let _ = it.next(); if let Some(j) = it.next().or(vl.split_whitespace().next()).and_then(justify) { st.justify = j; } }
        "gap" | "grid-gap" => { let t: Vec<Len> = vl.split_whitespace().filter_map(parse_len).collect(); if let Some(&a) = t.first() { st.gap_row = a; st.gap_col = *t.get(1).unwrap_or(&a); } }
        "row-gap" | "grid-row-gap" => if let Some(l) = parse_len(v) { st.gap_row = l; },
        "column-gap" | "grid-column-gap" => if let Some(l) = parse_len(v) { st.gap_col = l; },
        "flex-grow" | "-webkit-box-flex" => if let Ok(x) = vl.parse::<f32>() { st.grow = x.max(0.0); },
        "flex-shrink" => if let Ok(x) = vl.parse::<f32>() { st.shrink = x.max(0.0); },
        "flex-basis" => if let Some(x) = len_or_auto(v) { st.basis = x; },
        "flex" | "-webkit-flex" | "-ms-flex" => {
            let t: Vec<&str> = vl.split_whitespace().collect();
            match t.as_slice() {
                ["none"] => { st.grow = 0.0; st.shrink = 0.0; st.basis = None; }
                ["auto"] => { st.grow = 1.0; st.shrink = 1.0; st.basis = None; }
                ["initial"] => { st.grow = 0.0; st.shrink = 1.0; st.basis = None; }
                [g] if g.parse::<f32>().is_ok() => { st.grow = g.parse().unwrap_or(0.0); st.shrink = 1.0; st.basis = Some(Len::px(0.0)); }
                [b] => { st.grow = 1.0; st.shrink = 1.0; st.basis = len_or_auto(b).flatten(); }
                [g, s] if s.parse::<f32>().is_ok() => { st.grow = g.parse().unwrap_or(0.0); st.shrink = s.parse().unwrap_or(1.0); st.basis = Some(Len::px(0.0)); }
                [g, b] => { st.grow = g.parse().unwrap_or(0.0); st.shrink = 1.0; st.basis = len_or_auto(b).flatten(); }
                [g, s, b, ..] => { st.grow = g.parse().unwrap_or(0.0); st.shrink = s.parse().unwrap_or(1.0); st.basis = len_or_auto(b).flatten(); }
                _ => {}
            }
        }
        "order" => if let Ok(x) = vl.parse::<i32>() { st.order = x; },
        "grid-template-columns" => st.grid_cols = Rc::new(grid_tracks(&vl)),
        "grid-template" => { if let Some((_, cols)) = vl.split_once('/') { st.grid_cols = Rc::new(grid_tracks(cols.trim())); } }
        "grid-column" | "grid-column-end" => {
            if let Some(p) = vl.find("span") { st.grid_span = vl[p + 4..].trim().split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(1).clamp(1, 24); }
            else if vl.contains("1 / -1") || vl.contains("1/-1") { st.grid_span = 99; }
        }
        "vertical-align" => st.vertical_middle = vl == "middle",
        _ => { let _ = px_of; }
    }
}

fn justify(v: &str) -> Option<Justify> {
    Some(match v.split_whitespace().last()? { "flex-start" | "start" | "left" | "normal" | "stretch" => Justify::Start, "center" => Justify::Center, "flex-end" | "end" | "right" => Justify::End,
        "space-between" => Justify::Between, "space-around" => Justify::Around, "space-evenly" => Justify::Evenly, "justify" => Justify::Between, _ => return None })
}
fn align(v: &str) -> Option<AlignItems> {
    Some(match v.split_whitespace().last()? { "stretch" | "normal" => AlignItems::Stretch, "flex-start" | "start" | "self-start" => AlignItems::Start, "center" => AlignItems::Center,
        "flex-end" | "end" | "self-end" => AlignItems::End, "baseline" | "first" | "last" => AlignItems::Baseline, "auto" => return None, _ => return None })
}

/// A primeira família da lista que o Fer reconhece decide a fonte (as fontes da web que não temos passam para a
/// próxima, como num navegador sem elas). Nenhuma conhecida: fica a herdada.
pub fn family_of(v: &str) -> Option<Family> {
    for f in v.split(',') {
        let f = f.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_ascii_lowercase();
        let fam = match f.as_str() {
            "monospace" | "ui-monospace" | "fercon" | "consolas" | "courier" | "courier new" | "menlo" | "monaco" | "sfmono-regular" | "sf mono" | "source code pro"
            | "roboto mono" | "dejavu sans mono" | "liberation mono" | "lucida console" | "fira code" | "fira mono" | "jetbrains mono" | "cascadia code"
            | "cascadia mono" | "ubuntu mono" | "inconsolata" | "noto sans mono" | "ibm plex mono" | "andale mono" => Family::Mono,
            "ferlibri" | "calibri" | "carlito" | "arial" | "arimo" | "liberation sans" | "helvetica" | "verdana" | "tahoma" | "trebuchet ms" | "geneva"
            | "serif" | "ui-serif" | "times" | "times new roman" | "georgia" | "cambria" | "garamond" | "book antiqua" | "palatino" | "palatino linotype"
            | "noto serif" | "liberation serif" | "dejavu serif" | "lucida grande" => Family::Doc,
            "ferui" | "segoe ui" | "system-ui" | "-apple-system" | "blinkmacsystemfont" | "ui-sans-serif" | "sans-serif" | "roboto" | "helvetica neue"
            | "open sans" | "inter" | "noto sans" | "ubuntu" | "cantarell" | "oxygen" | "fira sans" | "lato" | "source sans pro" | "source sans 3"
            | "segoe ui variable" | "selawik" | "dejavu sans" | "-webkit-body" | "emoji" | "cursive" | "fantasy" => Family::Ui,
            _ => continue,
        };
        return Some(fam);
    }
    None
}
fn set_family(st: &mut Style, v: &str) {
    if let Some(f) = family_of(v) { st.mono = f == Family::Mono; st.doc = f == Family::Doc; }
}

fn first_url(v: &str) -> Option<String> {
    let l = v.to_ascii_lowercase();
    let p = l.find("url(")?;
    let rest = &v[p + 4..];
    let e = rest.find(')')?;
    let u = rest[..e].trim().trim_matches(|c| c == '"' || c == '\'').trim();
    (!u.is_empty()).then(|| String::from(u))
}
fn repeat_of(t: &str) -> Option<(bool, bool)> {
    Some(match t { "repeat" | "space" | "round" => (true, true), "no-repeat" => (false, false), "repeat-x" => (true, false), "repeat-y" => (false, true),
        "repeat no-repeat" => (true, false), "no-repeat repeat" => (false, true), _ => return None })
}
fn pos_len(t: &str) -> Option<Len> {
    match t { "left" | "top" => Some(Len::px(0.0)), "center" => Some(Len { pct: 50.0, ..Default::default() }), "right" | "bottom" => Some(Len { pct: 100.0, ..Default::default() }), _ => parse_len(t) }
}
/// `background-position`: palavras (em qualquer ordem) ou comprimentos (x depois y).
fn bg_position(t: &[&str]) -> [Len; 2] {
    let (mut x, mut y): (Option<Len>, Option<Len>) = (None, None);
    let mut centers = 0;
    for tok in t {
        let tl = tok.to_ascii_lowercase();
        match tl.as_str() {
            "left" | "right" => x = pos_len(&tl),
            "top" | "bottom" => y = pos_len(&tl),
            "center" => centers += 1,
            _ => if let Some(l) = parse_len(tok) { if x.is_none() { x = Some(l); } else if y.is_none() { y = Some(l); } },
        }
    }
    let c = Len { pct: 50.0, ..Default::default() };
    let _ = centers;
    [x.unwrap_or(c), y.unwrap_or(c)]
}
fn bg_size(t: &[&str]) -> BgSizeSpec {
    match t[0].to_ascii_lowercase().as_str() {
        "cover" => BgSizeSpec::Cover,
        "contain" => BgSizeSpec::Contain,
        _ => {
            let l = |s: &str| if s.eq_ignore_ascii_case("auto") { None } else { parse_len(s) };
            let (w, h) = (l(t[0]), t.get(1).and_then(|s| l(s)));
            if w.is_none() && h.is_none() { BgSizeSpec::Auto } else { BgSizeSpec::Len(w, h) }
        }
    }
}

fn font_shorthand(st: &mut Style, parent: &Style, v: &str, vp: Viewport) {
    // [estilo] [peso] tamanho[/altura] família
    let mut it = css::split_top(v, b' ').into_iter().filter(|t| !t.is_empty()).peekable();
    let mut rest_family = String::new();
    while let Some(t) = it.next() {
        let t = t.trim();
        match t {
            "italic" | "oblique" => st.italic = true,
            "normal" | "small-caps" => {}
            "bold" | "bolder" => st.weight = 700,
            "lighter" => st.weight = 300,
            _ if t.parse::<u16>().is_ok() && t.len() == 3 => st.weight = t.parse().unwrap_or(400),
            _ => {
                let (size, lh) = t.split_once('/').map_or((t, None), |(a, b)| (a, Some(b)));
                if let Some(l) = parse_len(size) {
                    st.font_size = l.resolve(parent.font_size, parent.font_size, vp).clamp(4.0, 200.0);
                    if let Some(lh) = lh { apply(st, parent, "line-height", lh, vp); }
                    for r in it.by_ref() { rest_family.push_str(r); rest_family.push(' '); }
                    break;
                }
            }
        }
    }
    if !rest_family.is_empty() { set_family(st, rest_family.trim()); }
}

fn grid_tracks(v: &str) -> Vec<GridTrack> {
    let mut out = Vec::new();
    for t in css::split_top(v, b' ') {
        let t = t.trim();
        if t.is_empty() || t.starts_with('[') { continue; }
        if let Some(inner) = t.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
            let parts = css::split_top(inner, b',');
            if parts.len() < 2 { continue; }
            let n = match parts[0].trim() { "auto-fill" | "auto-fit" => {
                // repeat(auto-fill, minmax(200px, 1fr)): quantas colunas de `min` cabem é decidido no layout
                let track = parts[1].trim();
                let min = track.strip_prefix("minmax(").and_then(|r| r.split(',').next()).and_then(parse_len).unwrap_or(Len::px(200.0));
                out.push(GridTrack::Fixed(Len { px: -min.px.max(1.0), ..Default::default() }));
                continue;
            } x => x.parse::<usize>().unwrap_or(1).min(24) };
            let inner_tracks = grid_tracks(&parts[1..].join(","));
            for _ in 0..n { out.extend_from_slice(&inner_tracks); }
            continue;
        }
        out.push(track(t));
    }
    out.truncate(24);
    out
}
fn track(t: &str) -> GridTrack {
    if let Some(f) = t.strip_suffix("fr") { return GridTrack::Fr(f.parse().unwrap_or(1.0)); }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let parts = css::split_top(inner, b',');
        if let Some(mx) = parts.get(1) { let m = track(mx.trim()); if !matches!(m, GridTrack::Auto) { return m; } }
        return parts.first().map_or(GridTrack::Auto, |p| track(p.trim()));
    }
    match parse_len(t) { Some(l) => GridTrack::Fixed(l), None => GridTrack::Auto }
}

/// Regras do CSS 2.1 depois da cascata: posicionado/flutuante vira bloco; `li` mostra marcador.
fn fixup(st: &mut Style, tag: &str) {
    if st.is_out_of_flow() || st.float != Float::None {
        st.display = match st.display { Display::Inline => Display::Block, Display::InlineFlex => Display::Flex, Display::InlineGrid => Display::Grid, d => d };
    }
    if tag == "html" && st.display.is_inline_level() { st.display = Display::Block; }
    if !st.visible { st.underline = false; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::dom;

    const VP: Viewport = Viewport { w: 1000.0, h: 700.0 };

    fn styled(html: &str) -> (dom::Dom, Styled) {
        let d = dom::parse(html.as_bytes());
        let mut ua = Sheet::default();
        ua.add(UA_CSS, VP);
        let mut au = Sheet::default();
        for s in &d.styles { au.add(s, VP); }
        let st = compute(&d, &ua, &au, VP);
        (d, st)
    }
    fn el(d: &dom::Dom, id: &str) -> usize { (0..d.nodes.len()).find(|&n| d.attr(n, "id") == Some(id)).unwrap() }

    #[test]
    fn cascade_order_specificity_inline_and_important() {
        let (d, s) = styled("<style>p{color:red} #a{color:blue} .c{color:green !important} div p{font-size:20px}</style>\
            <div><p id=a>1</p><p id=b class=c style='color:black'>2</p><p id=c style='color:#123456'>3</p></div>");
        let c = |id: &str| s.styles[el(&d, id)].as_ref().unwrap().color;
        assert_eq!(c("a"), 0xff0000ff, "#id vence o tipo");
        assert_eq!(c("b"), 0xff008000, "!important vence o style=");
        assert_eq!(c("c"), 0xff123456, "style= vence regras");
        assert_eq!(s.styles[el(&d, "a")].as_ref().unwrap().font_size, 20.0);
    }

    #[test]
    fn inheritance_display_none_and_ua_defaults() {
        let (d, s) = styled("<style>.x{color:#f00;font-size:2em} .h{display:none}</style><div class=x id=p><span id=k>a</span><h1 id=t>T</h1></div><div class=h><p id=z>no</p></div>");
        let st = |id: &str| s.styles[el(&d, id)].clone();
        assert_eq!(st("k").unwrap().color, 0xffff0000, "cor herdada");
        assert_eq!(st("k").unwrap().font_size, 32.0, "tamanho herdado");
        assert_eq!(st("t").unwrap().font_size, 64.0, "h1 = 2em do pai");
        assert_eq!(st("t").unwrap().weight, 700);
        assert_eq!(st("p").unwrap().display, Display::Block);
        assert_eq!(st("k").unwrap().display, Display::Inline);
        assert!(st("z").is_none(), "dentro de display:none nao tem caixa");
    }

    #[test]
    fn variables_shorthands_and_flex() {
        let (d, s) = styled("<style>:root{--main:#336699;--pad:12px} .b{background:var(--main);padding:var(--pad) calc(var(--pad) * 2);border:2px solid var(--nope, red);border-radius:8px;\
            display:flex;flex-direction:column;justify-content:space-between;align-items:center;gap:10px 4px} .i{flex:1 0 100px;margin:0 auto}</style><html><body><div class=b id=b><span class=i id=i>x</span></div>");
        let b = s.styles[el(&d, "b")].clone().unwrap();
        assert_eq!(b.bg, 0xff336699);
        assert_eq!(b.padding[0], Len::px(12.0));
        assert_eq!(b.padding[1].resolve(0.0, 16.0, VP), 24.0);
        assert_eq!((b.border_w[0], b.border_c[0]), (2.0, 0xffff0000));
        assert_eq!(b.radius, Len::px(8.0));
        assert!(b.display.is_flex() && b.flex_dir_col && b.justify == Justify::Between && b.align_items == AlignItems::Center);
        assert_eq!((b.gap_row, b.gap_col), (Len::px(10.0), Len::px(4.0)));
        let i = s.styles[el(&d, "i")].clone().unwrap();
        assert_eq!((i.grow, i.shrink, i.basis), (1.0, 0.0, Some(Len::px(100.0))));
        assert_eq!(i.margin[1], None, "auto");
    }

    #[test]
    fn grid_tracks_and_gradients() {
        let (d, s) = styled("<style>.g{display:grid;grid-template-columns:repeat(3, 1fr) 200px;background:linear-gradient(to bottom, #fff 0%, rgb(0,0,0) 100%)}</style><div class=g id=g></div>");
        let g = s.styles[el(&d, "g")].clone().unwrap();
        assert!(g.display.is_grid());
        assert_eq!(g.grid_cols.len(), 4);
        assert_eq!(g.grid_cols[3], GridTrack::Fixed(Len::px(200.0)));
        assert_eq!(g.grad, Some((0xffffffff, 0xff000000)));
    }
}
