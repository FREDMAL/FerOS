//! Construtor da árvore (§13.2.6): modos de inserção e as regras de cada um.
use crate::tokenizer::{self, State, Token, Tokenizer};
use crate::{Attr, Kind, Node, Ns, Quirks, Tree, MAX_NODES};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug)]
pub struct Options { /// Scripts ligados (o Fer roda JavaScript): `<noscript>` vira texto cru.
    pub scripting: bool }
impl Default for Options { fn default() -> Self { Options { scripting: true } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode { Initial, BeforeHtml, BeforeHead, InHead, InHeadNoscript, AfterHead, InBody, Text, InTable, InTableText, InCaption, InColumnGroup,
    InTableBody, InRow, InCell, InTemplate, AfterBody, InFrameset, AfterFrameset, AfterAfterBody, AfterAfterFrameset }

#[derive(Clone, Debug)]
enum Fmt { Marker, El(usize, String, Vec<tokenizer::Attr>) }

struct B {
    t: Tree,
    tok: Tokenizer,
    mode: Mode,
    orig: Mode,
    tmpl: Vec<Mode>,
    open: Vec<usize>,
    afe: Vec<Fmt>,
    head: Option<usize>,
    form: Option<usize>,
    frameset_ok: bool,
    foster: bool,
    scripting: bool,
    table_text: Vec<char>,
    context: Option<usize>,
    done: bool,
    ignore_lf: bool,
}

fn is_ws(c: char) -> bool { matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ') }

const SPECIAL_HTML: &[&str] = &["address", "applet", "area", "article", "aside", "base", "basefont", "bgsound", "blockquote", "body", "br", "button", "caption",
    "center", "col", "colgroup", "dd", "details", "dir", "div", "dl", "dt", "embed", "fieldset", "figcaption", "figure", "footer", "form", "frame", "frameset",
    "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html", "iframe", "img", "input", "keygen", "li", "link", "listing", "main", "marquee",
    "menu", "meta", "nav", "noembed", "noframes", "noscript", "object", "ol", "p", "param", "plaintext", "pre", "script", "search", "section", "select", "source",
    "style", "summary", "table", "tbody", "td", "template", "textarea", "tfoot", "th", "thead", "title", "tr", "track", "ul", "wbr", "xmp"];

/// Ajustes de nomes de marca do SVG (o tokenizador põe tudo em minúsculas).
const SVG_TAGS: &[(&str, &str)] = &[("altglyph", "altGlyph"), ("altglyphdef", "altGlyphDef"), ("altglyphitem", "altGlyphItem"), ("animatecolor", "animateColor"),
    ("animatemotion", "animateMotion"), ("animatetransform", "animateTransform"), ("clippath", "clipPath"), ("feblend", "feBlend"), ("fecolormatrix", "feColorMatrix"),
    ("fecomponenttransfer", "feComponentTransfer"), ("fecomposite", "feComposite"), ("feconvolvematrix", "feConvolveMatrix"), ("fediffuselighting", "feDiffuseLighting"),
    ("fedisplacementmap", "feDisplacementMap"), ("fedistantlight", "feDistantLight"), ("fedropshadow", "feDropShadow"), ("feflood", "feFlood"), ("fefunca", "feFuncA"),
    ("fefuncb", "feFuncB"), ("fefuncg", "feFuncG"), ("fefuncr", "feFuncR"), ("fegaussianblur", "feGaussianBlur"), ("feimage", "feImage"), ("femerge", "feMerge"),
    ("femergenode", "feMergeNode"), ("femorphology", "feMorphology"), ("feoffset", "feOffset"), ("fepointlight", "fePointLight"), ("fespecularlighting", "feSpecularLighting"),
    ("fespotlight", "feSpotLight"), ("fetile", "feTile"), ("feturbulence", "feTurbulence"), ("foreignobject", "foreignObject"), ("glyphref", "glyphRef"),
    ("lineargradient", "linearGradient"), ("radialgradient", "radialGradient"), ("textpath", "textPath")];
const SVG_ATTRS: &[(&str, &str)] = &[("attributename", "attributeName"), ("attributetype", "attributeType"), ("basefrequency", "baseFrequency"), ("baseprofile", "baseProfile"),
    ("calcmode", "calcMode"), ("clippathunits", "clipPathUnits"), ("diffuseconstant", "diffuseConstant"), ("edgemode", "edgeMode"), ("filterunits", "filterUnits"),
    ("glyphref", "glyphRef"), ("gradienttransform", "gradientTransform"), ("gradientunits", "gradientUnits"), ("kernelmatrix", "kernelMatrix"), ("kernelunitlength", "kernelUnitLength"),
    ("keypoints", "keyPoints"), ("keysplines", "keySplines"), ("keytimes", "keyTimes"), ("lengthadjust", "lengthAdjust"), ("limitingconeangle", "limitingConeAngle"),
    ("markerheight", "markerHeight"), ("markerunits", "markerUnits"), ("markerwidth", "markerWidth"), ("maskcontentunits", "maskContentUnits"), ("maskunits", "maskUnits"),
    ("numoctaves", "numOctaves"), ("pathlength", "pathLength"), ("patterncontentunits", "patternContentUnits"), ("patterntransform", "patternTransform"),
    ("patternunits", "patternUnits"), ("pointsatx", "pointsAtX"), ("pointsaty", "pointsAtY"), ("pointsatz", "pointsAtZ"), ("preservealpha", "preserveAlpha"),
    ("preserveaspectratio", "preserveAspectRatio"), ("primitiveunits", "primitiveUnits"), ("refx", "refX"), ("refy", "refY"), ("repeatcount", "repeatCount"),
    ("repeatdur", "repeatDur"), ("requiredextensions", "requiredExtensions"), ("requiredfeatures", "requiredFeatures"), ("specularconstant", "specularConstant"),
    ("specularexponent", "specularExponent"), ("spreadmethod", "spreadMethod"), ("startoffset", "startOffset"), ("stddeviation", "stdDeviation"), ("stitchtiles", "stitchTiles"),
    ("surfacescale", "surfaceScale"), ("systemlanguage", "systemLanguage"), ("tablevalues", "tableValues"), ("targetx", "targetX"), ("targety", "targetY"),
    ("textlength", "textLength"), ("viewbox", "viewBox"), ("viewtarget", "viewTarget"), ("xchannelselector", "xChannelSelector"), ("ychannelselector", "yChannelSelector"),
    ("zoomandpan", "zoomAndPan")];
const FOREIGN_ATTRS: &[(&str, &str, &str)] = &[("xlink:actuate", "xlink", "actuate"), ("xlink:arcrole", "xlink", "arcrole"), ("xlink:href", "xlink", "href"),
    ("xlink:role", "xlink", "role"), ("xlink:show", "xlink", "show"), ("xlink:title", "xlink", "title"), ("xlink:type", "xlink", "type"), ("xml:lang", "xml", "lang"),
    ("xml:space", "xml", "space"), ("xmlns", "", "xmlns"), ("xmlns:xlink", "xmlns", "xlink")];
const BREAKOUT: &[&str] = &["b", "big", "blockquote", "body", "br", "center", "code", "dd", "div", "dl", "dt", "em", "embed", "h1", "h2", "h3", "h4", "h5", "h6", "head",
    "hr", "i", "img", "li", "listing", "menu", "meta", "nobr", "ol", "p", "pre", "ruby", "s", "small", "span", "strong", "strike", "sub", "sup", "table", "tt", "u", "ul", "var"];

/// Analisa um documento inteiro.
pub fn parse_document(src: &str, o: Options) -> Tree {
    let mut b = B::new(src, o);
    b.run();
    selected_content(&mut b.t);
    b.t
}

/// Analisa um fragmento (`innerHTML`) no contexto de um elemento HTML `context` (ou `svg`/`math`). As crianças do nó
/// 1 (o `html` de mentira) são o resultado; elas ficam de fato sob o nó raiz `Fragment`.
pub fn parse_fragment(src: &str, context: &str, o: Options) -> Tree {
    let mut b = B::new(src, o);
    let (ns, name) = match context.split_once(' ') { Some(("svg", n)) => (Ns::Svg, n), Some(("math", n)) => (Ns::MathMl, n), _ => (Ns::Html, context) };
    let ctx = b.add(Kind::Element { ns, name: name.into(), attrs: Vec::new() });
    b.tok.state = match (ns, name) {
        (Ns::Html, "title" | "textarea") => State::RcData,
        (Ns::Html, "style" | "xmp" | "iframe" | "noembed" | "noframes") => State::RawText,
        (Ns::Html, "noscript") if b.scripting => State::RawText,
        (Ns::Html, "script") => State::ScriptData,
        (Ns::Html, "plaintext") => State::PlainText,
        _ => State::Data,
    };
    let html = b.add(Kind::Element { ns: Ns::Html, name: "html".into(), attrs: Vec::new() });
    b.append(0, html);
    b.open.push(html);
    if ns == Ns::Html && name == "template" { b.tmpl.push(Mode::InTemplate); }
    b.context = Some(ctx);
    b.reset_mode();
    b.run();
    // o resultado sai sob a raiz (troca o Document por Fragment com os filhos do html)
    let kids = core::mem::take(&mut b.t.nodes[html].children);
    for &k in &kids { b.t.nodes[k].parent = Some(0); }
    b.t.nodes[0].children = kids;
    b.t.nodes[html].parent = None;
    b.t.nodes[0].kind = Kind::Fragment;
    selected_content(&mut b.t);
    b.t
}

/// `<selectedcontent>` (select personalizável): recebe uma cópia do conteúdo da opção escolhida (a última com
/// `selected`, senão a primeira).
fn selected_content(t: &mut Tree) {
    fn walk(t: &Tree, n: usize, f: &mut dyn FnMut(usize)) { for &c in &t.nodes[n].children { f(c); walk(t, c, f); } }
    let mut selects = Vec::new();
    walk(t, 0, &mut |n| if t.is_html(n, "select") { selects.push(n) });
    for s in selects {
        let (mut sc, mut opts) = (None, Vec::new());
        walk(t, s, &mut |n| { if t.is_html(n, "selectedcontent") && sc.is_none() { sc = Some(n) } else if t.is_html(n, "option") { opts.push(n) } });
        let Some(sc) = sc else { continue };
        let Some(&opt) = opts.iter().rev().find(|&&o| t.attr(o, "selected").is_some()).or(opts.first()) else { continue };
        let kids = t.nodes[opt].children.clone();
        for k in kids { let c = clone(t, k, sc); t.nodes[sc].children.push(c); }
    }
    fn clone(t: &mut Tree, n: usize, parent: usize) -> usize {
        let kind = t.nodes[n].kind.clone();
        t.nodes.push(Node { kind, parent: Some(parent), children: Vec::new(), template: None });
        let me = t.nodes.len() - 1;
        let kids = t.nodes[n].children.clone();
        for k in kids { let c = clone(t, k, me); t.nodes[me].children.push(c); }
        me
    }
}

impl B {
    fn new(src: &str, o: Options) -> B {
        B { t: Tree { nodes: vec![Node { kind: Kind::Document, parent: None, children: Vec::new(), template: None }], quirks: Quirks::No, errors: 0 },
            tok: Tokenizer::new(src), mode: Mode::Initial, orig: Mode::Initial, tmpl: Vec::new(), open: Vec::new(), afe: Vec::new(), head: None, form: None,
            frameset_ok: true, foster: false, scripting: o.scripting, table_text: Vec::new(), context: None, done: false, ignore_lf: false }
    }
    fn run(&mut self) {
        while !self.done {
            self.tok.allow_cdata = self.adjusted().is_some_and(|n| self.t.ns(n) != Some(Ns::Html));
            let t = self.tok.next();
            if self.ignore_lf { self.ignore_lf = false; if t == Token::Char('\n') { continue; } }
            if self.t.nodes.len() >= MAX_NODES { if t == Token::Eof { self.done = true; } else { continue; } }
            self.dispatch(t);
        }
        self.t.errors += self.tok.errors;
    }
    fn err(&mut self) { self.t.errors += 1; }

    // ───────── árvore ─────────
    fn add(&mut self, kind: Kind) -> usize { self.t.nodes.push(Node { kind, parent: None, children: Vec::new(), template: None }); self.t.nodes.len() - 1 }
    fn append(&mut self, p: usize, n: usize) { self.detach(n); self.t.nodes[n].parent = Some(p); self.t.nodes[p].children.push(n); }
    fn insert_at(&mut self, p: usize, before: Option<usize>, n: usize) {
        self.detach(n);
        self.t.nodes[n].parent = Some(p);
        match before.and_then(|b| self.t.nodes[p].children.iter().position(|&c| c == b)) { Some(i) => self.t.nodes[p].children.insert(i, n), None => self.t.nodes[p].children.push(n) }
    }
    fn detach(&mut self, n: usize) {
        if let Some(p) = self.t.nodes[n].parent.take() { self.t.nodes[p].children.retain(|&c| c != n); }
    }
    fn cur(&self) -> usize { *self.open.last().unwrap_or(&0) }
    fn adjusted(&self) -> Option<usize> { if self.open.len() == 1 && self.context.is_some() { self.context } else { self.open.last().copied() } }
    fn name(&self, n: usize) -> &str { self.t.name(n) }
    fn is(&self, n: usize, name: &str) -> bool { self.t.is_html(n, name) }
    fn cur_is(&self, name: &str) -> bool { self.open.last().is_some_and(|&n| self.is(n, name)) }
    fn cur_in(&self, names: &[&str]) -> bool { self.open.last().is_some_and(|&n| self.t.ns(n) == Some(Ns::Html) && names.contains(&self.name(n))) }
    fn special(&self, n: usize) -> bool {
        match self.t.ns(n) {
            Some(Ns::Html) => SPECIAL_HTML.contains(&self.name(n)),
            Some(Ns::MathMl) => matches!(self.name(n), "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"),
            Some(Ns::Svg) => matches!(self.name(n), "foreignObject" | "desc" | "title"),
            None => false,
        }
    }

    /// Onde inserir agora (com *foster parenting*): (pai, antes de).
    fn place(&self, target: Option<usize>) -> (usize, Option<usize>) {
        let target = target.unwrap_or(self.cur());
        let (p, b) = if self.foster && self.t.ns(target) == Some(Ns::Html) && matches!(self.name(target), "table" | "tbody" | "tfoot" | "thead" | "tr") {
            let lt = self.open.iter().rposition(|&n| self.is(n, "template"));
            let lb = self.open.iter().rposition(|&n| self.is(n, "table"));
            match (lt, lb) {
                (Some(t), b) if b.is_none_or(|b| t > b) => (self.t.nodes[self.open[t]].template.unwrap_or(self.open[t]), None),
                (_, None) => (self.open[0], None),
                (_, Some(b)) => {
                    let table = self.open[b];
                    match self.t.nodes[table].parent { Some(p) => (p, Some(table)), None => (self.open[b - 1], None) }
                }
            }
        } else { (target, None) };
        // dentro de um template: no conteúdo
        if b.is_none() && self.is(p, "template") { if let Some(c) = self.t.nodes[p].template { return (c, None); } }
        (p, b)
    }
    fn insert_char(&mut self, c: char) {
        let (p, b) = self.place(None);
        if matches!(self.t.nodes[p].kind, Kind::Document) { return; }
        let prev = match b { Some(b) => { let i = self.t.nodes[p].children.iter().position(|&x| x == b).unwrap_or(0); if i > 0 { Some(self.t.nodes[p].children[i - 1]) } else { None } } None => self.t.nodes[p].children.last().copied() };
        if let Some(pn) = prev { if let Kind::Text(s) = &mut self.t.nodes[pn].kind { s.push(c); return; } }
        let mut s = String::new(); s.push(c);
        let n = self.add(Kind::Text(s));
        self.insert_at(p, b, n);
    }
    fn insert_comment(&mut self, s: String, at: Option<usize>) {
        let n = self.add(Kind::Comment(s));
        match at { Some(p) => self.append(p, n), None => { let (p, b) = self.place(None); self.insert_at(p, b, n); } }
    }
    fn create(&mut self, ns: Ns, name: &str, attrs: &[tokenizer::Attr]) -> usize {
        let mut name = String::from(name);
        let mut out: Vec<Attr> = Vec::with_capacity(attrs.len());
        for a in attrs {
            let (mut prefix, mut an) = (None, a.name.clone());
            if ns == Ns::Svg { if let Some(&(_, f)) = SVG_ATTRS.iter().find(|x| x.0 == an) { an = f.into(); } }
            if ns == Ns::MathMl && an == "definitionurl" { an = "definitionURL".into(); }
            if ns != Ns::Html { if let Some(&(_, p, l)) = FOREIGN_ATTRS.iter().find(|x| x.0 == a.name) { prefix = if p.is_empty() { None } else { Some(p) }; an = l.into(); } }
            out.push(Attr { prefix, name: an, value: a.value.clone() });
        }
        if ns == Ns::Svg { if let Some(&(_, f)) = SVG_TAGS.iter().find(|x| x.0 == name) { name = f.into(); } }
        let n = self.add(Kind::Element { ns, name: name.clone(), attrs: out });
        if ns == Ns::Html && name == "template" { let f = self.add(Kind::Fragment); self.t.nodes[n].template = Some(f); }
        n
    }
    fn insert_el(&mut self, ns: Ns, name: &str, attrs: &[tokenizer::Attr]) -> usize {
        let n = self.create(ns, name, attrs);
        let (p, b) = self.place(None);
        self.insert_at(p, b, n);
        self.open.push(n);
        n
    }
    fn insert_html(&mut self, name: &str, attrs: &[tokenizer::Attr]) -> usize { self.insert_el(Ns::Html, name, attrs) }
    fn add_missing_attrs(&mut self, n: usize, attrs: &[tokenizer::Attr]) {
        if let Kind::Element { attrs: have, .. } = &mut self.t.nodes[n].kind {
            for a in attrs { if !have.iter().any(|h| h.prefix.is_none() && h.name == a.name) { have.push(Attr { prefix: None, name: a.name.clone(), value: a.value.clone() }); } }
        }
    }

    // ───────── escopos e fechamentos ─────────
    fn in_scope_with(&self, pred: impl Fn(&B, usize) -> bool, extra_html: &[&str], only: Option<&[&str]>) -> bool {
        for &n in self.open.iter().rev() {
            if pred(self, n) { return true; }
            if let Some(only) = only { if !(self.t.ns(n) == Some(Ns::Html) && only.contains(&self.name(n))) { return false; } continue; }
            let html_b = self.t.ns(n) == Some(Ns::Html) && (matches!(self.name(n), "applet" | "caption" | "html" | "table" | "td" | "th" | "marquee" | "object" | "select" | "template") || extra_html.contains(&self.name(n)));
            let mml_b = self.t.ns(n) == Some(Ns::MathMl) && matches!(self.name(n), "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml");
            let svg_b = self.t.ns(n) == Some(Ns::Svg) && matches!(self.name(n), "foreignObject" | "desc" | "title");
            if html_b || mml_b || svg_b { return false; }
        }
        false
    }
    fn in_scope(&self, name: &str) -> bool { self.in_scope_with(|b, n| b.is(n, name), &[], None) }
    fn in_scope_any(&self, names: &[&str]) -> bool { self.in_scope_with(|b, n| b.t.ns(n) == Some(Ns::Html) && names.contains(&b.name(n)), &[], None) }
    fn in_list_scope(&self, name: &str) -> bool { self.in_scope_with(|b, n| b.is(n, name), &["ol", "ul"], None) }
    fn in_button_scope(&self, name: &str) -> bool { self.in_scope_with(|b, n| b.is(n, name), &["button"], None) }
    fn in_table_scope(&self, name: &str) -> bool {
        for &n in self.open.iter().rev() {
            if self.is(n, name) { return true; }
            if self.t.ns(n) == Some(Ns::Html) && matches!(self.name(n), "html" | "table" | "template") { return false; }
        }
        false
    }
    fn in_table_scope_any(&self, names: &[&str]) -> bool { names.iter().any(|n| self.in_table_scope(n)) }
    fn gen_implied(&mut self, except: Option<&str>) {
        while let Some(&n) = self.open.last() {
            let nm = self.name(n);
            if self.t.ns(n) == Some(Ns::Html) && matches!(nm, "dd" | "dt" | "li" | "optgroup" | "option" | "p" | "rb" | "rp" | "rt" | "rtc") && Some(nm) != except { self.open.pop(); } else { break; }
        }
    }
    fn gen_implied_all(&mut self) {
        while let Some(&n) = self.open.last() {
            if self.t.ns(n) == Some(Ns::Html) && matches!(self.name(n), "caption" | "colgroup" | "dd" | "dt" | "li" | "optgroup" | "option" | "p" | "rb" | "rp" | "rt" | "rtc" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr") { self.open.pop(); } else { break; }
        }
    }
    fn pop_until(&mut self, name: &str) { while let Some(n) = self.open.pop() { if self.is(n, name) { break; } } }
    fn pop_until_any(&mut self, names: &[&str]) { while let Some(n) = self.open.pop() { if self.t.ns(n) == Some(Ns::Html) && names.contains(&self.name(n)) { break; } } }
    fn close_p(&mut self) { self.gen_implied(Some("p")); if !self.cur_is("p") { self.err(); } self.pop_until("p"); }
    fn close_p_if(&mut self) { if self.in_button_scope("p") { self.close_p(); } }
    fn clear_to_table(&mut self, names: &[&str]) { while !self.cur_in(names) { self.open.pop(); if self.open.is_empty() { break; } } }

    // ───────── formatação ativa ─────────
    fn push_afe(&mut self, n: usize, name: &str, attrs: &[tokenizer::Attr]) {
        // "arca de Noé": no máximo 3 iguais depois do último marcador
        let mut same = Vec::new();
        for (i, e) in self.afe.iter().enumerate().rev() {
            match e { Fmt::Marker => break, Fmt::El(_, nm, at) => {
                let mut a1 = at.clone(); a1.sort_by(|x, y| x.name.cmp(&y.name));
                let mut a2 = attrs.to_vec(); a2.sort_by(|x, y| x.name.cmp(&y.name));
                if nm == name && a1 == a2 { same.push(i); }
            } }
        }
        if same.len() >= 3 { let i = *same.last().unwrap(); self.afe.remove(i); }
        self.afe.push(Fmt::El(n, name.into(), attrs.to_vec()));
    }
    fn reconstruct_afe(&mut self) {
        if self.afe.is_empty() { return; }
        let in_open = |b: &B, e: &Fmt| match e { Fmt::Marker => true, Fmt::El(n, ..) => b.open.contains(n) };
        if in_open(self, self.afe.last().unwrap()) { return; }
        let mut i = self.afe.len() - 1;
        while i > 0 { i -= 1; if in_open(self, &self.afe[i]) { i += 1; break; } }
        if i == 0 && !in_open(self, &self.afe[0]) {} else if i == 0 { i = 1; }
        // i = a primeira entrada a recriar
        let start = { let mut k = self.afe.len(); while k > 0 && !in_open(self, &self.afe[k - 1]) { k -= 1; } k };
        let _ = i;
        for k in start..self.afe.len() {
            let Fmt::El(_, name, attrs) = self.afe[k].clone() else { continue };
            let n = self.insert_html(&name, &attrs);
            self.afe[k] = Fmt::El(n, name, attrs);
        }
    }
    fn clear_afe_to_marker(&mut self) { while let Some(e) = self.afe.pop() { if matches!(e, Fmt::Marker) { break; } } }
    fn afe_pos(&self, n: usize) -> Option<usize> { self.afe.iter().position(|e| matches!(e, Fmt::El(x, ..) if *x == n)) }

    fn adopt(&mut self, n: &str) { if self.adoption(n) { self.any_other_end(n); } }
    /// Algoritmo de adoção (§13.2.6.4.7, marcas de fim de formatação). `true` = trate como "qualquer outra marca de fim".
    fn adoption(&mut self, subject: &str) -> bool {
        if self.cur_is(subject) && self.afe_pos(self.cur()).is_none() { self.open.pop(); return false; }
        for _ in 0..8 {
            // elemento de formatação: o último da lista (depois do último marcador) com esse nome
            let mut fi = None;
            for (i, e) in self.afe.iter().enumerate().rev() { match e { Fmt::Marker => break, Fmt::El(_, nm, _) if nm == subject => { fi = Some(i); break; } _ => {} } }
            let Some(fi) = fi else { return true };
            let Fmt::El(fe, fname, fattrs) = self.afe[fi].clone() else { return true };
            let Some(fe_open) = self.open.iter().position(|&n| n == fe) else { self.err(); self.afe.remove(fi); return false };
            if !self.in_scope_with(|_, n| n == fe, &[], None) { self.err(); return false; }
            if self.cur() != fe { self.err(); }
            // o bloco mais acima: o primeiro especial abaixo do elemento de formatação na pilha
            let fb = self.open[fe_open + 1..].iter().position(|&n| self.special(n)).map(|i| fe_open + 1 + i);
            let Some(fb_i) = fb else {
                self.open.truncate(fe_open);
                self.afe.remove(fi);
                return false;
            };
            let furthest = self.open[fb_i];
            let common = self.open[fe_open - 1];
            let mut bookmark = fi;
            let (mut node_i, mut last) = (fb_i, furthest);
            let mut inner = 0;
            loop {
                inner += 1;
                node_i -= 1;
                let node = self.open[node_i];
                if node == fe { break; }
                let ai = self.afe_pos(node);
                if inner > 3 { if let Some(ai) = ai { self.afe.remove(ai); if ai < bookmark { bookmark -= 1; } } }
                let Some(ai) = self.afe_pos(node) else { self.open.remove(node_i); continue; };
                let Fmt::El(_, nm, at) = self.afe[ai].clone() else { continue };
                let nn = self.create(Ns::Html, &nm, &at);
                self.afe[ai] = Fmt::El(nn, nm, at);
                self.open[node_i] = nn;
                if last == furthest { bookmark = ai + 1; }
                self.append(nn, last);
                last = nn;
            }
            // insere `last` no lugar certo do ancestral comum (com foster se for tabela)
            let (p, b) = self.place(Some(common));
            self.insert_at(p, b, last);
            let ne = self.create(Ns::Html, &fname, &fattrs);
            let kids = core::mem::take(&mut self.t.nodes[furthest].children);
            for k in kids { self.t.nodes[k].parent = None; self.append(ne, k); }
            self.append(furthest, ne);
            let old = self.afe_pos(fe).unwrap_or(fi);
            self.afe.remove(old);
            if old < bookmark { bookmark -= 1; }
            self.afe.insert(bookmark.min(self.afe.len()), Fmt::El(ne, fname.clone(), fattrs.clone()));
            if let Some(i) = self.open.iter().position(|&n| n == fe) { self.open.remove(i); }
            let fbp = self.open.iter().position(|&n| n == furthest).unwrap_or(self.open.len() - 1);
            self.open.insert(fbp + 1, ne);
        }
        false
    }

    // ───────── modos ─────────
    fn reset_mode(&mut self) {
        for i in (0..self.open.len()).rev() {
            let last = i == 0;
            let node = if last && self.context.is_some() { self.context.unwrap() } else { self.open[i] };
            if self.t.ns(node) != Some(Ns::Html) { if last { self.mode = Mode::InBody; return; } continue; }
            let m = match self.name(node) {
                "td" | "th" if !last => Mode::InCell,
                "tr" => Mode::InRow,
                "tbody" | "thead" | "tfoot" => Mode::InTableBody,
                "caption" => Mode::InCaption,
                "colgroup" => Mode::InColumnGroup,
                "table" => Mode::InTable,
                "template" => *self.tmpl.last().unwrap_or(&Mode::InTemplate),
                "head" if !last => Mode::InHead,
                "body" => Mode::InBody,
                "frameset" => Mode::InFrameset,
                "html" => if self.head.is_none() { Mode::BeforeHead } else { Mode::AfterHead },
                _ if last => Mode::InBody,
                _ => continue,
            };
            self.mode = m;
            return;
        }
        self.mode = Mode::InBody;
    }

    fn dispatch(&mut self, t: Token) {
        let foreign = match self.adjusted() {
            None => false,
            Some(n) => {
                let ns = self.t.ns(n);
                if ns == Some(Ns::Html) || matches!(t, Token::Eof) { false }
                else {
                    let mml_text = ns == Some(Ns::MathMl) && matches!(self.name(n), "mi" | "mo" | "mn" | "ms" | "mtext");
                    let html_ip = self.html_integration(n);
                    match &t {
                        Token::Start { name, .. } if mml_text && name != "mglyph" && name != "malignmark" => false,
                        Token::Char(_) if mml_text || html_ip => false,
                        Token::Start { name, .. } if ns == Some(Ns::MathMl) && self.name(n) == "annotation-xml" && name == "svg" => false,
                        Token::Start { .. } if html_ip => false,
                        _ => true,
                    }
                }
            }
        };
        if foreign { self.foreign(t) } else { self.step(self.mode, t) }
    }
    fn html_integration(&self, n: usize) -> bool {
        match self.t.ns(n) {
            Some(Ns::Svg) => matches!(self.name(n), "foreignObject" | "desc" | "title"),
            Some(Ns::MathMl) if self.name(n) == "annotation-xml" => self.t.attr(n, "encoding").is_some_and(|e| e.eq_ignore_ascii_case("text/html") || e.eq_ignore_ascii_case("application/xhtml+xml")),
            _ => false,
        }
    }

    fn foreign(&mut self, t: Token) {
        match t {
            Token::Char('\0') => { self.err(); self.insert_char('\u{FFFD}'); }
            Token::Char(c) => { if !is_ws(c) { self.frameset_ok = false; } self.insert_char(c); }
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, ref attrs, .. } if BREAKOUT.contains(&name.as_str()) || (name == "font" && attrs.iter().any(|a| matches!(a.name.as_str(), "color" | "face" | "size"))) => {
                self.err();
                while let Some(&n) = self.open.last() {
                    if self.t.ns(n) == Some(Ns::Html) || self.html_integration(n) || (self.t.ns(n) == Some(Ns::MathMl) && matches!(self.name(n), "mi" | "mo" | "mn" | "ms" | "mtext")) { break; }
                    self.open.pop();
                }
                self.step(self.mode, t);
            }
            Token::Start { name, attrs, self_closing } => {
                let ns = self.adjusted().and_then(|n| self.t.ns(n)).unwrap_or(Ns::Html);
                self.insert_el(ns, &name, &attrs);
                if self_closing { self.open.pop(); }
            }
            Token::End { ref name } if name == "br" || name == "p" => { self.err(); while self.open.last().is_some_and(|&n| self.t.ns(n) != Some(Ns::Html) && !self.html_integration(n)) { self.open.pop(); } self.step(self.mode, t); }
            Token::End { name } => {
                let mut i = self.open.len() - 1;
                if self.name(self.open[i]).to_ascii_lowercase() != name { self.err(); }
                loop {
                    if i == 0 { return; }
                    let n = self.open[i];
                    if self.name(n).to_ascii_lowercase() == name { self.open.truncate(i); return; }
                    i -= 1;
                    if self.t.ns(self.open[i]) == Some(Ns::Html) { self.step(self.mode, Token::End { name }); return; }
                }
            }
            Token::Eof => self.step(self.mode, Token::Eof),
        }
    }

    fn step(&mut self, mode: Mode, t: Token) {
        match mode {
            Mode::Initial => self.initial(t),
            Mode::BeforeHtml => self.before_html(t),
            Mode::BeforeHead => self.before_head(t),
            Mode::InHead => self.in_head(t),
            Mode::InHeadNoscript => self.in_head_noscript(t),
            Mode::AfterHead => self.after_head(t),
            Mode::InBody => self.in_body(t),
            Mode::Text => self.text(t),
            Mode::InTable => self.in_table(t),
            Mode::InTableText => self.in_table_text(t),
            Mode::InCaption => self.in_caption(t),
            Mode::InColumnGroup => self.in_column_group(t),
            Mode::InTableBody => self.in_table_body(t),
            Mode::InRow => self.in_row(t),
            Mode::InCell => self.in_cell(t),
            Mode::InTemplate => self.in_template(t),
            Mode::AfterBody => self.after_body(t),
            Mode::InFrameset => self.in_frameset(t),
            Mode::AfterFrameset => self.after_frameset(t),
            Mode::AfterAfterBody => self.after_after_body(t),
            Mode::AfterAfterFrameset => self.after_after_frameset(t),
        }
    }

    fn initial(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => {}
            Token::Comment(s) => self.insert_comment(s, Some(0)),
            Token::Doctype { name, public, system, force_quirks } => {
                let nm = name.clone().unwrap_or_default();
                if nm != "html" || public.is_some() || system.as_deref().is_some_and(|s| s != "about:legacy-compat") { self.err(); }
                let pubs = public.clone().unwrap_or_default().to_ascii_lowercase();
                let sys = system.clone();
                self.t.quirks = quirks_of(force_quirks, &nm, &pubs, sys.as_deref());
                let d = self.add(Kind::Doctype { name: nm, public: public.unwrap_or_default(), system: system.unwrap_or_default() });
                self.append(0, d);
                self.mode = Mode::BeforeHtml;
            }
            t => { self.err(); self.t.quirks = Quirks::Full; self.mode = Mode::BeforeHtml; self.step(Mode::BeforeHtml, t); }
        }
    }
    fn before_html(&mut self, t: Token) {
        match t {
            Token::Doctype { .. } => self.err(),
            Token::Comment(s) => self.insert_comment(s, Some(0)),
            Token::Char(c) if is_ws(c) => {}
            Token::Start { ref name, ref attrs, .. } if name == "html" => {
                let n = self.create(Ns::Html, "html", attrs);
                self.append(0, n); self.open.push(n); self.mode = Mode::BeforeHead;
            }
            Token::End { ref name } if !matches!(name.as_str(), "head" | "body" | "html" | "br") => self.err(),
            t => {
                let n = self.create(Ns::Html, "html", &[]);
                self.append(0, n); self.open.push(n); self.mode = Mode::BeforeHead;
                self.step(Mode::BeforeHead, t);
            }
        }
    }
    fn before_head(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => {}
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Start { ref name, ref attrs, .. } if name == "head" => { let h = self.insert_html("head", attrs); self.head = Some(h); self.mode = Mode::InHead; }
            Token::End { ref name } if !matches!(name.as_str(), "head" | "body" | "html" | "br") => self.err(),
            t => { let h = self.insert_html("head", &[]); self.head = Some(h); self.mode = Mode::InHead; self.step(Mode::InHead, t); }
        }
    }
    fn generic_text(&mut self, attrs: &[tokenizer::Attr], name: &str, st: State) {
        self.insert_html(name, attrs);
        self.tok.state = st;
        self.orig = self.mode;
        self.mode = Mode::Text;
    }
    fn in_head(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => self.insert_char(c),
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Start { ref name, ref attrs, .. } if matches!(name.as_str(), "base" | "basefont" | "bgsound" | "link" | "meta") => { self.insert_html(name, attrs); self.open.pop(); }
            Token::Start { ref name, ref attrs, .. } if name == "title" => self.generic_text(attrs, "title", State::RcData),
            Token::Start { ref name, ref attrs, .. } if (name == "noscript" && self.scripting) || name == "noframes" || name == "style" => { let n = name.clone(); self.generic_text(attrs, &n, State::RawText) }
            Token::Start { ref name, ref attrs, .. } if name == "noscript" => { self.insert_html("noscript", attrs); self.mode = Mode::InHeadNoscript; }
            Token::Start { ref name, ref attrs, .. } if name == "script" => self.generic_text(attrs, "script", State::ScriptData),
            Token::End { ref name } if name == "head" => { self.open.pop(); self.mode = Mode::AfterHead; }
            Token::Start { ref name, ref attrs, .. } if name == "template" => {
                self.insert_html("template", attrs);
                self.afe.push(Fmt::Marker);
                self.frameset_ok = false;
                self.mode = Mode::InTemplate;
                self.tmpl.push(Mode::InTemplate);
            }
            Token::End { ref name } if name == "template" => {
                if !self.open.iter().any(|&n| self.is(n, "template")) { self.err(); return; }
                self.gen_implied_all();
                if !self.cur_is("template") { self.err(); }
                self.pop_until("template");
                self.clear_afe_to_marker();
                self.tmpl.pop();
                self.reset_mode();
            }
            Token::Start { ref name, .. } if name == "head" => self.err(),
            Token::End { ref name } if !matches!(name.as_str(), "body" | "html" | "br") => self.err(),
            t => { self.open.pop(); self.mode = Mode::AfterHead; self.step(Mode::AfterHead, t); }
        }
    }
    fn in_head_noscript(&mut self, t: Token) {
        match t {
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::End { ref name } if name == "noscript" => { self.open.pop(); self.mode = Mode::InHead; }
            Token::Char(c) if is_ws(c) => self.in_head(t),
            Token::Comment(_) => self.in_head(t),
            Token::Start { ref name, .. } if matches!(name.as_str(), "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style") => self.in_head(t),
            Token::Start { ref name, .. } if matches!(name.as_str(), "head" | "noscript") => self.err(),
            Token::End { ref name } if name != "br" => self.err(),
            t => { self.err(); self.open.pop(); self.mode = Mode::InHead; self.step(Mode::InHead, t); }
        }
    }
    fn after_head(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => self.insert_char(c),
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Start { ref name, ref attrs, .. } if name == "body" => { self.insert_html("body", attrs); self.frameset_ok = false; self.mode = Mode::InBody; }
            Token::Start { ref name, ref attrs, .. } if name == "frameset" => { self.insert_html("frameset", attrs); self.mode = Mode::InFrameset; }
            Token::Start { ref name, .. } if matches!(name.as_str(), "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title") => {
                self.err();
                let h = self.head.unwrap_or(0);
                self.open.push(h);
                self.in_head(t);
                if let Some(i) = self.open.iter().rposition(|&n| n == h) { self.open.remove(i); }
            }
            Token::End { ref name } if name == "template" => self.in_head(t),
            Token::Start { ref name, .. } if name == "head" => self.err(),
            Token::End { ref name } if !matches!(name.as_str(), "body" | "html" | "br") => self.err(),
            t => { self.insert_html("body", &[]); self.mode = Mode::InBody; self.step(Mode::InBody, t); }
        }
    }

    fn in_body(&mut self, t: Token) {
        match t {
            Token::Char('\0') => self.err(),
            Token::Char(c) => { self.reconstruct_afe(); self.insert_char(c); if !is_ws(c) { self.frameset_ok = false; } }
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { name, attrs, self_closing } => self.body_start(name, attrs, self_closing),
            Token::End { name } => self.body_end(name),
            Token::Eof => {
                if !self.tmpl.is_empty() { self.in_template(Token::Eof); return; }
                self.done = true;
            }
        }
    }

    fn body_start(&mut self, name: String, attrs: Vec<tokenizer::Attr>, self_closing: bool) {
        let n = name.as_str();
        match n {
            "html" => { self.err(); if self.open.iter().any(|&x| self.is(x, "template")) { return; } let h = self.open[0]; self.add_missing_attrs(h, &attrs); }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title" => self.in_head(Token::Start { name, attrs, self_closing }),
            "body" => {
                self.err();
                if self.open.len() < 2 || !self.is(self.open[1], "body") || self.open.iter().any(|&x| self.is(x, "template")) { return; }
                self.frameset_ok = false;
                let b = self.open[1];
                self.add_missing_attrs(b, &attrs);
            }
            "frameset" => {
                self.err();
                if self.open.len() < 2 || !self.is(self.open[1], "body") || !self.frameset_ok { return; }
                let b = self.open[1];
                self.detach(b);
                self.open.truncate(1);
                self.insert_html("frameset", &attrs);
                self.mode = Mode::InFrameset;
            }
            "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "header"
            | "hgroup" | "main" | "menu" | "nav" | "ol" | "p" | "search" | "section" | "summary" | "ul" => { self.close_p_if(); self.insert_html(n, &attrs); }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.close_p_if();
                if self.cur_in(&["h1", "h2", "h3", "h4", "h5", "h6"]) { self.err(); self.open.pop(); }
                self.insert_html(n, &attrs);
            }
            "pre" | "listing" => { self.close_p_if(); self.insert_html(n, &attrs); self.ignore_lf = true; self.frameset_ok = false; }
            "form" => {
                let in_t = self.open.iter().any(|&x| self.is(x, "template"));
                if self.form.is_some() && !in_t { self.err(); return; }
                self.close_p_if();
                let f = self.insert_html("form", &attrs);
                if !in_t { self.form = Some(f); }
            }
            "li" | "dd" | "dt" => {
                self.frameset_ok = false;
                for i in (0..self.open.len()).rev() {
                    let node = self.open[i];
                    let nn = self.name(node);
                    let hit = if n == "li" { self.is(node, "li") } else { self.is(node, "dd") || self.is(node, "dt") };
                    if hit {
                        let nn = String::from(nn);
                        self.gen_implied(Some(&nn));
                        if !self.cur_is(&nn) { self.err(); }
                        self.pop_until(&nn);
                        break;
                    }
                    if self.special(node) && !(self.t.ns(node) == Some(Ns::Html) && matches!(nn, "address" | "div" | "p")) { break; }
                }
                self.close_p_if();
                self.insert_html(n, &attrs);
            }
            "plaintext" => { self.close_p_if(); self.insert_html(n, &attrs); self.tok.state = State::PlainText; }
            "button" => {
                if self.in_scope("button") { self.err(); self.gen_implied(None); self.pop_until("button"); }
                self.reconstruct_afe(); self.insert_html(n, &attrs); self.frameset_ok = false;
            }
            "a" => {
                let mut existing = None;
                for e in self.afe.iter().rev() { match e { Fmt::Marker => break, Fmt::El(x, nm, _) if nm == "a" => { existing = Some(*x); break; } _ => {} } }
                if let Some(x) = existing {
                    self.err();
                    self.adopt("a");
                    if let Some(i) = self.afe_pos(x) { self.afe.remove(i); }
                    if let Some(i) = self.open.iter().position(|&o| o == x) { self.open.remove(i); }
                }
                self.reconstruct_afe();
                let e = self.insert_html(n, &attrs);
                self.push_afe(e, n, &attrs);
            }
            "b" | "big" | "code" | "em" | "font" | "i" | "s" | "small" | "strike" | "strong" | "tt" | "u" => {
                self.reconstruct_afe();
                let e = self.insert_html(n, &attrs);
                self.push_afe(e, n, &attrs);
            }
            "nobr" => {
                self.reconstruct_afe();
                if self.in_scope("nobr") { self.err(); self.adopt("nobr"); self.reconstruct_afe(); }
                let e = self.insert_html(n, &attrs);
                self.push_afe(e, n, &attrs);
            }
            "applet" | "marquee" | "object" => { self.reconstruct_afe(); self.insert_html(n, &attrs); self.afe.push(Fmt::Marker); self.frameset_ok = false; }
            "table" => {
                if self.t.quirks != Quirks::Full { self.close_p_if(); }
                self.insert_html(n, &attrs);
                self.frameset_ok = false;
                self.mode = Mode::InTable;
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => { self.reconstruct_afe(); self.insert_html(n, &attrs); self.open.pop(); self.frameset_ok = false; }
            "input" => {
                if self.leave_select() { return; }
                self.reconstruct_afe(); self.insert_html(n, &attrs); self.open.pop();
                if !attrs.iter().any(|a| a.name == "type" && a.value.eq_ignore_ascii_case("hidden")) { self.frameset_ok = false; }
            }
            "param" | "source" | "track" => { self.insert_html(n, &attrs); self.open.pop(); }
            "hr" => {
                self.close_p_if();
                if self.in_scope("select") { self.gen_implied(None); if self.in_scope("option") || self.in_scope("optgroup") { self.err(); } }
                self.insert_html(n, &attrs); self.open.pop(); self.frameset_ok = false; }
            "image" => { self.err(); self.body_start(String::from("img"), attrs, self_closing); }
            "textarea" => { if self.in_scope("select") { self.err(); self.pop_until("select"); } self.insert_html(n, &attrs); self.ignore_lf = true; self.tok.state = State::RcData; self.orig = self.mode; self.frameset_ok = false; self.mode = Mode::Text; }
            "xmp" => { self.close_p_if(); self.reconstruct_afe(); self.frameset_ok = false; self.generic_text(&attrs, "xmp", State::RawText); }
            "iframe" => { self.frameset_ok = false; self.generic_text(&attrs, "iframe", State::RawText); }
            "noembed" => self.generic_text(&attrs, "noembed", State::RawText),
            "noscript" if self.scripting => self.generic_text(&attrs, "noscript", State::RawText),
            // `<select>` personalizável (especificação de 2025): sem modo próprio; o conteúdo é HTML comum
            "select" => {
                if self.context.is_some_and(|c| self.is(c, "select")) { self.err(); return; }
                if self.in_scope("select") { self.err(); self.pop_until("select"); return; }
                self.reconstruct_afe(); self.insert_html(n, &attrs); self.frameset_ok = false;
            }
            "option" => {
                if self.in_scope("select") { self.gen_implied(Some("optgroup")); if self.in_scope("option") { self.err(); } }
                else if self.cur_is("option") { self.open.pop(); }
                self.reconstruct_afe(); self.insert_html(n, &attrs);
            }
            "optgroup" => {
                if self.in_scope("select") { self.gen_implied(None); if self.in_scope("option") || self.in_scope("optgroup") { self.err(); } }
                else if self.cur_is("option") { self.open.pop(); }
                self.reconstruct_afe(); self.insert_html(n, &attrs);
            }
            "rb" | "rtc" => { if self.in_scope("ruby") { self.gen_implied(None); if !self.cur_is("ruby") { self.err(); } } self.insert_html(n, &attrs); }
            "rp" | "rt" => { if self.in_scope("ruby") { self.gen_implied(Some("rtc")); if !self.cur_is("rtc") && !self.cur_is("ruby") { self.err(); } } self.insert_html(n, &attrs); }
            "math" | "svg" => {
                self.reconstruct_afe();
                self.insert_el(if n == "math" { Ns::MathMl } else { Ns::Svg }, n, &attrs);
                if self_closing { self.open.pop(); }
            }
            "caption" | "col" | "colgroup" | "frame" | "head" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => self.err(),
            _ => { self.reconstruct_afe(); self.insert_html(n, &attrs); }
        }
    }

    fn body_end(&mut self, name: String) {
        let n = name.as_str();
        match n {
            "template" => self.in_head(Token::End { name }),
            "body" | "html" => {
                if !self.in_scope("body") { self.err(); return; }
                self.mode = Mode::AfterBody;
                if n == "html" { self.after_body(Token::End { name }); }
            }
            "address" | "article" | "aside" | "blockquote" | "button" | "center" | "details" | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure"
            | "footer" | "header" | "hgroup" | "listing" | "main" | "menu" | "nav" | "ol" | "pre" | "search" | "section" | "select" | "summary" | "ul" => {
                if !self.in_scope(n) { self.err(); return; }
                self.gen_implied(None);
                if !self.cur_is(n) { self.err(); }
                self.pop_until(n);
            }
            "form" => {
                if !self.open.iter().any(|&x| self.is(x, "template")) {
                    let node = self.form.take();
                    match node { Some(f) if self.in_scope_with(|_, x| x == f, &[], None) => {
                        self.gen_implied(None);
                        if self.cur() != f { self.err(); }
                        if let Some(i) = self.open.iter().position(|&x| x == f) { self.open.remove(i); }
                    } _ => self.err() }
                } else {
                    if !self.in_scope("form") { self.err(); return; }
                    self.gen_implied(None);
                    if !self.cur_is("form") { self.err(); }
                    self.pop_until("form");
                }
            }
            "p" => { if !self.in_button_scope("p") { self.err(); self.insert_html("p", &[]); } self.close_p(); }
            "li" => { if !self.in_list_scope("li") { self.err(); return; } self.gen_implied(Some("li")); if !self.cur_is("li") { self.err(); } self.pop_until("li"); }
            "dd" | "dt" => { if !self.in_scope(n) { self.err(); return; } self.gen_implied(Some(n)); if !self.cur_is(n) { self.err(); } self.pop_until(n); }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let hs = ["h1", "h2", "h3", "h4", "h5", "h6"];
                if !self.in_scope_any(&hs) { self.err(); return; }
                self.gen_implied(None);
                if !self.cur_is(n) { self.err(); }
                self.pop_until_any(&hs);
            }
            "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small" | "strike" | "strong" | "tt" | "u" => self.adopt(n),
            "applet" | "marquee" | "object" => {
                if !self.in_scope(n) { self.err(); return; }
                self.gen_implied(None);
                if !self.cur_is(n) { self.err(); }
                self.pop_until(n);
                self.clear_afe_to_marker();
            }
            "br" => { self.err(); self.body_start(String::from("br"), Vec::new(), false); }
            _ => self.any_other_end(n),
        }
    }
    /// `input`/`textarea` dentro de um `<select>`: fecham o select (no fragmento de contexto select, são ignorados).
    fn leave_select(&mut self) -> bool {
        if self.context.is_some_and(|c| self.is(c, "select")) { self.err(); return true; }
        if self.in_scope("select") { self.err(); self.pop_until("select"); }
        false
    }
    fn any_other_end(&mut self, n: &str) {
        for i in (0..self.open.len()).rev() {
            let node = self.open[i];
            if self.is(node, n) {
                self.gen_implied(Some(n));
                if self.cur() != node { self.err(); }
                self.open.truncate(i);
                return;
            }
            if self.special(node) { self.err(); return; }
        }
    }

    fn text(&mut self, t: Token) {
        match t {
            Token::Char(c) => self.insert_char(c),
            Token::Eof => { self.err(); self.open.pop(); self.mode = self.orig; self.step(self.orig, Token::Eof); }
            Token::End { .. } => { self.open.pop(); self.mode = self.orig; }
            _ => {}
        }
    }

    fn in_table(&mut self, t: Token) {
        match t {
            Token::Char(_) if self.cur_in(&["table", "tbody", "template", "tfoot", "thead", "tr"]) => {
                self.table_text.clear();
                self.orig = self.mode;
                self.mode = Mode::InTableText;
                self.in_table_text(t);
            }
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, ref attrs, .. } => match name.as_str() {
                "caption" => { self.clear_to_table(&["table", "template", "html"]); self.afe.push(Fmt::Marker); self.insert_html("caption", attrs); self.mode = Mode::InCaption; }
                "colgroup" => { self.clear_to_table(&["table", "template", "html"]); self.insert_html("colgroup", attrs); self.mode = Mode::InColumnGroup; }
                "col" => { self.clear_to_table(&["table", "template", "html"]); self.insert_html("colgroup", &[]); self.mode = Mode::InColumnGroup; self.in_column_group(t); }
                "tbody" | "tfoot" | "thead" => { self.clear_to_table(&["table", "template", "html"]); let nm = name.clone(); self.insert_html(&nm, attrs); self.mode = Mode::InTableBody; }
                "td" | "th" | "tr" => { self.clear_to_table(&["table", "template", "html"]); self.insert_html("tbody", &[]); self.mode = Mode::InTableBody; self.in_table_body(t); }
                "table" => {
                    self.err();
                    if !self.in_table_scope("table") { return; }
                    self.pop_until("table"); self.reset_mode(); self.step(self.mode, t);
                }
                "style" | "script" | "template" => self.in_head(t),
                "input" if attrs.iter().any(|a| a.name == "type" && a.value.eq_ignore_ascii_case("hidden")) => { self.err(); self.insert_html("input", attrs); self.open.pop(); }
                "form" => {
                    self.err();
                    if self.open.iter().any(|&x| self.is(x, "template")) || self.form.is_some() { return; }
                    let f = self.insert_html("form", attrs); self.form = Some(f); self.open.pop();
                }
                _ => { self.err(); self.foster = true; self.in_body(t); self.foster = false; }
            },
            Token::End { ref name } => match name.as_str() {
                "table" => { if !self.in_table_scope("table") { self.err(); return; } self.pop_until("table"); self.reset_mode(); }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => self.err(),
                "template" => self.in_head(t),
                _ => { self.err(); self.foster = true; self.in_body(t); self.foster = false; }
            },
            Token::Eof => self.in_body(t),
            Token::Char(_) => { self.err(); self.foster = true; self.in_body(t); self.foster = false; }
        }
    }
    fn in_table_text(&mut self, t: Token) {
        match t {
            Token::Char('\0') => self.err(),
            Token::Char(c) => self.table_text.push(c),
            t => {
                let chars = core::mem::take(&mut self.table_text);
                if chars.iter().any(|&c| !is_ws(c)) {
                    self.err();
                    self.foster = true;
                    for c in chars { self.in_body(Token::Char(c)); }
                    self.foster = false;
                } else { for c in chars { self.insert_char(c); } }
                self.mode = self.orig;
                self.step(self.mode, t);
            }
        }
    }
    fn in_caption(&mut self, t: Token) {
        let ends_caption = |b: &mut B| -> bool {
            if !b.in_table_scope("caption") { b.err(); return false; }
            b.gen_implied(None);
            if !b.cur_is("caption") { b.err(); }
            b.pop_until("caption"); b.clear_afe_to_marker(); b.mode = Mode::InTable; true
        };
        match &t {
            Token::End { name } if name == "caption" => { ends_caption(self); }
            Token::Start { name, .. } if matches!(name.as_str(), "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr") => { if ends_caption(self) { self.in_table(t); } }
            Token::End { name } if name == "table" => { if ends_caption(self) { self.in_table(t); } }
            Token::End { name } if matches!(name.as_str(), "body" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr") => self.err(),
            _ => self.in_body(t),
        }
    }
    fn in_column_group(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => self.insert_char(c),
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Start { ref name, ref attrs, .. } if name == "col" => { self.insert_html("col", attrs); self.open.pop(); }
            Token::End { ref name } if name == "colgroup" => { if !self.cur_is("colgroup") { self.err(); return; } self.open.pop(); self.mode = Mode::InTable; }
            Token::End { ref name } if name == "col" => self.err(),
            Token::Start { ref name, .. } | Token::End { ref name } if name == "template" => self.in_head(t),
            Token::Eof => self.in_body(t),
            t => { if !self.cur_is("colgroup") { self.err(); return; } self.open.pop(); self.mode = Mode::InTable; self.in_table(t); }
        }
    }
    fn in_table_body(&mut self, t: Token) {
        match &t {
            Token::Start { name, attrs, .. } if name == "tr" => { self.clear_to_table(&["tbody", "tfoot", "thead", "template", "html"]); let a = attrs.clone(); self.insert_html("tr", &a); self.mode = Mode::InRow; }
            Token::Start { name, .. } if name == "th" || name == "td" => { self.err(); self.clear_to_table(&["tbody", "tfoot", "thead", "template", "html"]); self.insert_html("tr", &[]); self.mode = Mode::InRow; self.in_row(t); }
            Token::End { name } if matches!(name.as_str(), "tbody" | "tfoot" | "thead") => {
                if !self.in_table_scope(name) { self.err(); return; }
                self.clear_to_table(&["tbody", "tfoot", "thead", "template", "html"]); self.open.pop(); self.mode = Mode::InTable;
            }
            Token::Start { name, .. } if matches!(name.as_str(), "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead") => self.table_body_exit(t),
            Token::End { name } if name == "table" => self.table_body_exit(t),
            Token::End { name } if matches!(name.as_str(), "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr") => self.err(),
            _ => self.in_table(t),
        }
    }
    fn table_body_exit(&mut self, t: Token) {
        if !self.in_table_scope_any(&["tbody", "thead", "tfoot"]) { self.err(); return; }
        self.clear_to_table(&["tbody", "tfoot", "thead", "template", "html"]); self.open.pop(); self.mode = Mode::InTable; self.in_table(t);
    }
    fn in_row(&mut self, t: Token) {
        match &t {
            Token::Start { name, attrs, .. } if name == "th" || name == "td" => {
                self.clear_to_table(&["tr", "template", "html"]);
                let (n, a) = (name.clone(), attrs.clone());
                self.insert_html(&n, &a); self.mode = Mode::InCell; self.afe.push(Fmt::Marker);
            }
            Token::End { name } if name == "tr" => { if !self.in_table_scope("tr") { self.err(); return; } self.clear_to_table(&["tr", "template", "html"]); self.open.pop(); self.mode = Mode::InTableBody; }
            Token::Start { name, .. } if matches!(name.as_str(), "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr") => self.row_exit(t),
            Token::End { name } if name == "table" => self.row_exit(t),
            Token::End { name } if matches!(name.as_str(), "tbody" | "tfoot" | "thead") => {
                if !self.in_table_scope(name) { self.err(); return; }
                if !self.in_table_scope("tr") { return; }
                self.clear_to_table(&["tr", "template", "html"]); self.open.pop(); self.mode = Mode::InTableBody; self.in_table_body(t);
            }
            Token::End { name } if matches!(name.as_str(), "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th") => self.err(),
            _ => self.in_table(t),
        }
    }
    fn row_exit(&mut self, t: Token) {
        if !self.in_table_scope("tr") { self.err(); return; }
        self.clear_to_table(&["tr", "template", "html"]); self.open.pop(); self.mode = Mode::InTableBody; self.in_table_body(t);
    }
    fn close_cell(&mut self) {
        self.gen_implied(None);
        if !self.cur_in(&["td", "th"]) { self.err(); }
        self.pop_until_any(&["td", "th"]);
        self.clear_afe_to_marker();
        self.mode = Mode::InRow;
    }
    fn in_cell(&mut self, t: Token) {
        match &t {
            Token::End { name } if name == "td" || name == "th" => {
                if !self.in_table_scope(name) { self.err(); return; }
                let n = name.clone();
                self.gen_implied(None);
                if !self.cur_is(&n) { self.err(); }
                self.pop_until(&n); self.clear_afe_to_marker(); self.mode = Mode::InRow;
            }
            Token::Start { name, .. } if matches!(name.as_str(), "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr") => {
                if !self.in_table_scope_any(&["td", "th"]) { self.err(); return; }
                self.close_cell(); self.in_row(t);
            }
            Token::End { name } if matches!(name.as_str(), "body" | "caption" | "col" | "colgroup" | "html") => self.err(),
            Token::End { name } if matches!(name.as_str(), "table" | "tbody" | "tfoot" | "thead" | "tr") => {
                if !self.in_table_scope(name) { self.err(); return; }
                self.close_cell(); self.in_row(t);
            }
            _ => self.in_body(t),
        }
    }
    fn in_template(&mut self, t: Token) {
        match &t {
            Token::Char(_) | Token::Comment(_) | Token::Doctype { .. } => self.in_body(t),
            Token::Start { name, .. } if matches!(name.as_str(), "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title") => self.in_head(t),
            Token::End { name } if name == "template" => self.in_head(t),
            Token::Start { name, .. } => {
                let m = match name.as_str() { "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => Mode::InTable, "col" => Mode::InColumnGroup, "tr" => Mode::InTableBody, "td" | "th" => Mode::InRow, _ => Mode::InBody };
                self.tmpl.pop(); self.tmpl.push(m); self.mode = m; self.step(m, t);
            }
            Token::End { .. } => self.err(),
            Token::Eof => {
                if !self.open.iter().any(|&n| self.is(n, "template")) { self.done = true; return; }
                self.err();
                self.pop_until("template"); self.clear_afe_to_marker(); self.tmpl.pop(); self.reset_mode(); self.step(self.mode, t);
            }
        }
    }
    fn after_body(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => self.in_body(t),
            Token::Comment(s) => { let h = self.open[0]; self.insert_comment(s, Some(h)); }
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::End { ref name } if name == "html" => { if self.context.is_some() { self.err(); return; } self.mode = Mode::AfterAfterBody; }
            Token::Eof => self.done = true,
            t => { self.err(); self.mode = Mode::InBody; self.in_body(t); }
        }
    }
    fn in_frameset(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => self.insert_char(c),
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Start { ref name, ref attrs, .. } if name == "frameset" => { self.insert_html("frameset", attrs); }
            Token::End { ref name } if name == "frameset" => {
                if self.open.len() == 1 { self.err(); return; }
                self.open.pop();
                if self.context.is_none() && !self.cur_is("frameset") { self.mode = Mode::AfterFrameset; }
            }
            Token::Start { ref name, ref attrs, .. } if name == "frame" => { self.insert_html("frame", attrs); self.open.pop(); }
            Token::Start { ref name, .. } if name == "noframes" => self.in_head(t),
            Token::Eof => { if self.open.len() != 1 { self.err(); } self.done = true; }
            _ => self.err(),
        }
    }
    fn after_frameset(&mut self, t: Token) {
        match t {
            Token::Char(c) if is_ws(c) => self.insert_char(c),
            Token::Comment(s) => self.insert_comment(s, None),
            Token::Doctype { .. } => self.err(),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::End { ref name } if name == "html" => self.mode = Mode::AfterAfterFrameset,
            Token::Start { ref name, .. } if name == "noframes" => self.in_head(t),
            Token::Eof => self.done = true,
            _ => self.err(),
        }
    }
    fn after_after_body(&mut self, t: Token) {
        match t {
            Token::Comment(s) => self.insert_comment(s, Some(0)),
            Token::Doctype { .. } => self.in_body(t),
            Token::Char(c) if is_ws(c) => self.in_body(t),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Eof => self.done = true,
            t => { self.err(); self.mode = Mode::InBody; self.in_body(t); }
        }
    }
    fn after_after_frameset(&mut self, t: Token) {
        match t {
            Token::Comment(s) => self.insert_comment(s, Some(0)),
            Token::Doctype { .. } => self.in_body(t),
            Token::Char(c) if is_ws(c) => self.in_body(t),
            Token::Start { ref name, .. } if name == "html" => self.in_body(t),
            Token::Eof => self.done = true,
            Token::Start { ref name, .. } if name == "noframes" => self.in_head(t),
            _ => self.err(),
        }
    }
}

/// Modo do documento pelo DOCTYPE (§13.2.6.4.1).
fn quirks_of(force: bool, name: &str, public: &str, system: Option<&str>) -> Quirks {
    const STARTS: &[&str] = &["+//silmaril//dtd html pro v0r11 19970101//", "-//as//dtd html 3.0 aswedit + extensions//", "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
        "-//ietf//dtd html 2.0 level 1//", "-//ietf//dtd html 2.0 level 2//", "-//ietf//dtd html 2.0 strict level 1//", "-//ietf//dtd html 2.0 strict level 2//",
        "-//ietf//dtd html 2.0 strict//", "-//ietf//dtd html 2.0//", "-//ietf//dtd html 2.1e//", "-//ietf//dtd html 3.0//", "-//ietf//dtd html 3.2 final//", "-//ietf//dtd html 3.2//",
        "-//ietf//dtd html 3//", "-//ietf//dtd html level 0//", "-//ietf//dtd html level 1//", "-//ietf//dtd html level 2//", "-//ietf//dtd html level 3//",
        "-//ietf//dtd html strict level 0//", "-//ietf//dtd html strict level 1//", "-//ietf//dtd html strict level 2//", "-//ietf//dtd html strict level 3//",
        "-//ietf//dtd html strict//", "-//ietf//dtd html//", "-//metrius//dtd metrius presentational//", "-//microsoft//dtd internet explorer 2.0 html strict//",
        "-//microsoft//dtd internet explorer 2.0 html//", "-//microsoft//dtd internet explorer 2.0 tables//", "-//microsoft//dtd internet explorer 3.0 html strict//",
        "-//microsoft//dtd internet explorer 3.0 html//", "-//microsoft//dtd internet explorer 3.0 tables//", "-//netscape comm. corp.//dtd html//",
        "-//netscape comm. corp.//dtd strict html//", "-//o'reilly and associates//dtd html 2.0//", "-//o'reilly and associates//dtd html extended 1.0//",
        "-//o'reilly and associates//dtd html extended relaxed 1.0//", "-//sq//dtd html 2.0 hotmetal + extensions//",
        "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//", "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
        "-//spyglass//dtd html 2.0 extended//", "-//sun microsystems corp.//dtd hotjava html//", "-//sun microsystems corp.//dtd hotjava strict html//",
        "-//w3c//dtd html 3 1995-03-24//", "-//w3c//dtd html 3.2 draft//", "-//w3c//dtd html 3.2 final//", "-//w3c//dtd html 3.2//", "-//w3c//dtd html 3.2s draft//",
        "-//w3c//dtd html 4.0 frameset//", "-//w3c//dtd html 4.0 transitional//", "-//w3c//dtd html experimental 19960712//", "-//w3c//dtd html experimental 970421//",
        "-//w3c//dtd w3 html//", "-//w3o//dtd w3 html 3.0//", "-//webtechs//dtd mozilla html 2.0//", "-//webtechs//dtd mozilla html//"];
    let sys = system.map(|s| s.to_ascii_lowercase());
    if force || name != "html" || matches!(public, "-//w3o//dtd w3 html strict 3.0//en//" | "-/w3c/dtd html 4.0 transitional/en" | "html")
        || sys.as_deref() == Some("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd") || STARTS.iter().any(|s| public.starts_with(s))
        || (system.is_none() && (public.starts_with("-//w3c//dtd html 4.01 frameset//") || public.starts_with("-//w3c//dtd html 4.01 transitional//"))) {
        return Quirks::Full;
    }
    if public.starts_with("-//w3c//dtd xhtml 1.0 frameset//") || public.starts_with("-//w3c//dtd xhtml 1.0 transitional//")
        || (system.is_some() && (public.starts_with("-//w3c//dtd html 4.01 frameset//") || public.starts_with("-//w3c//dtd html 4.01 transitional//"))) {
        return Quirks::Limited;
    }
    Quirks::No
}
