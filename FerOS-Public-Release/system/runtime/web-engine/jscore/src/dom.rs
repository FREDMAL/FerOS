//! DOM do navegador: árvore de nós montada a partir do HTML (com as regras de fechamento implícito mais comuns),
//! seletores CSS (`querySelector`), serialização de volta para HTML (o desenhista de páginas do Fer lê esse HTML)
//! e as ligações com o JavaScript: `document`, elementos, eventos, `window`, `location`, `localStorage`…
use crate::rt::*;
use crate::value::*;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

pub const DOC: u32 = 0;

#[derive(Clone, Debug)]
pub enum NodeKind { Document, Element { tag: String, attrs: Vec<(String, String)> }, Text(String), Comment(String), Fragment }

#[derive(Clone, Debug)]
pub struct Node { pub parent: Option<u32>, pub children: Vec<u32>, pub kind: NodeKind }

pub struct Dom { pub nodes: Vec<Node>, /// Mudou desde o último desenho.
    pub dirty: bool, /// `<template>` → fragmento do seu `.content` (criado no primeiro acesso)
    pub contents: Vec<(u32, u32)> }

/// O que o script pediu ao navegador (e o que o navegador informa ao script).
#[derive(Default, Clone)]
pub struct HostOut {
    pub alerts: Vec<String>,
    pub navigate: Option<String>,
    pub back: bool,
    pub reload: bool,
    pub title: Option<String>,
    pub url: String,
    pub epoch_ms: u64,
    pub tz_offset_min: i32,
    pub viewport: (u32, u32),
    pub cookies: Vec<(String, String)>,
    pub storage: Vec<(String, String)>,
    /// Elemento com foco (para `document.activeElement`).
    pub focus: Option<u32>,
    /// Pedidos de rede feitos pela página e ainda não entregues ao navegador.
    pub requests: Vec<FetchReq>,
    /// Pedidos em andamento: (id, promessa, endereço).
    pub pending: Vec<(u32, crate::value::Oid, String)>,
    pub next_req: u32,
}

/// Um `fetch`/XHR que o navegador deve fazer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchReq { pub id: u32, pub method: String, pub url: String, pub content_type: String, pub body: Vec<u8> }
/// Pedidos de rede em andamento por página e tamanho máximo do corpo enviado.
pub const MAX_PENDING_REQUESTS: usize = 64;
pub const MAX_REQUEST_BODY: usize = 4 << 20;

const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
const RAW: [&str; 6] = ["script", "style", "textarea", "title", "xmp", "noscript"];
const HEAD_TAGS: [&str; 7] = ["title", "meta", "link", "base", "style", "script", "noscript"];
/// Abrir um destes fecha um `<p>` aberto.
const CLOSES_P: [&str; 30] = ["address", "article", "aside", "blockquote", "details", "div", "dl", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "main", "menu", "nav", "ol", "p", "pre", "section", "table", "ul", "dd"];

impl Default for Dom { fn default() -> Self { Self::new() } }

impl Dom {
    pub fn new() -> Dom { Dom { nodes: vec![Node { parent: None, children: Vec::new(), kind: NodeKind::Document }], dirty: false, contents: Vec::new() } }

    pub fn add(&mut self, kind: NodeKind) -> u32 {
        self.nodes.push(Node { parent: None, children: Vec::new(), kind });
        self.nodes.len() as u32 - 1
    }
    pub fn tag(&self, n: u32) -> &str { match &self.nodes[n as usize].kind { NodeKind::Element { tag, .. } => tag, _ => "" } }
    pub fn is_element(&self, n: u32) -> bool { matches!(self.nodes[n as usize].kind, NodeKind::Element { .. }) }
    pub fn attr(&self, n: u32, k: &str) -> Option<&str> {
        match &self.nodes[n as usize].kind { NodeKind::Element { attrs, .. } => attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str()), _ => None }
    }
    pub fn set_attr(&mut self, n: u32, k: &str, v: &str) {
        if let NodeKind::Element { attrs, .. } = &mut self.nodes[n as usize].kind {
            match attrs.iter_mut().find(|a| a.0 == k) { Some(a) => a.1 = v.into(), None => attrs.push((k.into(), v.into())) }
            self.dirty = true;
        }
    }
    pub fn remove_attr(&mut self, n: u32, k: &str) {
        if let NodeKind::Element { attrs, .. } = &mut self.nodes[n as usize].kind { attrs.retain(|a| a.0 != k); self.dirty = true; }
    }
    pub fn detach(&mut self, n: u32) {
        if let Some(p) = self.nodes[n as usize].parent.take() { self.nodes[p as usize].children.retain(|c| *c != n); self.dirty = true; }
    }
    /// Põe `n` dentro de `p`, antes de `before` (ou no fim). Recusa criar ciclo.
    pub fn insert(&mut self, p: u32, n: u32, before: Option<u32>) -> bool {
        if n == p || self.contains(n, p) { return false; }
        if matches!(self.nodes[n as usize].kind, NodeKind::Fragment) {
            let kids = core::mem::take(&mut self.nodes[n as usize].children);
            for k in kids { self.nodes[k as usize].parent = None; self.insert(p, k, before); }
            return true;
        }
        self.detach(n);
        let pos = before.and_then(|b| self.nodes[p as usize].children.iter().position(|c| *c == b)).unwrap_or(self.nodes[p as usize].children.len());
        self.nodes[p as usize].children.insert(pos, n);
        self.nodes[n as usize].parent = Some(p);
        self.dirty = true;
        true
    }
    pub fn contains(&self, a: u32, mut b: u32) -> bool {
        loop { if a == b { return true; } match self.nodes[b as usize].parent { Some(p) => b = p, None => return false } }
    }
    pub fn element_children(&self, n: u32) -> Vec<u32> { self.nodes[n as usize].children.iter().copied().filter(|c| self.is_element(*c)).collect() }
    pub fn find_tag(&self, root: u32, tag: &str) -> Option<u32> { self.descendants(root).into_iter().find(|n| self.tag(*n) == tag) }
    /// Descendentes em ordem de documento (sem o próprio `root`).
    pub fn descendants(&self, root: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack: Vec<u32> = self.nodes[root as usize].children.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            out.push(n);
            for c in self.nodes[n as usize].children.iter().rev() { stack.push(*c); }
        }
        out
    }
    pub fn text_content(&self, n: u32) -> String {
        match &self.nodes[n as usize].kind {
            NodeKind::Text(t) | NodeKind::Comment(t) => t.clone(),
            _ => { let mut s = String::new(); for d in self.descendants(n) { if let NodeKind::Text(t) = &self.nodes[d as usize].kind { s.push_str(t); } } s }
        }
    }
    pub fn set_text(&mut self, n: u32, t: &str) {
        match &mut self.nodes[n as usize].kind {
            NodeKind::Text(x) | NodeKind::Comment(x) => { *x = t.into(); self.dirty = true; }
            _ => {
                for c in core::mem::take(&mut self.nodes[n as usize].children) { self.nodes[c as usize].parent = None; }
                if !t.is_empty() { let tn = self.add(NodeKind::Text(t.into())); self.insert(n, tn, None); }
                self.dirty = true;
            }
        }
    }
    pub fn by_id(&self, id: &str) -> Option<u32> { self.descendants(DOC).into_iter().find(|n| self.attr(*n, "id") == Some(id)) }
    pub fn body(&self) -> Option<u32> { self.find_tag(DOC, "body") }
    /// O elemento aparece? (está no documento e nem ele nem um ancestral tem `display:none`/`hidden`/é do `<head>`)
    pub fn rendered(&self, n: u32) -> bool {
        let mut x = Some(n);
        while let Some(e) = x {
            if e == DOC { return true; }
            if let NodeKind::Element { tag, .. } = &self.nodes[e as usize].kind {
                if matches!(tag.as_str(), "head" | "script" | "style" | "template" | "noscript" | "title" | "meta" | "link") { return false; }
                if self.attr(e, "hidden").is_some() { return false; }
                if let Some(st) = self.attr(e, "style") { if style_get(st, "display").trim() == "none" { return false; } }
                if tag == "input" && self.attr(e, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")) { return false; }
            }
            x = self.nodes[e as usize].parent;
        }
        false
    }
    /// Tamanho aproximado (sem layout): blocos ocupam a largura da janela, o resto ~8 px por letra; 20 px por linha.
    pub fn approx_size(&self, n: u32, vp: (u32, u32)) -> (f64, f64) {
        if !self.rendered(n) { return (0.0, 0.0); }
        let tag = self.tag(n);
        if matches!(tag, "html" | "body") { return (vp.0 as f64, vp.1 as f64); }
        let block = matches!(tag, "div" | "p" | "section" | "article" | "main" | "header" | "footer" | "nav" | "ul" | "ol" | "li" | "form" | "table" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "aside" | "figure" | "pre" | "blockquote");
        let chars = self.text_content(n).chars().count() as f64;
        let w = if block { vp.0 as f64 } else if matches!(tag, "img" | "video" | "canvas" | "iframe" | "input" | "button" | "select" | "textarea") { self.attr(n, "width").and_then(|v| v.parse().ok()).unwrap_or(150.0) } else { (chars * 8.0).clamp(0.0, vp.0 as f64) };
        let lines = if w > 0.0 { libm::ceil((chars * 8.0) / w).max(1.0) } else { 0.0 };
        let h = if matches!(tag, "img" | "video" | "canvas" | "iframe") { self.attr(n, "height").and_then(|v| v.parse().ok()).unwrap_or(100.0) } else if w == 0.0 && !block { 0.0 } else { lines * 20.0 };
        (w, h)
    }
    pub fn head(&self) -> Option<u32> { self.find_tag(DOC, "head") }
    pub fn html_el(&self) -> Option<u32> { self.find_tag(DOC, "html") }

    pub fn clone_node(&mut self, n: u32, deep: bool) -> u32 { self.clone_d(n, deep, 0) }
    fn clone_d(&mut self, n: u32, deep: bool, depth: usize) -> u32 {
        let kind = self.nodes[n as usize].kind.clone();
        let c = self.add(kind);
        if deep && depth < 600 { for k in self.nodes[n as usize].children.clone() { let kc = self.clone_d(k, true, depth + 1); self.insert(c, kc, None); } }
        // o conteúdo de um <template> vai junto
        if deep { if let Some(f) = self.contents.iter().find(|x| x.0 == n).map(|x| x.1) { let fc = self.clone_d(f, true, depth + 1); self.contents.push((c, fc)); } }
        c
    }

    // ───────────── HTML → árvore ─────────────

    /// Monta o documento inteiro.
    pub fn parse_document(&mut self, src: &str) {
        let html = self.add(NodeKind::Element { tag: "html".into(), attrs: Vec::new() });
        let head = self.add(NodeKind::Element { tag: "head".into(), attrs: Vec::new() });
        let body = self.add(NodeKind::Element { tag: "body".into(), attrs: Vec::new() });
        self.insert(DOC, html, None);
        self.insert(html, head, None);
        self.insert(html, body, None);
        self.parse_into(src, body, Some((html, head, body)));
        self.dirty = false;
    }

    /// Fragmento do `.content` de um `<template>` (os filhos saem da árvore e vão para ele, como no navegador).
    pub fn template_content(&mut self, n: u32) -> u32 {
        if let Some(c) = self.contents.iter().find(|c| c.0 == n) { return c.1; }
        let was = self.dirty;
        let f = self.add(NodeKind::Fragment);
        for c in self.nodes[n as usize].children.clone() { self.detach(c); self.insert(f, c, None); }
        self.contents.push((n, f));
        self.dirty = was;
        f
    }
    /// Lacra os `<template>` dentro de `root` (scripts não devem achar o conteúdo deles com querySelector).
    fn seal_templates(&mut self, root: u32) {
        let t: Vec<u32> = self.descendants(root).into_iter().filter(|x| self.tag(*x) == "template").collect();
        for n in t { self.template_content(n); }
    }

    /// Monta `src` como filhos de `parent` (innerHTML, document.write). `doc` = (html, head, body) no documento inteiro.
    pub fn parse_into(&mut self, src: &str, parent: u32, doc: Option<(u32, u32, u32)>) {
        self.parse_raw(src, parent, doc);
        self.seal_templates(parent);
    }
    fn parse_raw(&mut self, src: &str, parent: u32, doc: Option<(u32, u32, u32)>) {
        let b = src.as_bytes();
        let mut stack: Vec<u32> = vec![parent];
        let mut in_body = doc.is_none();
        let mut i = 0;
        let mut text = String::new();
        let flush = |dom: &mut Dom, stack: &Vec<u32>, text: &mut String, in_body: bool, doc: Option<(u32, u32, u32)>| {
            if text.is_empty() { return; }
            let t = core::mem::take(text);
            let mut target = *stack.last().unwrap();
            if !in_body { if t.trim().is_empty() { return; } if let Some((_, _, body)) = doc { target = body; } }
            // junta com o texto anterior
            if let Some(&last) = dom.nodes[target as usize].children.last() { if let NodeKind::Text(x) = &mut dom.nodes[last as usize].kind { x.push_str(&decode_entities(&t)); return; } }
            let n = dom.add(NodeKind::Text(decode_entities(&t)));
            dom.insert(target, n, None);
        };
        while i < b.len() {
            if b[i] == b'<' {
                if b[i..].starts_with(b"<!--") {
                    flush(self, &stack, &mut text, in_body, doc);
                    let end = find(b, i + 4, b"-->").unwrap_or(b.len());
                    let c = self.add(NodeKind::Comment(String::from_utf8_lossy(&b[i + 4..end]).into()));
                    let p = *stack.last().unwrap();
                    self.insert(p, c, None);
                    i = (end + 3).min(b.len());
                    continue;
                }
                if b.get(i + 1).is_some_and(|c| *c == b'!' || *c == b'?') {
                    flush(self, &stack, &mut text, in_body, doc);
                    i = find(b, i, b">").map_or(b.len(), |j| j + 1);
                    continue;
                }
                let closing = b.get(i + 1) == Some(&b'/');
                let ns = i + 1 + closing as usize;
                if !b.get(ns).is_some_and(|c| c.is_ascii_alphabetic()) { text.push('<'); i += 1; continue; }
                flush(self, &stack, &mut text, in_body, doc);
                // fim da tag respeitando aspas
                let mut j = ns;
                let mut q = 0u8;
                while j < b.len() { let c = b[j]; if q != 0 { if c == q { q = 0; } } else if c == b'"' || c == b'\'' { q = c; } else if c == b'>' { break; } j += 1; }
                let inner = String::from_utf8_lossy(&b[ns..j.min(b.len())]).into_owned();
                i = (j + 1).min(b.len());
                let name: String = inner.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':').collect::<String>().to_ascii_lowercase();
                if closing {
                    if let Some(pos) = stack.iter().rposition(|n| self.tag(*n) == name) { if pos > 0 { stack.truncate(pos); } }
                    else if name == "p" { let p = self.add(NodeKind::Element { tag: "p".into(), attrs: Vec::new() }); let top = *stack.last().unwrap(); self.insert(top, p, None); }
                    continue;
                }
                let attrs = parse_attrs(&inner[name.len()..]);
                let self_closing = inner.trim_end().ends_with('/');
                // html/head/body do documento: só junta atributos
                if let Some((html, head, body)) = doc {
                    match name.as_str() {
                        "html" => { for (k, v) in attrs { if self.attr(html, &k).is_none() { self.set_attr(html, &k, &v); } } continue; }
                        "head" => continue,
                        "body" => { in_body = true; stack = vec![body]; for (k, v) in attrs { if self.attr(body, &k).is_none() { self.set_attr(body, &k, &v); } } continue; }
                        _ => {}
                    }
                    if !in_body && !HEAD_TAGS.contains(&name.as_str()) { in_body = true; }
                    if !in_body && stack.len() == 1 { stack = vec![head]; }
                    if in_body && stack.first() == Some(&head) { stack = vec![body]; }
                }
                // fechamentos implícitos
                let top_tag = |dom: &Dom, s: &Vec<u32>| String::from(dom.tag(*s.last().unwrap()));
                if CLOSES_P.contains(&name.as_str()) { if let Some(pos) = stack.iter().rposition(|n| self.tag(*n) == "p") { if pos > 0 && !stack[pos..].iter().any(|n| matches!(self.tag(*n), "button" | "td" | "th" | "li")) { stack.truncate(pos); } } }
                match name.as_str() {
                    "li" => if let Some(pos) = stack.iter().rposition(|n| self.tag(*n) == "li") { if !stack[pos..].iter().any(|n| matches!(self.tag(*n), "ul" | "ol")) && pos > 0 { stack.truncate(pos); } },
                    "dt" | "dd" => if let Some(pos) = stack.iter().rposition(|n| matches!(self.tag(*n), "dt" | "dd")) { if pos > 0 { stack.truncate(pos); } },
                    "option" => if top_tag(self, &stack) == "option" { stack.pop(); },
                    "tr" => if let Some(pos) = stack.iter().rposition(|n| self.tag(*n) == "tr") { if !stack[pos..].iter().any(|n| self.tag(*n) == "table") && pos > 0 { stack.truncate(pos); } },
                    "td" | "th" => if let Some(pos) = stack.iter().rposition(|n| matches!(self.tag(*n), "td" | "th")) { if !stack[pos..].iter().any(|n| self.tag(*n) == "table") && pos > 0 { stack.truncate(pos); } },
                    "thead" | "tbody" | "tfoot" => if let Some(pos) = stack.iter().rposition(|n| matches!(self.tag(*n), "thead" | "tbody" | "tfoot")) { if pos > 0 { stack.truncate(pos); } },
                    "a" => if let Some(pos) = stack.iter().rposition(|n| self.tag(*n) == "a") { if pos > 0 { stack.truncate(pos); } },
                    _ => {}
                }
                let el = self.add(NodeKind::Element { tag: name.clone(), attrs });
                let top = *stack.last().unwrap();
                self.insert(top, el, None);
                if RAW.contains(&name.as_str()) {
                    let close = format!("</{name}");
                    let end = find_ci(b, i, close.as_bytes()).unwrap_or(b.len());
                    let raw = String::from_utf8_lossy(&b[i..end]).into_owned();
                    if !raw.is_empty() {
                        let t = if matches!(name.as_str(), "textarea" | "title") { decode_entities(&raw) } else { raw };
                        let tn = self.add(NodeKind::Text(t));
                        self.insert(el, tn, None);
                    }
                    i = find(b, end, b">").map_or(b.len(), |g| g + 1);
                    continue;
                }
                if !VOID.contains(&name.as_str()) && !self_closing && stack.len() < 512 { stack.push(el); }
            } else {
                let st = i;
                while i < b.len() && b[i] != b'<' { i += 1; }
                text.push_str(&String::from_utf8_lossy(&b[st..i]));
            }
        }
        flush(self, &stack, &mut text, in_body, doc);
        self.dirty = true;
    }

    // ───────────── árvore → HTML ─────────────

    /// HTML de `n` (com a própria tag se `outer`). `clicks` = nós com ouvinte de clique: viram links `fer-js:N`
    /// para o desenhista (que só sabe tocar em links).
    pub fn serialize(&self, n: u32, outer: bool, clicks: &[u32], out: &mut String) { self.ser(n, outer, clicks, out, 0) }
    fn ser(&self, n: u32, outer: bool, clicks: &[u32], out: &mut String, depth: usize) {
        // árvore montada por script pode ser funda demais para a pilha: o resto não é desenhado
        if depth > 600 { return; }
        let serialize = |n: u32, outer: bool, clicks: &[u32], out: &mut String| self.ser(n, outer, clicks, out, depth + 1);
        match &self.nodes[n as usize].kind {
            NodeKind::Text(t) => {
                let raw = self.nodes[n as usize].parent.is_some_and(|p| matches!(self.tag(p), "script" | "style" | "xmp" | "noscript"));
                if raw { out.push_str(t); } else { escape_text(t, out); }
            }
            NodeKind::Comment(c) => { out.push_str("<!--"); out.push_str(c); out.push_str("-->"); }
            NodeKind::Document | NodeKind::Fragment => for c in &self.nodes[n as usize].children { serialize(*c, true, clicks, out); },
            NodeKind::Element { tag, attrs } => {
                // campos e formulários levam o número do nó: o navegador liga o campo desenhado ao elemento
                let field = matches!(tag.as_str(), "input" | "button" | "textarea" | "select" | "form");
                let click = outer && !field && clicks.contains(&n);
                if outer {
                    if click && tag == "a" {
                        out.push_str("<a href=\"fer-js:"); out.push_str(&n.to_string()); out.push('"');
                        for (k, v) in attrs { if k != "href" { out.push(' '); out.push_str(k); out.push_str("=\""); escape_attr(v, out); out.push('"'); } }
                        out.push('>');
                    } else {
                        out.push('<'); out.push_str(tag);
                        for (k, v) in attrs { if k != "data-njs" { out.push(' '); out.push_str(k); out.push_str("=\""); escape_attr(v, out); out.push('"'); } }
                        if field { out.push_str(&format!(" data-njs=\"{n}\"")); }
                        out.push('>');
                        if click { out.push_str(&format!("<a href=\"fer-js:{n}\">")); }
                    }
                    if VOID.contains(&tag.as_str()) { return; }
                }
                for c in &self.nodes[n as usize].children { serialize(*c, true, clicks, out); }
                if outer {
                    if click && tag != "a" { out.push_str("</a>"); }
                    out.push_str("</"); out.push_str(tag); out.push('>');
                }
            }
        }
    }
    pub fn to_html(&self, clicks: &[u32]) -> String { let mut s = String::new(); s.push_str("<!DOCTYPE html>"); self.serialize(DOC, true, clicks, &mut s); s }

    // ───────────── seletores CSS ─────────────

    pub fn query_all(&self, root: u32, sel: &str, first_only: bool) -> Result<Vec<u32>, ()> {
        let groups = parse_selector(sel).ok_or(())?;
        let mut out = Vec::new();
        for n in self.descendants(root) {
            if !self.is_element(n) { continue; }
            if groups.iter().any(|g| self.matches_complex(n, g)) { out.push(n); if first_only { break; } }
        }
        Ok(out)
    }
    pub fn matches_sel(&self, n: u32, sel: &str) -> Result<bool, ()> {
        let groups = parse_selector(sel).ok_or(())?;
        Ok(groups.iter().any(|g| self.matches_complex(n, g)))
    }
    fn matches_complex(&self, n: u32, parts: &[(char, Compound)]) -> bool {
        // da direita para a esquerda; `parts[i].0` = combinador antes do composto i
        let Some(((_, last), rest)) = parts.split_last() else { return false };
        if !self.matches_compound(n, last) { return false; }
        self.match_left(n, rest, parts.last().map_or(' ', |p| p.0))
    }
    fn match_left(&self, n: u32, rest: &[(char, Compound)], comb: char) -> bool {
        let Some(((prev_comb, c), more)) = rest.split_last() else { return true };
        match comb {
            '>' => self.parent_el(n).is_some_and(|p| self.matches_compound(p, c) && self.match_left(p, more, *prev_comb)),
            '+' => self.prev_el(n).is_some_and(|p| self.matches_compound(p, c) && self.match_left(p, more, *prev_comb)),
            '~' => { let mut x = self.prev_el(n); while let Some(p) = x { if self.matches_compound(p, c) && self.match_left(p, more, *prev_comb) { return true; } x = self.prev_el(p); } false }
            _ => { let mut x = self.parent_el(n); while let Some(p) = x { if self.matches_compound(p, c) && self.match_left(p, more, *prev_comb) { return true; } x = self.parent_el(p); } false }
        }
    }
    fn parent_el(&self, n: u32) -> Option<u32> { self.nodes[n as usize].parent.filter(|p| self.is_element(*p)) }
    fn siblings(&self, n: u32) -> Vec<u32> { self.nodes[n as usize].parent.map(|p| self.element_children(p)).unwrap_or_default() }
    fn prev_el(&self, n: u32) -> Option<u32> { let s = self.siblings(n); let i = s.iter().position(|x| *x == n)?; if i == 0 { None } else { Some(s[i - 1]) } }
    fn matches_compound(&self, n: u32, c: &Compound) -> bool {
        if !self.is_element(n) { return false; }
        if let Some(t) = &c.tag { if t != "*" && self.tag(n) != t { return false; } }
        if let Some(id) = &c.id { if self.attr(n, "id") != Some(id) { return false; } }
        let cls = self.attr(n, "class").unwrap_or("");
        for k in &c.classes { if !cls.split_whitespace().any(|x| x == k) { return false; } }
        for (k, op, v) in &c.attrs {
            let Some(a) = self.attr(n, k) else { return false };
            let ok = match op.as_str() { "" => true, "=" => a == v, "~=" => a.split_whitespace().any(|x| x == v), "^=" => a.starts_with(v.as_str()), "$=" => a.ends_with(v.as_str()), "*=" => a.contains(v.as_str()), "|=" => a == v || a.starts_with(&format!("{v}-")), _ => false };
            if !ok { return false; }
        }
        for p in &c.pseudo {
            let ok = match p {
                Pseudo::FirstChild => self.siblings(n).first() == Some(&n),
                Pseudo::LastChild => self.siblings(n).last() == Some(&n),
                Pseudo::OnlyChild => self.siblings(n).len() == 1,
                Pseudo::NthChild(a, b, from_end) => { let s = self.siblings(n); let i = s.iter().position(|x| *x == n).unwrap_or(0); let idx = if *from_end { s.len() - i } else { i + 1 } as i32; nth(*a, *b, idx) }
                Pseudo::FirstOfType => self.siblings(n).into_iter().find(|x| self.tag(*x) == self.tag(n)) == Some(n),
                Pseudo::LastOfType => self.siblings(n).into_iter().filter(|x| self.tag(*x) == self.tag(n)).last() == Some(n),
                Pseudo::Not(inner) => !inner.iter().any(|g| self.matches_complex(n, g)),
                Pseudo::Checked => self.attr(n, "checked").is_some() || self.attr(n, "selected").is_some(),
                Pseudo::Disabled => self.attr(n, "disabled").is_some(),
                Pseudo::Enabled => self.attr(n, "disabled").is_none(),
                Pseudo::Empty => self.nodes[n as usize].children.is_empty(),
                Pseudo::Root => self.tag(n) == "html",
                Pseudo::Never => false,
                Pseudo::Always => true,
            };
            if !ok { return false; }
        }
        true
    }
}

fn nth(a: i32, b: i32, idx: i32) -> bool { if a == 0 { idx == b } else { (idx - b) % a == 0 && (idx - b) / a >= 0 } }

#[derive(Debug, Default, Clone)]
pub struct Compound { tag: Option<String>, id: Option<String>, classes: Vec<String>, attrs: Vec<(String, String, String)>, pseudo: Vec<Pseudo> }
#[derive(Debug, Clone)]
enum Pseudo { FirstChild, LastChild, OnlyChild, NthChild(i32, i32, bool), FirstOfType, LastOfType, Not(Vec<Vec<(char, Compound)>>), Checked, Disabled, Enabled, Empty, Root, Never, Always }

/// Lista de seletores (`a, b > c`): cada um é uma sequência (combinador, composto).
pub fn parse_selector(s: &str) -> Option<Vec<Vec<(char, Compound)>>> {
    let mut groups = Vec::new();
    for part in split_top(s, ',') {
        let part = part.trim();
        if part.is_empty() { return None; }
        let c: Vec<char> = part.chars().collect();
        let mut i = 0;
        let mut seq = Vec::new();
        let mut comb = ' ';
        while i < c.len() {
            while i < c.len() && c[i].is_whitespace() { i += 1; }
            if i >= c.len() { break; }
            if matches!(c[i], '>' | '+' | '~') { comb = c[i]; i += 1; continue; }
            let (cp, ni) = parse_compound(&c, i)?;
            if ni == i { return None; }
            seq.push((comb, cp));
            comb = ' ';
            i = ni;
        }
        if seq.is_empty() { return None; }
        groups.push(seq);
    }
    Some(groups)
}
fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for ch in s.chars() { match ch { '(' | '[' => depth += 1, ')' | ']' => depth -= 1, _ => {} } if ch == sep && depth == 0 { out.push(core::mem::take(&mut cur)); } else { cur.push(ch); } }
    out.push(cur);
    out
}
fn ident(c: &[char], mut i: usize) -> (String, usize) {
    let mut s = String::new();
    while i < c.len() && (c[i].is_alphanumeric() || c[i] == '-' || c[i] == '_' || c[i] == '\\' || (c[i] as u32) > 127) {
        if c[i] == '\\' && i + 1 < c.len() { s.push(c[i + 1]); i += 2; continue; }
        s.push(c[i]); i += 1;
    }
    (s, i)
}
fn parse_compound(c: &[char], mut i: usize) -> Option<(Compound, usize)> {
    let mut cp = Compound::default();
    if i < c.len() && (c[i] == '*' || c[i].is_alphabetic()) {
        if c[i] == '*' { cp.tag = Some("*".into()); i += 1; } else { let (t, ni) = ident(c, i); cp.tag = Some(t.to_ascii_lowercase()); i = ni; }
    }
    while i < c.len() {
        match c[i] {
            '#' => { let (t, ni) = ident(c, i + 1); cp.id = Some(t); i = ni; }
            '.' => { let (t, ni) = ident(c, i + 1); cp.classes.push(t); i = ni; }
            '[' => {
                let end = c[i..].iter().position(|x| *x == ']')? + i;
                let inner: String = c[i + 1..end].iter().collect();
                let ops = ["~=", "^=", "$=", "*=", "|=", "="];
                let (k, op, v) = match ops.iter().find_map(|o| inner.find(o).map(|p| (p, *o))) {
                    Some((p, o)) => { let v = inner[p + o.len()..].trim().trim_end_matches(" i").trim_matches(|c| c == '"' || c == '\''); (inner[..p].trim().to_ascii_lowercase(), o.to_string(), v.to_string()) }
                    None => (inner.trim().to_ascii_lowercase(), String::new(), String::new()),
                };
                cp.attrs.push((k, op, v));
                i = end + 1;
            }
            ':' => {
                let mut j = i + 1;
                if j < c.len() && c[j] == ':' { j += 1; }
                let (name, ni) = ident(c, j);
                let mut arg = String::new();
                let mut k = ni;
                if k < c.len() && c[k] == '(' {
                    let mut depth = 0;
                    let st = k + 1;
                    while k < c.len() { if c[k] == '(' { depth += 1; } if c[k] == ')' { depth -= 1; if depth == 0 { break; } } k += 1; }
                    arg = c[st..k.min(c.len())].iter().collect();
                    k += 1;
                }
                let p = match name.as_str() {
                    "first-child" => Pseudo::FirstChild, "last-child" => Pseudo::LastChild, "only-child" => Pseudo::OnlyChild,
                    "first-of-type" => Pseudo::FirstOfType, "last-of-type" => Pseudo::LastOfType,
                    "nth-child" | "nth-last-child" => { let (a, b) = parse_nth(&arg)?; Pseudo::NthChild(a, b, name == "nth-last-child") }
                    "not" => Pseudo::Not(parse_selector(&arg)?),
                    "is" | "where" => { let inner = parse_selector(&arg)?; Pseudo::Not(vec![vec![(' ', Compound { pseudo: vec![Pseudo::Not(inner)], ..Default::default() })]]) }
                    "checked" | "selected" => Pseudo::Checked, "disabled" => Pseudo::Disabled, "enabled" => Pseudo::Enabled, "empty" => Pseudo::Empty, "root" => Pseudo::Root,
                    "hover" | "focus" | "active" | "visited" | "focus-within" | "focus-visible" | "target" | "before" | "after" | "placeholder" | "selection" => Pseudo::Never,
                    "link" | "any-link" | "scope" => Pseudo::Always,
                    _ => Pseudo::Never,
                };
                cp.pseudo.push(p);
                i = k;
            }
            _ => break,
        }
    }
    Some((cp, i))
}
fn parse_nth(s: &str) -> Option<(i32, i32)> {
    let s = s.trim().to_ascii_lowercase().replace(' ', "");
    match s.as_str() { "odd" => return Some((2, 1)), "even" => return Some((2, 0)), _ => {} }
    if let Some(p) = s.find('n') {
        let a = match &s[..p] { "" | "+" => 1, "-" => -1, x => x.parse().ok()? };
        let b = if p + 1 < s.len() { s[p + 1..].parse().ok()? } else { 0 };
        Some((a, b))
    } else { Some((0, s.parse().ok()?)) }
}

// ───────────── utilidades de texto ─────────────

fn find(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> { if from > b.len() { return None; } b[from..].windows(pat.len()).position(|w| w == pat).map(|p| p + from) }
fn find_ci(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> { if from > b.len() || pat.len() > b.len() { return None; } (from..=b.len() - pat.len()).find(|&i| b[i..i + pat.len()].iter().zip(pat).all(|(x, y)| x.to_ascii_lowercase() == *y)) }

pub fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let c: Vec<char> = s.chars().collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        while i < c.len() && (c[i].is_whitespace() || c[i] == '/') { i += 1; }
        let st = i;
        while i < c.len() && !c[i].is_whitespace() && c[i] != '=' && c[i] != '>' && c[i] != '/' { i += 1; }
        if st == i { i += 1; continue; }
        let name: String = c[st..i].iter().collect::<String>().to_ascii_lowercase();
        while i < c.len() && c[i].is_whitespace() { i += 1; }
        let mut val = String::new();
        if i < c.len() && c[i] == '=' {
            i += 1;
            while i < c.len() && c[i].is_whitespace() { i += 1; }
            if i < c.len() && (c[i] == '"' || c[i] == '\'') { let q = c[i]; i += 1; let vs = i; while i < c.len() && c[i] != q { i += 1; } val = c[vs..i].iter().collect(); i += 1; }
            else { let vs = i; while i < c.len() && !c[i].is_whitespace() { i += 1; } val = c[vs..i].iter().collect(); }
        }
        if !out.iter().any(|a| a.0 == name) { out.push((name, decode_entities(&val))); }
    }
    out
}

pub fn escape_text(t: &str, out: &mut String) { for c in t.chars() { match c { '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"), c => out.push(c) } } }
pub fn escape_attr(t: &str, out: &mut String) { for c in t.chars() { match c { '&' => out.push_str("&amp;"), '"' => out.push_str("&quot;"), '<' => out.push_str("&lt;"), c => out.push(c) } } }

const ENTITIES: [(&str, char); 46] = [
    ("amp", '&'), ("lt", '<'), ("gt", '>'), ("quot", '"'), ("apos", '\''), ("nbsp", '\u{a0}'), ("copy", '©'), ("reg", '®'), ("trade", '™'),
    ("hellip", '…'), ("mdash", '—'), ("ndash", '–'), ("laquo", '«'), ("raquo", '»'), ("ldquo", '“'), ("rdquo", '”'), ("lsquo", '‘'), ("rsquo", '’'),
    ("bull", '•'), ("middot", '·'), ("deg", '°'), ("times", '×'), ("divide", '÷'), ("euro", '€'), ("pound", '£'), ("cent", '¢'), ("sect", '§'),
    ("aacute", 'á'), ("eacute", 'é'), ("iacute", 'í'), ("oacute", 'ó'), ("uacute", 'ú'), ("atilde", 'ã'), ("otilde", 'õ'), ("ccedil", 'ç'), ("acirc", 'â'),
    ("ecirc", 'ê'), ("ocirc", 'ô'), ("agrave", 'à'), ("Aacute", 'Á'), ("Eacute", 'É'), ("Ccedil", 'Ç'), ("Atilde", 'Ã'), ("uuml", 'ü'), ("larr", '←'), ("rarr", '→'),
];

pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') { return s.into(); }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let end = rest.find(';').filter(|e| *e <= 12);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            if let Some(n) = name.strip_prefix('#') {
                let v = if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok() } else { n.parse().ok() };
                v.and_then(char::from_u32).map(|c| (c, e))
            } else { ENTITIES.iter().find(|x| x.0 == name).map(|x| (x.1, e)) }
        });
        match decoded { Some((c, e)) => { out.push(c); rest = &rest[e + 1..]; } None => { out.push('&'); rest = &rest[1..]; } }
    }
    out.push_str(rest);
    out
}

fn kebab(s: &str) -> String { let mut o = String::new(); for c in s.chars() { if c.is_ascii_uppercase() { o.push('-'); o.push(c.to_ascii_lowercase()); } else { o.push(c); } } if o.starts_with("webkit-") || o.starts_with("moz-") || o.starts_with("ms-") { o.insert(0, '-'); } o }
#[allow(dead_code)]
fn camel(s: &str) -> String { let mut o = String::new(); let mut up = false; for c in s.trim_start_matches('-').chars() { if c == '-' { up = true; } else if up { o.push(c.to_ascii_uppercase()); up = false; } else { o.push(c); } } o }
pub fn style_get(style: &str, prop: &str) -> String {
    for decl in style.split(';') { if let Some((k, v)) = decl.split_once(':') { if k.trim().eq_ignore_ascii_case(prop) { return v.trim().into(); } } }
    String::new()
}
pub fn style_set(style: &str, prop: &str, val: &str) -> String {
    let mut decls: Vec<(String, String)> = style.split(';').filter_map(|d| d.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))).filter(|(k, _)| !k.is_empty()).collect();
    match decls.iter_mut().find(|d| d.0 == prop) { Some(d) => d.1 = val.into(), None => decls.push((prop.into(), val.into())) }
    decls.retain(|d| !d.1.is_empty());
    decls.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("; ")
}

// ───────────────────────── ligações com o JavaScript ─────────────────────────

/// Bits altos do índice num `Kind::Node`: o objeto é o `style`, o `classList` ou o `dataset` do nó.
const F_STYLE: u32 = 1 << 31;
const F_CLASSLIST: u32 = 1 << 30;
const F_DATASET: u32 = 1 << 29;
const F_MASK: u32 = F_STYLE | F_CLASSLIST | F_DATASET;

fn arg(a: &[Value], i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Undef) }

impl Rt {
    /// Objeto JS do nó `n` (sempre o mesmo para o mesmo nó).
    pub fn node_value(&mut self, n: u32) -> Value {
        if (n & F_MASK) == 0 {
            if let Some(Some(o)) = self.node_objs.get(n as usize) { return Value::Obj(*o); }
        }
        let proto = if n & F_STYLE != 0 { self.protos.style } else if n & (F_CLASSLIST | F_DATASET) != 0 { self.protos.class_list } else {
            match self.dom.nodes[n as usize].kind { NodeKind::Document => self.protos.document, NodeKind::Element { .. } => self.protos.element, _ => self.protos.node }
        };
        let o = self.alloc(Obj { proto, props: Props::default(), kind: Kind::Node(n), extensible: true, class: "HTMLElement" });
        if (n & F_MASK) == 0 {
            if self.node_objs.len() <= n as usize { self.node_objs.resize(n as usize + 1, None); }
            self.node_objs[n as usize] = Some(o);
        }
        Value::Obj(o)
    }
    pub fn node_of(&self, v: &Value) -> Option<u32> { if let Value::Obj(o) = v { if let Kind::Node(n) = self.obj(*o).kind { if n & F_MASK == 0 { return Some(n); } } } None }
    fn nodes_array(&mut self, v: Vec<u32>) -> Res { let items: Vec<Value> = v.into_iter().map(|n| self.node_value(n)).collect(); self.new_array(items) }
    fn opt_node(&mut self, n: Option<u32>) -> Value { match n { Some(n) => self.node_value(n), None => Value::Null } }
}

/// Valor de um nó (texto, ou um nó novo) para appendChild/append/innerHTML.
fn to_node(rt: &mut Rt, v: &Value) -> Res<u32> {
    if let Some(n) = rt.node_of(v) { return Ok(n); }
    let t = rt.to_str(v)?;
    Ok(rt.dom.add(NodeKind::Text(t.to_string())))
}

/// Propriedades "vivas" de um nó (lidas do DOM). `None` = não é do DOM: segue a busca normal.
pub fn node_get(rt: &mut Rt, n: u32, k: &str) -> Option<Res> {
    if n & F_STYLE != 0 {
        let el = n & !F_MASK;
        let style = rt.dom.attr(el, "style").unwrap_or("").to_string();
        return Some(Ok(match k {
            "cssText" => Value::Str(Rc::from(style.as_str())),
            "getPropertyValue" | "setProperty" | "removeProperty" => return None,
            "length" => Value::Num(style.split(';').filter(|d| d.contains(':')).count() as f64),
            _ => Value::Str(Rc::from(style_get(&style, &kebab(k)).as_str())),
        }));
    }
    if n & F_DATASET != 0 {
        let el = n & !F_MASK;
        return rt.dom.attr(el, &format!("data-{}", kebab(k))).map(|v| Ok(Value::Str(Rc::from(v))));
    }
    if n & F_CLASSLIST != 0 {
        let el = n & !F_MASK;
        let cls = rt.dom.attr(el, "class").unwrap_or("").to_string();
        let list: Vec<&str> = cls.split_whitespace().collect();
        if k == "length" { return Some(Ok(Value::Num(list.len() as f64))); }
        if k == "value" { return Some(Ok(Value::Str(Rc::from(cls.as_str())))); }
        if let Some(i) = array_index(k) { return Some(Ok(list.get(i).map(|s| Value::str(s)).unwrap_or(Value::Undef))); }
        return None;
    }
    let dom = &rt.dom;
    let is_el = dom.is_element(n);
    let is_doc = matches!(dom.nodes[n as usize].kind, NodeKind::Document);
    let tag = dom.tag(n).to_string();
    let r: Value = match k {
        "nodeType" => Value::Num(match dom.nodes[n as usize].kind { NodeKind::Element { .. } => 1.0, NodeKind::Text(_) => 3.0, NodeKind::Comment(_) => 8.0, NodeKind::Document => 9.0, NodeKind::Fragment => 11.0 }),
        "nodeName" | "tagName" if is_el => Value::Str(Rc::from(tag.to_ascii_uppercase().as_str())),
        "nodeName" => Value::str(match dom.nodes[n as usize].kind { NodeKind::Text(_) => "#text", NodeKind::Comment(_) => "#comment", NodeKind::Document => "#document", _ => "#document-fragment" }),
        "localName" if is_el => Value::Str(Rc::from(tag.as_str())),
        "id" if is_el => Value::str(dom.attr(n, "id").unwrap_or("")),
        "className" if is_el => Value::str(dom.attr(n, "class").unwrap_or("")),
        "textContent" | "innerText" => if matches!(dom.nodes[n as usize].kind, NodeKind::Document) { Value::Null } else { Value::Str(Rc::from(dom.text_content(n).as_str())) },
        "nodeValue" | "data" => match &dom.nodes[n as usize].kind { NodeKind::Text(t) | NodeKind::Comment(t) => Value::Str(Rc::from(t.as_str())), _ => Value::Null },
        "innerHTML" => { let mut s = String::new(); dom.serialize(n, false, &[], &mut s); Value::Str(Rc::from(s.as_str())) }
        "outerHTML" => { let mut s = String::new(); dom.serialize(n, true, &[], &mut s); Value::Str(Rc::from(s.as_str())) }
        "parentNode" => { let p = dom.nodes[n as usize].parent; return Some(Ok(rt.opt_node(p))); }
        "parentElement" => { let p = dom.nodes[n as usize].parent.filter(|p| rt.dom.is_element(*p)); return Some(Ok(rt.opt_node(p))); }
        "childNodes" => { let c = dom.nodes[n as usize].children.clone(); return Some(rt.nodes_array(c)); }
        "children" => { let c = dom.element_children(n); return Some(rt.nodes_array(c)); }
        "childElementCount" => Value::Num(dom.element_children(n).len() as f64),
        "firstChild" => { let c = dom.nodes[n as usize].children.first().copied(); return Some(Ok(rt.opt_node(c))); }
        "lastChild" => { let c = dom.nodes[n as usize].children.last().copied(); return Some(Ok(rt.opt_node(c))); }
        "firstElementChild" => { let c = dom.element_children(n).first().copied(); return Some(Ok(rt.opt_node(c))); }
        "lastElementChild" => { let c = dom.element_children(n).last().copied(); return Some(Ok(rt.opt_node(c))); }
        "nextSibling" | "previousSibling" | "nextElementSibling" | "previousElementSibling" => {
            let sib: Vec<u32> = match dom.nodes[n as usize].parent { Some(p) => if k.contains("Element") { dom.element_children(p) } else { dom.nodes[p as usize].children.clone() }, None => Vec::new() };
            let i = sib.iter().position(|x| *x == n);
            let r = i.and_then(|i| if k.starts_with("next") { sib.get(i + 1).copied() } else if i > 0 { sib.get(i - 1).copied() } else { None });
            return Some(Ok(rt.opt_node(r)));
        }
        "ownerDocument" => return Some(Ok(rt.node_value(DOC))),
        "isConnected" => Value::Bool(dom.contains(DOC, n)),
        "style" if is_el => return Some(Ok(rt.node_value(n | F_STYLE))),
        "classList" if is_el => return Some(Ok(rt.node_value(n | F_CLASSLIST))),
        "dataset" if is_el => return Some(Ok(rt.node_value(n | F_DATASET))),
        "value" if is_el => {
            if tag == "textarea" { Value::Str(Rc::from(dom.text_content(n).as_str())) }
            else if tag == "select" { let opts: Vec<u32> = dom.descendants(n).into_iter().filter(|x| dom.tag(*x) == "option").collect(); let sel = opts.iter().find(|o| dom.attr(**o, "selected").is_some()).or(opts.first()).copied(); match sel { Some(o) => Value::Str(Rc::from(dom.attr(o, "value").map(String::from).unwrap_or_else(|| dom.text_content(o)).as_str())), None => Value::str("") } }
            else { Value::str(dom.attr(n, "value").unwrap_or(if tag == "option" { "" } else { "" })) }
        }
        "checked" | "disabled" | "hidden" | "selected" | "required" | "readOnly" | "multiple" | "defer" | "async" if is_el => Value::Bool(dom.attr(n, &k.to_ascii_lowercase()).is_some()),
        "href" | "src" | "action" if is_el => match dom.attr(n, k) { Some(v) => Value::Str(Rc::from(crate::page::resolve_url(&rt.host.url, v).as_str())), None => Value::str("") },
        "type" | "name" | "placeholder" | "title" | "alt" | "rel" | "target" | "lang" | "dir" | "method" | "role" if is_el => Value::str(dom.attr(n, k).unwrap_or(if k == "type" && tag == "input" { "text" } else { "" })),
        "htmlFor" if is_el => Value::str(dom.attr(n, "for").unwrap_or("")),
        "tabIndex" if is_el => Value::Num(dom.attr(n, "tabindex").and_then(|v| v.parse().ok()).unwrap_or(-1.0)),
        "offsetWidth" | "clientWidth" | "scrollWidth" | "offsetHeight" | "clientHeight" | "scrollHeight" => {
            // sem layout de verdade: tamanho aproximado, mas ZERO para o que não aparece (scripts testam visibilidade assim)
            let (w, h) = dom.approx_size(n, rt.host.viewport);
            Value::Num(if k.contains("Width") { w } else { h })
        }
        "offsetTop" | "offsetLeft" | "scrollTop" | "scrollLeft" | "clientTop" | "clientLeft" => Value::Num(0.0),
        "offsetParent" => { let p = if dom.rendered(n) && tag != "body" { dom.body() } else { None }; return Some(Ok(rt.opt_node(p))); }
        "attributes" if is_el => {
            let list: Vec<(String, String)> = match &dom.nodes[n as usize].kind { NodeKind::Element { attrs, .. } => attrs.clone(), _ => Vec::new() };
            let mut items = Vec::new();
            for (k, v) in list {
                let o = match rt.new_object() { Ok(o) => o, Err(e) => return Some(Err(e)) };
                for (p, x) in [("name", &k), ("nodeName", &k), ("localName", &k), ("value", &v), ("nodeValue", &v)] { rt.define(o, p, Value::Str(Rc::from(x.as_str())), true); }
                rt.define(o, "specified", Value::Bool(true), true);
                items.push((k, Value::Obj(o)));
            }
            let arr = match rt.new_array(items.iter().map(|x| x.1.clone()).collect()) { Ok(a) => a, Err(e) => return Some(Err(e)) };
            if let Value::Obj(ao) = &arr { for (k, v) in items { if crate::value::array_index(&k).is_none() && k != "length" { rt.define(*ao, &k, v, false); } } }
            return Some(Ok(arr));
        }
        "length" if tag == "form" || tag == "select" => Value::Num(dom.descendants(n).into_iter().filter(|x| matches!(dom.tag(*x), "input" | "select" | "textarea" | "button" | "option")).count() as f64),
        "options" if tag == "select" => { let o: Vec<u32> = dom.descendants(n).into_iter().filter(|x| dom.tag(*x) == "option").collect(); return Some(rt.nodes_array(o)); }
        "selectedIndex" if tag == "select" => { let o: Vec<u32> = dom.descendants(n).into_iter().filter(|x| dom.tag(*x) == "option").collect(); Value::Num(o.iter().position(|x| dom.attr(*x, "selected").is_some()).map_or(if o.is_empty() { -1.0 } else { 0.0 }, |i| i as f64)) }
        "elements" if tag == "form" => { let o: Vec<u32> = dom.descendants(n).into_iter().filter(|x| matches!(dom.tag(*x), "input" | "select" | "textarea" | "button")).collect(); return Some(rt.nodes_array(o)); }
        "form" if is_el => { let mut p = dom.nodes[n as usize].parent; while let Some(x) = p { if dom.tag(x) == "form" { break; } p = dom.nodes[x as usize].parent; } return Some(Ok(rt.opt_node(p))); }
        // document
        "documentElement" if is_doc => { let h = dom.find_tag(n, "html"); return Some(Ok(rt.opt_node(h))); }
        "body" if is_doc => { let b = dom.find_tag(n, "body"); return Some(Ok(rt.opt_node(b))); }
        "head" if is_doc => { let h = dom.find_tag(n, "head"); return Some(Ok(rt.opt_node(h))); }
        "content" if tag == "template" => {
            // os filhos do <template> passam para um fragmento (o `.content`), como no navegador
            let f = rt.dom.template_content(n);
            return Some(Ok(rt.node_value(f)));
        }
        "implementation" if is_doc => {
            // document.implementation.createHTMLDocument(título): documento novo, separado (jQuery usa para parseHTML)
            let o = match rt.new_object() { Ok(o) => o, Err(e) => return Some(Err(e)) };
            rt.method(o, "createHTMLDocument", |rt, _, a, _| {
                let title = match arg(a, 0) { Value::Undef => None, v => Some(rt.to_string_lossy(&v)) };
                let d = rt.dom.add(NodeKind::Document);
                let html = rt.dom.add(NodeKind::Element { tag: "html".into(), attrs: Vec::new() });
                let head = rt.dom.add(NodeKind::Element { tag: "head".into(), attrs: Vec::new() });
                let body = rt.dom.add(NodeKind::Element { tag: "body".into(), attrs: Vec::new() });
                rt.dom.insert(d, html, None); rt.dom.insert(html, head, None); rt.dom.insert(html, body, None);
                if let Some(t) = title { let te = rt.dom.add(NodeKind::Element { tag: "title".into(), attrs: Vec::new() }); rt.dom.insert(head, te, None); rt.dom.set_text(te, &t); }
                Ok(rt.node_value(d))
            }, 1);
            rt.method(o, "hasFeature", |_, _, _, _| Ok(Value::Bool(true)), 0);
            return Some(Ok(Value::Obj(o)));
        }
        "title" if n == DOC => Value::Str(Rc::from(rt.host.title.clone().unwrap_or_else(|| dom.find_tag(DOC, "title").map(|t| dom.text_content(t).trim().to_string()).unwrap_or_default()).as_str())),
        "readyState" if n == DOC => Value::str("complete"),
        "URL" | "documentURI" if n == DOC => Value::Str(Rc::from(rt.host.url.as_str())),
        "referrer" if n == DOC => Value::str(""),
        "domain" if n == DOC => Value::Str(Rc::from(crate::page::url_parts(&rt.host.url).2.as_str())),
        "cookie" if n == DOC => Value::Str(Rc::from(rt.host.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ").as_str())),
        "characterSet" | "charset" if n == DOC => Value::str("UTF-8"),
        "compatMode" if n == DOC => Value::str("CSS1Compat"),
        "visibilityState" if n == DOC => Value::str("visible"),
        "hidden" if n == DOC => Value::Bool(false),
        "activeElement" if n == DOC => { let f = rt.host.focus.or(rt.dom.body()); return Some(Ok(rt.opt_node(f))); }
        "defaultView" if n == DOC => Value::Obj(rt.global),
        "location" if n == DOC => return Some(rt.get(&Value::Obj(rt.global), "location")),
        "forms" | "images" | "links" | "scripts" if n == DOC => {
            let want = match k { "forms" => "form", "images" => "img", "links" => "a", _ => "script" };
            let v: Vec<u32> = dom.descendants(DOC).into_iter().filter(|x| dom.tag(*x) == want).collect();
            return Some(rt.nodes_array(v));
        }
        _ => {
            // on<evento>: o atributo vira função na hora
            if is_el && k.starts_with("on") && k.len() > 2 {
                let ev = &k[2..];
                if let Some(f) = rt.listeners.iter().find(|l| l.0 == n && &*l.1 == ev && l.3).map(|l| l.2.clone()) { return Some(Ok(f)); }
                return Some(Ok(Value::Null));
            }
            return None;
        }
    };
    Some(Ok(r))
}

pub fn node_set(rt: &mut Rt, n: u32, k: &str, v: &Value) -> Option<Res<()>> {
    let sv = |rt: &mut Rt| -> Res<String> { Ok(rt.to_str(v)?.to_string()) };
    if n & F_STYLE != 0 {
        let el = n & !F_MASK;
        let val = match sv(rt) { Ok(s) => s, Err(e) => return Some(Err(e)) };
        if k == "cssText" { rt.dom.set_attr(el, "style", &val); return Some(Ok(())); }
        let style = rt.dom.attr(el, "style").unwrap_or("").to_string();
        let ns = style_set(&style, &kebab(k), &val);
        rt.dom.set_attr(el, "style", &ns);
        return Some(Ok(()));
    }
    if n & F_DATASET != 0 {
        let el = n & !F_MASK;
        let val = match sv(rt) { Ok(s) => s, Err(e) => return Some(Err(e)) };
        rt.dom.set_attr(el, &format!("data-{}", kebab(k)), &val);
        return Some(Ok(()));
    }
    if n & F_CLASSLIST != 0 { if k == "value" { let el = n & !F_MASK; let val = match sv(rt) { Ok(s) => s, Err(e) => return Some(Err(e)) }; rt.dom.set_attr(el, "class", &val); return Some(Ok(())); } return None; }
    let is_el = rt.dom.is_element(n);
    let tag = rt.dom.tag(n).to_string();
    let r: Res<()> = (|| {
        match k {
            "textContent" | "innerText" | "nodeValue" | "data" => { let t = if v.is_nullish() { String::new() } else { sv(rt)? }; rt.dom.set_text(n, &t); }
            "innerHTML" if is_el || n == DOC => {
                let h = if v.is_nullish() { String::new() } else { sv(rt)? };
                for c in core::mem::take(&mut rt.dom.nodes[n as usize].children) { rt.dom.nodes[c as usize].parent = None; }
                if matches!(tag.as_str(), "script" | "style") { let tn = rt.dom.add(NodeKind::Text(h)); rt.dom.insert(n, tn, None); } else { rt.dom.parse_into(&h, n, None); }
            }
            "outerHTML" if is_el => {
                let h = sv(rt)?;
                let Some(p) = rt.dom.nodes[n as usize].parent else { return Ok(()) };
                let frag = rt.dom.add(NodeKind::Fragment);
                rt.dom.parse_into(&h, frag, None);
                let next = { let s = &rt.dom.nodes[p as usize].children; s.iter().position(|x| *x == n).and_then(|i| s.get(i + 1).copied()) };
                rt.dom.detach(n);
                rt.dom.insert(p, frag, next);
            }
            "id" if is_el => { let s = sv(rt)?; rt.dom.set_attr(n, "id", &s); }
            "className" if is_el => { let s = sv(rt)?; rt.dom.set_attr(n, "class", &s); }
            "value" if is_el => { let s = sv(rt)?; if tag == "textarea" { rt.dom.set_text(n, &s); } else if tag == "select" { for o in rt.dom.descendants(n) { if rt.dom.tag(o) == "option" { let ov = rt.dom.attr(o, "value").map(String::from).unwrap_or_else(|| rt.dom.text_content(o)); if ov == s { rt.dom.set_attr(o, "selected", ""); } else { rt.dom.remove_attr(o, "selected"); } } } } else { rt.dom.set_attr(n, "value", &s); } }
            "checked" | "disabled" | "hidden" | "selected" | "required" | "readOnly" | "multiple" if is_el => { let a = k.to_ascii_lowercase(); if v.truthy() { rt.dom.set_attr(n, &a, ""); } else { rt.dom.remove_attr(n, &a); } }
            "href" | "src" | "type" | "name" | "placeholder" | "title" | "alt" | "rel" | "target" | "lang" | "action" | "method" | "role" if is_el => { let s = sv(rt)?; rt.dom.set_attr(n, k, &s); }
            "htmlFor" if is_el => { let s = sv(rt)?; rt.dom.set_attr(n, "for", &s); }
            "title" if n == DOC => { let s = sv(rt)?; rt.host.title = Some(s); }
            "cookie" if n == DOC => {
                let s = sv(rt)?;
                if let Some((kv, _)) = s.split_once(';').or(Some((s.as_str(), ""))) { if let Some((ck, cv)) = kv.split_once('=') { let (ck, cv) = (ck.trim().to_string(), cv.trim().to_string()); match rt.host.cookies.iter_mut().find(|c| c.0 == ck) { Some(c) => c.1 = cv, None => rt.host.cookies.push((ck, cv)) } } }
            }
            "location" if n == DOC => { let s = sv(rt)?; rt.host.navigate = Some(crate::page::resolve_url(&rt.host.url, &s)); }
            "style" if is_el => { let s = sv(rt)?; rt.dom.set_attr(n, "style", &s); }
            _ if is_el && k.starts_with("on") && k.len() > 2 => {
                let ev: Rc<str> = Rc::from(&k[2..]);
                rt.listeners.retain(|l| !(l.0 == n && l.1 == ev && l.3));
                if rt.is_callable(v) { rt.listeners.push((n, ev, v.clone(), true)); rt.dom.dirty = true; }
            }
            _ => return Err(Ctl::Break(None)),
        }
        Ok(())
    })();
    match r { Err(Ctl::Break(None)) => None, r => Some(r) }
}

fn this_node(rt: &mut Rt, this: &Value) -> Res<u32> { match rt.node_of(this) { Some(n) => Ok(n), None => rt.type_err("método do DOM fora de um nó") } }
fn this_flag(rt: &mut Rt, this: &Value) -> Res<u32> { if let Value::Obj(o) = this { if let Kind::Node(n) = rt.obj(*o).kind { return Ok(n & !F_MASK); } } rt.type_err("método do DOM fora de um nó") }

/// Dispara um evento em `target` (com propagação até o documento e a janela). Devolve `true` se alguém chamou
/// `preventDefault`.
pub fn dispatch(rt: &mut Rt, target: u32, ty: &str, ev: Option<Value>) -> bool {
    let ev = match ev { Some(e) => e, None => match make_event(rt, ty, true) { Ok(e) => e, Err(_) => return false } };
    let tv = rt.node_value(target);
    let _ = rt.put(&ev, "target", tv.clone());
    let _ = rt.put(&ev, "srcElement", tv);
    let mut path = vec![target];
    let mut p = rt.dom.nodes[target as usize].parent;
    while let Some(x) = p { path.push(x); p = rt.dom.nodes[x as usize].parent; }
    let bubbles = rt.get(&ev, "bubbles").map(|b| b.truthy()).unwrap_or(true);
    for (depth, n) in path.iter().enumerate() {
        if depth > 0 && !bubbles { break; }
        let cur = rt.node_value(*n);
        let _ = rt.put(&ev, "currentTarget", cur.clone());
        let ls: Vec<(Value, bool)> = rt.listeners.iter().filter(|l| l.0 == *n && &*l.1 == ty).map(|l| (l.2.clone(), l.3)).collect();
        for (f, _) in ls { rt.call_task(&f, cur.clone(), &[ev.clone()]); }
        if rt.get(&ev, "\0stop").map(|s| s.truthy()).unwrap_or(false) { break; }
    }
    // a janela também ouve (load, click…)
    if bubbles || ty == "load" || ty == "DOMContentLoaded" {
        let ls: Vec<Value> = rt.listeners.iter().filter(|l| l.0 == u32::MAX && &*l.1 == ty).map(|l| l.2.clone()).collect();
        let w = Value::Obj(rt.global);
        for f in ls { rt.call_task(&f, w.clone(), &[ev.clone()]); }
    }
    rt.get(&ev, "defaultPrevented").map(|b| b.truthy()).unwrap_or(false)
}

pub fn make_event(rt: &mut Rt, ty: &str, bubbles: bool) -> Res {
    let p = rt.protos.event;
    let e = rt.new_obj_proto(p, Kind::Plain, "Event")?;
    rt.define(e, "type", Value::str(ty), true);
    rt.define(e, "bubbles", Value::Bool(bubbles), true);
    rt.define(e, "cancelable", Value::Bool(true), true);
    rt.define(e, "defaultPrevented", Value::Bool(false), true);
    rt.define(e, "timeStamp", Value::Num(rt.now_ms as f64), true);
    for k in ["clientX", "clientY", "pageX", "pageY", "screenX", "screenY", "button", "detail", "keyCode", "which"] { rt.define(e, k, Value::Num(0.0), true); }
    for k in ["key", "code"] { rt.define(e, k, Value::str(""), true); }
    for k in ["ctrlKey", "shiftKey", "altKey", "metaKey", "isTrusted"] { rt.define(e, k, Value::Bool(k == "isTrusted"), true); }
    Ok(Value::Obj(e))
}

fn listen(rt: &mut Rt, n: u32, a: &[Value]) -> Res {
    let ty = rt.to_str(&arg(a, 0))?;
    let f = arg(a, 1);
    if rt.is_callable(&f) && !rt.listeners.iter().any(|l| l.0 == n && l.1 == ty && l.2 == f && !l.3) {
        rt.listeners.push((n, ty, f, false));
        rt.dom.dirty = true;
    } else if let Value::Obj(_) = &f {
        // objeto com handleEvent
        let h = rt.get(&f, "handleEvent")?;
        if rt.is_callable(&h) { let b = rt.native_data("handleEvent", |rt, _, a, d| { let h = rt.get(d, "handleEvent")?; rt.call(&h, d.clone(), a) }, f)?; rt.listeners.push((n, ty, b, false)); }
    }
    Ok(Value::Undef)
}
fn unlisten(rt: &mut Rt, n: u32, a: &[Value]) -> Res {
    let ty = rt.to_str(&arg(a, 0))?;
    let f = arg(a, 1);
    rt.listeners.retain(|l| !(l.0 == n && l.1 == ty && l.2 == f && !l.3));
    Ok(Value::Undef)
}

pub fn install(rt: &mut Rt) {
    let op = rt.protos.object;
    let np = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Node" });
    let ep = rt.alloc(Obj { proto: Some(np), props: Props::default(), kind: Kind::Plain, extensible: true, class: "Element" });
    let dp = rt.alloc(Obj { proto: Some(np), props: Props::default(), kind: Kind::Plain, extensible: true, class: "Document" });
    let stp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "CSSStyleDeclaration" });
    let clp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "DOMTokenList" });
    let evp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Event" });
    rt.protos.node = Some(np); rt.protos.element = Some(ep); rt.protos.document = Some(dp); rt.protos.style = Some(stp); rt.protos.class_list = Some(clp); rt.protos.event = Some(evp);
    let g = rt.global;
    for (name, p) in [("Node", np), ("Element", ep), ("HTMLElement", ep), ("Document", dp), ("HTMLDocument", dp), ("CSSStyleDeclaration", stp), ("DOMTokenList", clp)] {
        let c = rt.native(name, |rt, _, _, _| rt.type_err("construtor ilegal"), 0);
        rt.define(c, "prototype", Value::Obj(p), false);
        rt.define(g, name, Value::Obj(c), false);
    }
    // interfaces específicas: `instanceof` olha a tag do nó (ver `Rt::instance_of`)
    const SVG: &str = "svg,g,path,circle,rect,line,polyline,polygon,ellipse,text,tspan,defs,use,symbol,clippath,lineargradient,radialgradient,stop,mask,pattern,image,foreignobject";
    let specific: [(&str, &str, Oid); 41] = [
        ("Text", "#text", np), ("Comment", "#comment", np), ("CharacterData", "#text,#comment", np), ("DocumentFragment", "#fragment", np),
        ("HTMLInputElement", "input", ep), ("HTMLButtonElement", "button", ep), ("HTMLAnchorElement", "a", ep), ("HTMLImageElement", "img", ep),
        ("HTMLFormElement", "form", ep), ("HTMLSelectElement", "select", ep), ("HTMLTextAreaElement", "textarea", ep), ("HTMLDivElement", "div", ep),
        ("HTMLSpanElement", "span", ep), ("HTMLScriptElement", "script", ep), ("HTMLTemplateElement", "template", ep), ("HTMLIFrameElement", "iframe", ep),
        ("HTMLCanvasElement", "canvas", ep), ("HTMLVideoElement", "video", ep), ("HTMLAudioElement", "audio", ep), ("HTMLMediaElement", "audio,video", ep),
        ("HTMLOptionElement", "option", ep), ("HTMLLabelElement", "label", ep), ("HTMLTableElement", "table", ep), ("HTMLLIElement", "li", ep),
        ("HTMLParagraphElement", "p", ep), ("HTMLBodyElement", "body", ep), ("HTMLHeadElement", "head", ep), ("HTMLHtmlElement", "html", ep),
        ("HTMLStyleElement", "style", ep), ("HTMLLinkElement", "link", ep), ("HTMLMetaElement", "meta", ep), ("HTMLUListElement", "ul", ep),
        ("HTMLHeadingElement", "h1,h2,h3,h4,h5,h6", ep), ("SVGElement", SVG, ep), ("SVGSVGElement", "svg", ep), ("MathMLElement", "math", ep),
        ("HTMLUnknownElement", "-", ep), ("ShadowRoot", "-", np), ("HTMLSlotElement", "slot", ep), ("HTMLTableRowElement", "tr", ep), ("HTMLTableCellElement", "td,th", ep),
    ];
    for (name, tags, p) in specific {
        let c = rt.native(name, |rt, _, _, _| rt.type_err("construtor ilegal"), 0);
        rt.define(c, "prototype", Value::Obj(p), false);
        rt.define(c, "\0tags", Value::str(tags), false);
        rt.define(g, name, Value::Obj(c), false);
    }
    for (k, v) in [("ELEMENT_NODE", 1.0), ("TEXT_NODE", 3.0), ("COMMENT_NODE", 8.0), ("DOCUMENT_NODE", 9.0), ("DOCUMENT_FRAGMENT_NODE", 11.0)] { rt.define(np, k, Value::Num(v), false); }
    let ev_ctor = rt.native("Event", |rt, this, a, _| {
        let ty = rt.to_str(&arg(a, 0))?;
        let bubbles = match arg(a, 1) { Value::Obj(_) => rt.get(&arg(a, 1), "bubbles")?.truthy(), _ => false };
        let e = make_event(rt, &ty, bubbles)?;
        if let (Value::Obj(t), Value::Obj(eo)) = (&this, &e) { let props = rt.obj(*eo).props.clone(); rt.obj_mut(*t).props = props; let det = match arg(a, 1) { Value::Obj(_) => rt.get(&arg(a, 1), "detail")?, _ => Value::Null }; rt.define(*t, "detail", det, true); return Ok(this); }
        Ok(e)
    }, 1);
    rt.define(ev_ctor, "prototype", Value::Obj(evp), false);
    for n in ["Event", "CustomEvent", "MouseEvent", "KeyboardEvent", "UIEvent", "FocusEvent", "InputEvent"] { rt.define(g, n, Value::Obj(ev_ctor), false); }
    rt.method(evp, "preventDefault", |rt, this, _, _| { rt.put(&this, "defaultPrevented", Value::Bool(true))?; Ok(Value::Undef) }, 0);
    rt.method(evp, "stopPropagation", |rt, this, _, _| { if let Value::Obj(o) = this { rt.define(o, "\0stop", Value::Bool(true), false); } Ok(Value::Undef) }, 0);
    rt.method(evp, "stopImmediatePropagation", |rt, this, _, _| { if let Value::Obj(o) = this { rt.define(o, "\0stop", Value::Bool(true), false); } Ok(Value::Undef) }, 0);
    rt.method(evp, "composedPath", |rt, this, _, _| { let t = rt.get(&this, "target")?; rt.new_array(vec![t]) }, 0);

    // ── Node / Element ──
    rt.method(np, "appendChild", |rt, this, a, _| { let p = this_node(rt, &this)?; let c = to_node(rt, &arg(a, 0))?; if !rt.dom.insert(p, c, None) { return rt.throw(rt.protos.error, "HierarchyRequestError: não dá para pôr um nó dentro dele mesmo"); } Ok(arg(a, 0)) }, 1);
    rt.method(np, "insertBefore", |rt, this, a, _| { let p = this_node(rt, &this)?; let c = to_node(rt, &arg(a, 0))?; let before = rt.node_of(&arg(a, 1)); rt.dom.insert(p, c, before); Ok(arg(a, 0)) }, 2);
    rt.method(np, "removeChild", |rt, this, a, _| { let p = this_node(rt, &this)?; let Some(c) = rt.node_of(&arg(a, 0)) else { return rt.type_err("removeChild sem nó") }; if rt.dom.nodes[c as usize].parent != Some(p) { return rt.throw(rt.protos.error, "NotFoundError: o nó não é filho deste"); } rt.dom.detach(c); Ok(arg(a, 0)) }, 1);
    rt.method(np, "replaceChild", |rt, this, a, _| { let p = this_node(rt, &this)?; let new = to_node(rt, &arg(a, 0))?; let Some(old) = rt.node_of(&arg(a, 1)) else { return rt.type_err("replaceChild sem nó") }; rt.dom.insert(p, new, Some(old)); rt.dom.detach(old); Ok(arg(a, 1)) }, 2);
    rt.method(dp, "importNode", |rt, _, a, _| { let n = this_node(rt, &arg(a, 0))?; let c = rt.dom.clone_node(n, arg(a, 1).truthy()); Ok(rt.node_value(c)) }, 2);
    rt.method(dp, "adoptNode", |rt, _, a, _| { let v = arg(a, 0); if let Some(n) = rt.node_of(&v) { rt.dom.detach(n); } Ok(v) }, 1);
    rt.method(np, "cloneNode", |rt, this, a, _| { let n = this_node(rt, &this)?; let c = rt.dom.clone_node(n, arg(a, 0).truthy()); Ok(rt.node_value(c)) }, 1);
    rt.method(np, "contains", |rt, this, a, _| { let n = this_node(rt, &this)?; Ok(Value::Bool(rt.node_of(&arg(a, 0)).is_some_and(|o| rt.dom.contains(n, o)))) }, 1);
    rt.method(np, "hasChildNodes", |rt, this, _, _| { let n = this_node(rt, &this)?; Ok(Value::Bool(!rt.dom.nodes[n as usize].children.is_empty())) }, 0);
    rt.method(np, "addEventListener", |rt, this, a, _| { let n = this_node(rt, &this)?; listen(rt, n, a) }, 2);
    rt.method(np, "removeEventListener", |rt, this, a, _| { let n = this_node(rt, &this)?; unlisten(rt, n, a) }, 2);
    rt.method(np, "dispatchEvent", |rt, this, a, _| { let n = this_node(rt, &this)?; let ty = rt.get(&arg(a, 0), "type")?; let ty = rt.to_str(&ty)?; let prevented = dispatch(rt, n, &ty, Some(arg(a, 0))); Ok(Value::Bool(!prevented)) }, 1);
    rt.method(np, "remove", |rt, this, _, _| { let n = this_node(rt, &this)?; rt.dom.detach(n); Ok(Value::Undef) }, 0);
    rt.method(np, "append", |rt, this, a, _| { let p = this_node(rt, &this)?; for v in a { let c = to_node(rt, v)?; rt.dom.insert(p, c, None); } Ok(Value::Undef) }, 1);
    rt.method(np, "prepend", |rt, this, a, _| { let p = this_node(rt, &this)?; let first = rt.dom.nodes[p as usize].children.first().copied(); for v in a { let c = to_node(rt, v)?; rt.dom.insert(p, c, first); } Ok(Value::Undef) }, 1);
    rt.method(np, "before", |rt, this, a, _| { let n = this_node(rt, &this)?; if let Some(p) = rt.dom.nodes[n as usize].parent { for v in a { let c = to_node(rt, v)?; rt.dom.insert(p, c, Some(n)); } } Ok(Value::Undef) }, 1);
    rt.method(np, "after", |rt, this, a, _| { let n = this_node(rt, &this)?; if let Some(p) = rt.dom.nodes[n as usize].parent { let next = { let s = &rt.dom.nodes[p as usize].children; s.iter().position(|x| *x == n).and_then(|i| s.get(i + 1).copied()) }; for v in a { let c = to_node(rt, v)?; rt.dom.insert(p, c, next); } } Ok(Value::Undef) }, 1);
    rt.method(np, "replaceWith", |rt, this, a, _| { let n = this_node(rt, &this)?; if let Some(p) = rt.dom.nodes[n as usize].parent { for v in a { let c = to_node(rt, v)?; rt.dom.insert(p, c, Some(n)); } rt.dom.detach(n); } Ok(Value::Undef) }, 1);
    rt.method(np, "getRootNode", |rt, _, _, _| Ok(rt.node_value(DOC)), 0);
    rt.method(np, "isEqualNode", |rt, this, a, _| { let n = this_node(rt, &this)?; let Some(o) = rt.node_of(&arg(a, 0)) else { return Ok(Value::Bool(false)) }; let (mut x, mut y) = (String::new(), String::new()); rt.dom.serialize(n, true, &[], &mut x); rt.dom.serialize(o, true, &[], &mut y); Ok(Value::Bool(x == y)) }, 1);
    rt.method(np, "querySelector", |rt, this, a, _| { let n = this_node(rt, &this)?; let s = rt.to_str(&arg(a, 0))?; match rt.dom.query_all(n, &s, true) { Ok(v) => { let f = v.first().copied(); Ok(rt.opt_node(f)) } Err(()) => { let p = rt.protos.syntax_error; rt.throw(p, &format!("seletor inválido: {s}")) } } }, 1);
    rt.method(np, "querySelectorAll", |rt, this, a, _| { let n = this_node(rt, &this)?; let s = rt.to_str(&arg(a, 0))?; match rt.dom.query_all(n, &s, false) { Ok(v) => rt.nodes_array(v), Err(()) => { let p = rt.protos.syntax_error; rt.throw(p, &format!("seletor inválido: {s}")) } } }, 1);
    rt.method(np, "getElementsByTagName", |rt, this, a, _| { let n = this_node(rt, &this)?; let t = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); let v: Vec<u32> = rt.dom.descendants(n).into_iter().filter(|x| rt.dom.is_element(*x) && (t == "*" || rt.dom.tag(*x) == t)).collect(); rt.nodes_array(v) }, 1);
    rt.method(np, "getElementsByClassName", |rt, this, a, _| { let n = this_node(rt, &this)?; let want: Vec<String> = rt.to_str(&arg(a, 0))?.split_whitespace().map(String::from).collect(); let v: Vec<u32> = rt.dom.descendants(n).into_iter().filter(|x| { let c = rt.dom.attr(*x, "class").unwrap_or(""); !want.is_empty() && want.iter().all(|w| c.split_whitespace().any(|y| y == w)) }).collect(); rt.nodes_array(v) }, 1);
    rt.method(ep, "getAttribute", |rt, this, a, _| { let n = this_node(rt, &this)?; let k = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); Ok(rt.dom.attr(n, &k).map(Value::str).unwrap_or(Value::Null)) }, 1);
    rt.method(ep, "setAttribute", |rt, this, a, _| {
        let n = this_node(rt, &this)?;
        let k = rt.to_str(&arg(a, 0))?.to_ascii_lowercase();
        let v = rt.to_str(&arg(a, 1))?;
        if k.starts_with("on") { compile_handler(rt, n, &k[2..], &v); }
        rt.dom.set_attr(n, &k, &v);
        Ok(Value::Undef)
    }, 2);
    rt.method(ep, "removeAttribute", |rt, this, a, _| { let n = this_node(rt, &this)?; let k = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); rt.dom.remove_attr(n, &k); Ok(Value::Undef) }, 1);
    rt.method(ep, "hasAttribute", |rt, this, a, _| { let n = this_node(rt, &this)?; let k = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); Ok(Value::Bool(rt.dom.attr(n, &k).is_some())) }, 1);
    rt.method(ep, "toggleAttribute", |rt, this, a, _| { let n = this_node(rt, &this)?; let k = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); let on = match arg(a, 1) { Value::Undef => rt.dom.attr(n, &k).is_none(), v => v.truthy() }; if on { rt.dom.set_attr(n, &k, ""); } else { rt.dom.remove_attr(n, &k); } Ok(Value::Bool(on)) }, 1);
    rt.method(ep, "getAttributeNames", |rt, this, _, _| { let n = this_node(rt, &this)?; let names: Vec<Value> = match &rt.dom.nodes[n as usize].kind { NodeKind::Element { attrs, .. } => attrs.iter().map(|a| Value::str(&a.0)).collect(), _ => Vec::new() }; rt.new_array(names) }, 0);
    rt.method(ep, "matches", |rt, this, a, _| { let n = this_node(rt, &this)?; let s = rt.to_str(&arg(a, 0))?; match rt.dom.matches_sel(n, &s) { Ok(b) => Ok(Value::Bool(b)), Err(()) => { let p = rt.protos.syntax_error; rt.throw(p, "seletor inválido") } } }, 1);
    rt.method(ep, "closest", |rt, this, a, _| { let mut n = Some(this_node(rt, &this)?); let s = rt.to_str(&arg(a, 0))?; while let Some(x) = n { if rt.dom.is_element(x) && rt.dom.matches_sel(x, &s).unwrap_or(false) { return Ok(rt.node_value(x)); } n = rt.dom.nodes[x as usize].parent; } Ok(Value::Null) }, 1);
    rt.method(ep, "click", |rt, this, _, _| { let n = this_node(rt, &this)?; dispatch(rt, n, "click", None); Ok(Value::Undef) }, 0);
    rt.method(ep, "focus", |rt, this, _, _| { let n = this_node(rt, &this)?; rt.host.focus = Some(n); Ok(Value::Undef) }, 0);
    rt.method(ep, "blur", |rt, _, _, _| { rt.host.focus = None; Ok(Value::Undef) }, 0);
    for m in ["scrollIntoView", "scrollTo", "scrollBy", "select", "setSelectionRange", "requestFullscreen", "setPointerCapture", "releasePointerCapture"] { rt.method(ep, m, |_, _, _, _| Ok(Value::Undef), 0); }
    rt.method(ep, "getBoundingClientRect", |rt, this, _, _| { let (w, h) = rt.node_of(&this).map_or((0.0, 0.0), |n| rt.dom.approx_size(n, rt.host.viewport)); rect_obj(rt, w, h) }, 0);
    rt.method(ep, "getClientRects", |rt, this, _, _| { let (w, h) = rt.node_of(&this).map_or((0.0, 0.0), |n| rt.dom.approx_size(n, rt.host.viewport)); if w == 0.0 && h == 0.0 { return rt.new_array(Vec::new()); } let r = rect_obj(rt, w, h)?; rt.new_array(alloc::vec![r]) }, 0);
    rt.method(ep, "insertAdjacentHTML", |rt, this, a, _| {
        let n = this_node(rt, &this)?;
        let pos = rt.to_str(&arg(a, 0))?.to_ascii_lowercase();
        let h = rt.to_str(&arg(a, 1))?;
        let frag = rt.dom.add(NodeKind::Fragment);
        rt.dom.parse_into(&h, frag, None);
        insert_adjacent(rt, n, &pos, frag);
        Ok(Value::Undef)
    }, 2);
    rt.method(ep, "insertAdjacentText", |rt, this, a, _| { let n = this_node(rt, &this)?; let pos = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); let t = rt.to_str(&arg(a, 1))?; let tn = rt.dom.add(NodeKind::Text(t.to_string())); insert_adjacent(rt, n, &pos, tn); Ok(Value::Undef) }, 2);
    rt.method(ep, "insertAdjacentElement", |rt, this, a, _| { let n = this_node(rt, &this)?; let pos = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); let Some(e) = rt.node_of(&arg(a, 1)) else { return Ok(Value::Null) }; insert_adjacent(rt, n, &pos, e); Ok(arg(a, 1)) }, 2);
    rt.method(stp, "getPropertyValue", |rt, this, a, _| { let n = this_flag(rt, &this)?; let k = rt.to_str(&arg(a, 0))?; let st = rt.dom.attr(n, "style").unwrap_or("").to_string(); Ok(Value::Str(Rc::from(style_get(&st, &k).as_str()))) }, 1);
    rt.method(stp, "setProperty", |rt, this, a, _| { let n = this_flag(rt, &this)?; let k = rt.to_str(&arg(a, 0))?; let v = rt.to_str(&arg(a, 1))?; let st = rt.dom.attr(n, "style").unwrap_or("").to_string(); let ns = style_set(&st, &k, &v); rt.dom.set_attr(n, "style", &ns); Ok(Value::Undef) }, 2);
    rt.method(stp, "removeProperty", |rt, this, a, _| { let n = this_flag(rt, &this)?; let k = rt.to_str(&arg(a, 0))?; let st = rt.dom.attr(n, "style").unwrap_or("").to_string(); let old = style_get(&st, &k); let ns = style_set(&st, &k, ""); rt.dom.set_attr(n, "style", &ns); Ok(Value::Str(Rc::from(old.as_str()))) }, 1);
    fn cl_edit(rt: &mut Rt, this: &Value, f: impl FnOnce(&mut Vec<String>) -> bool) -> Res<bool> {
        let n = this_flag(rt, this)?;
        let mut list: Vec<String> = rt.dom.attr(n, "class").unwrap_or("").split_whitespace().map(String::from).collect();
        let r = f(&mut list);
        rt.dom.set_attr(n, "class", &list.join(" "));
        Ok(r)
    }
    rt.method(clp, "add", |rt, this, a, _| { let names: Vec<String> = a.iter().map(|v| rt.to_string_lossy(v)).collect(); cl_edit(rt, &this, |l| { for n in names { if !l.contains(&n) { l.push(n); } } true })?; Ok(Value::Undef) }, 1);
    rt.method(clp, "remove", |rt, this, a, _| { let names: Vec<String> = a.iter().map(|v| rt.to_string_lossy(v)).collect(); cl_edit(rt, &this, |l| { l.retain(|x| !names.contains(x)); true })?; Ok(Value::Undef) }, 1);
    rt.method(clp, "toggle", |rt, this, a, _| { let name = rt.to_string_lossy(&arg(a, 0)); let force = match arg(a, 1) { Value::Undef => None, v => Some(v.truthy()) }; let r = cl_edit(rt, &this, |l| { let has = l.contains(&name); let want = force.unwrap_or(!has); if want && !has { l.push(name.clone()); } if !want { l.retain(|x| *x != name); } want })?; Ok(Value::Bool(r)) }, 1);
    rt.method(clp, "contains", |rt, this, a, _| { let n = this_flag(rt, &this)?; let name = rt.to_string_lossy(&arg(a, 0)); Ok(Value::Bool(rt.dom.attr(n, "class").unwrap_or("").split_whitespace().any(|x| x == name))) }, 1);
    rt.method(clp, "replace", |rt, this, a, _| { let (o, nw) = (rt.to_string_lossy(&arg(a, 0)), rt.to_string_lossy(&arg(a, 1))); let r = cl_edit(rt, &this, |l| { if let Some(x) = l.iter_mut().find(|x| **x == o) { *x = nw; true } else { false } })?; Ok(Value::Bool(r)) }, 2);
    rt.method(clp, "item", |rt, this, a, _| { let n = this_flag(rt, &this)?; let i = rt.to_number(&arg(a, 0))? as usize; Ok(rt.dom.attr(n, "class").unwrap_or("").split_whitespace().nth(i).map(Value::str).unwrap_or(Value::Null)) }, 1);
    rt.method(clp, "toString", |rt, this, _, _| { let n = this_flag(rt, &this)?; Ok(Value::str(rt.dom.attr(n, "class").unwrap_or(""))) }, 0);

    // ── document ──
    rt.method(dp, "getElementById", |rt, _, a, _| { let id = rt.to_str(&arg(a, 0))?; let n = rt.dom.by_id(&id); Ok(rt.opt_node(n)) }, 1);
    rt.method(dp, "getElementsByName", |rt, _, a, _| { let nm = rt.to_str(&arg(a, 0))?; let v: Vec<u32> = rt.dom.descendants(DOC).into_iter().filter(|x| rt.dom.attr(*x, "name") == Some(&nm)).collect(); rt.nodes_array(v) }, 1);
    rt.method(dp, "createElement", |rt, _, a, _| { let t = rt.to_str(&arg(a, 0))?.to_ascii_lowercase(); let n = rt.dom.add(NodeKind::Element { tag: t, attrs: Vec::new() }); Ok(rt.node_value(n)) }, 1);
    rt.method(dp, "createElementNS", |rt, _, a, _| { let t = rt.to_str(&arg(a, 1))?.to_ascii_lowercase(); let n = rt.dom.add(NodeKind::Element { tag: t, attrs: Vec::new() }); Ok(rt.node_value(n)) }, 2);
    rt.method(dp, "createTextNode", |rt, _, a, _| { let t = rt.to_str(&arg(a, 0))?; let n = rt.dom.add(NodeKind::Text(t.to_string())); Ok(rt.node_value(n)) }, 1);
    rt.method(dp, "createComment", |rt, _, a, _| { let t = rt.to_str(&arg(a, 0))?; let n = rt.dom.add(NodeKind::Comment(t.to_string())); Ok(rt.node_value(n)) }, 1);
    rt.method(dp, "createDocumentFragment", |rt, _, _, _| { let n = rt.dom.add(NodeKind::Fragment); Ok(rt.node_value(n)) }, 0);
    rt.method(dp, "createEvent", |rt, _, _, _| make_event(rt, "", true), 1);
    rt.method(dp, "write", |rt, _, a, _| doc_write(rt, a, false), 1);
    rt.method(dp, "writeln", |rt, _, a, _| doc_write(rt, a, true), 1);
    rt.method(dp, "open", |rt, _, _, _| { Ok(rt.node_value(DOC)) }, 0);
    rt.method(dp, "close", |_, _, _, _| Ok(Value::Undef), 0);
    rt.method(dp, "hasFocus", |_, _, _, _| Ok(Value::Bool(true)), 0);
    rt.method(dp, "execCommand", |_, _, _, _| Ok(Value::Bool(false)), 0);
    let docv = rt.node_value(DOC);
    rt.define(g, "document", docv, false);

    install_window(rt);
}

fn insert_adjacent(rt: &mut Rt, n: u32, pos: &str, new: u32) {
    match pos {
        "beforebegin" => if let Some(p) = rt.dom.nodes[n as usize].parent { rt.dom.insert(p, new, Some(n)); },
        "afterbegin" => { let first = rt.dom.nodes[n as usize].children.first().copied(); rt.dom.insert(n, new, first); }
        "beforeend" => { rt.dom.insert(n, new, None); }
        _ => if let Some(p) = rt.dom.nodes[n as usize].parent { let next = { let s = &rt.dom.nodes[p as usize].children; s.iter().position(|x| *x == n).and_then(|i| s.get(i + 1).copied()) }; rt.dom.insert(p, new, next); },
    }
}

/// `document.write`: o HTML entra logo depois do `<script>` que está rodando (ou no fim do corpo).
fn doc_write(rt: &mut Rt, a: &[Value], nl: bool) -> Res {
    let mut h = String::new();
    for v in a { h.push_str(&rt.to_str(v)?); }
    if nl { h.push('\n'); }
    let frag = rt.dom.add(NodeKind::Fragment);
    rt.dom.parse_into(&h, frag, None);
    let cur = rt.obj(rt.global).props.get("\0current_script").and_then(|s| if let PVal::Data(Value::Num(n)) = s.val { Some(n as u32) } else { None });
    // vários writes seguidos ficam na ordem: insere depois do último inserido por este script
    let anchor = rt.obj(rt.global).props.get("\0write_anchor").and_then(|s| if let PVal::Data(Value::Num(n)) = s.val { Some(n as u32) } else { None }).or(cur);
    let kids = rt.dom.nodes[frag as usize].children.clone();
    match anchor.and_then(|s| rt.dom.nodes[s as usize].parent.map(|p| (s, p))) {
        Some((s, p)) => {
            let next = { let c = &rt.dom.nodes[p as usize].children; c.iter().position(|x| *x == s).and_then(|i| c.get(i + 1).copied()) };
            rt.dom.insert(p, frag, next);
        }
        None => { let b = rt.dom.body().unwrap_or(DOC); rt.dom.insert(b, frag, None); }
    }
    if let Some(last) = kids.last() { let g = rt.global; rt.define(g, "\0write_anchor", Value::Num(*last as f64), false); }
    Ok(Value::Undef)
}

/// Atributo `onclick="…"` (e outros `on…`) vira uma função ouvinte com `event` e `this` = o elemento.
pub fn compile_handler(rt: &mut Rt, n: u32, ev: &str, code: &str) {
    let src = format!("(function(event){{\n{code}\n}})");
    let Ok(prog) = crate::parser::parse(&src) else { rt.console.push(format!("erro de sintaxe no atributo on{ev}")); return };
    let sc = rt.gscope.clone();
    if let Some(crate::ast::Stmt::Expr(e)) = prog.first() {
        if let Ok(f) = rt.eval(e, &sc) {
            let evn: Rc<str> = Rc::from(ev);
            rt.listeners.retain(|l| !(l.0 == n && l.1 == evn && l.3));
            rt.listeners.push((n, evn, f, true));
        }
    }
}

// ───────────── window, location, navigator, storage ─────────────

fn install_window(rt: &mut Rt) {
    let g = rt.global;
    rt.method(g, "alert", |rt, _, a, _| { let m = match arg(a, 0) { Value::Undef => String::new(), v => rt.to_string_lossy(&v) }; if rt.host.alerts.len() < 20 { rt.host.alerts.push(m); } Ok(Value::Undef) }, 1);
    rt.method(g, "confirm", |rt, _, a, _| { let m = rt.to_string_lossy(&arg(a, 0)); rt.host.alerts.push(m); Ok(Value::Bool(true)) }, 1);
    rt.method(g, "prompt", |rt, _, a, _| { let m = rt.to_string_lossy(&arg(a, 0)); rt.host.alerts.push(m); Ok(match arg(a, 1) { Value::Undef => Value::Null, v => v }) }, 2);
    rt.method(g, "addEventListener", |rt, _, a, _| listen(rt, u32::MAX, a), 2);
    rt.method(g, "removeEventListener", |rt, _, a, _| unlisten(rt, u32::MAX, a), 2);
    rt.method(g, "dispatchEvent", |_, _, _, _| Ok(Value::Bool(true)), 1);
    rt.method(g, "getComputedStyle", |rt, _, a, _| { match rt.node_of(&arg(a, 0)) { Some(n) => Ok(rt.node_value(n | F_STYLE)), None => Ok(Value::Obj(rt.new_object()?)) } }, 1);
    rt.method(g, "matchMedia", |rt, _, a, _| {
        let q = rt.to_str(&arg(a, 0))?;
        let o = rt.new_object()?;
        // o Surface Go é uma tela de toque estreita; tema escuro não
        let w = rt.host.viewport.0 as f64;
        let matches = q.contains("max-width") && q.split("max-width:").nth(1).and_then(|r| r.trim().trim_end_matches(')').trim_end_matches("px").trim().parse::<f64>().ok()).is_some_and(|m| w <= m)
            || q.contains("min-width") && q.split("min-width:").nth(1).and_then(|r| r.trim().trim_end_matches(')').trim_end_matches("px").trim().parse::<f64>().ok()).is_some_and(|m| w >= m)
            || q.contains("pointer: coarse") || q.contains("hover: none");
        rt.define(o, "matches", Value::Bool(matches), true);
        rt.define(o, "media", Value::Str(q), true);
        for m in ["addListener", "removeListener", "addEventListener", "removeEventListener"] { rt.method(o, m, |_, _, _, _| Ok(Value::Undef), 1); }
        Ok(Value::Obj(o))
    }, 1);
    for m in ["scrollTo", "scrollBy", "scroll", "focus", "blur", "print", "postMessage", "close", "stop"] { rt.method(g, m, |_, _, _, _| Ok(Value::Undef), 0); }
    rt.method(g, "open", |rt, _, a, _| { let u = rt.to_str(&arg(a, 0))?; rt.host.navigate = Some(crate::page::resolve_url(&rt.host.url, &u)); Ok(Value::Null) }, 1);
    rt.getter(g, "innerWidth", |rt, _, _, _| Ok(Value::Num(rt.host.viewport.0 as f64)));
    rt.getter(g, "innerHeight", |rt, _, _, _| Ok(Value::Num(rt.host.viewport.1 as f64)));
    rt.getter(g, "outerWidth", |rt, _, _, _| Ok(Value::Num(rt.host.viewport.0 as f64)));
    rt.getter(g, "outerHeight", |rt, _, _, _| Ok(Value::Num(rt.host.viewport.1 as f64)));
    for k in ["scrollX", "scrollY", "pageXOffset", "pageYOffset", "screenX", "screenY"] { rt.define(g, k, Value::Num(0.0), false); }
    rt.define(g, "devicePixelRatio", Value::Num(1.5), false);
    rt.define(g, "name", Value::str(""), false);
    rt.define(g, "closed", Value::Bool(false), false);
    rt.define(g, "isSecureContext", Value::Bool(true), false);
    rt.define(g, "opener", Value::Null, false);

    // location
    let loc = rt.new_object().unwrap();
    rt.define(g, "location", Value::Obj(loc), false);
    fn part(rt: &mut Rt, i: usize) -> Res { let p = crate::page::url_parts(&rt.host.url); let v = match i { 0 => rt.host.url.clone(), 1 => p.0, 2 => format!("{}{}", p.1, if p.3.is_empty() { String::new() } else { format!(":{}", p.3) }), 3 => p.1.clone(), 4 => p.3, 5 => p.4, 6 => p.5, 7 => p.6, _ => format!("{}//{}{}", p.0, p.1, if p.3.is_empty() { String::new() } else { format!(":{}", p.3) }) }; Ok(Value::Str(Rc::from(v.as_str()))) }
    rt.accessor(loc, "href", |rt, _, _, _| part(rt, 0), |rt, _, a, _| { let u = rt.to_str(&arg(a, 0))?; rt.host.navigate = Some(crate::page::resolve_url(&rt.host.url, &u)); Ok(Value::Undef) });
    rt.getter(loc, "protocol", |rt, _, _, _| part(rt, 1));
    rt.getter(loc, "host", |rt, _, _, _| part(rt, 2));
    rt.getter(loc, "hostname", |rt, _, _, _| part(rt, 3));
    rt.getter(loc, "port", |rt, _, _, _| part(rt, 4));
    rt.getter(loc, "pathname", |rt, _, _, _| part(rt, 5));
    rt.getter(loc, "search", |rt, _, _, _| part(rt, 6));
    rt.accessor(loc, "hash", |rt, _, _, _| part(rt, 7), |rt, _, a, _| { let h = rt.to_str(&arg(a, 0))?; let base = rt.host.url.split('#').next().unwrap_or("").to_string(); rt.host.url = format!("{base}#{}", h.trim_start_matches('#')); Ok(Value::Undef) });
    rt.getter(loc, "origin", |rt, _, _, _| part(rt, 8));
    rt.method(loc, "assign", |rt, _, a, _| { let u = rt.to_str(&arg(a, 0))?; rt.host.navigate = Some(crate::page::resolve_url(&rt.host.url, &u)); Ok(Value::Undef) }, 1);
    rt.method(loc, "replace", |rt, _, a, _| { let u = rt.to_str(&arg(a, 0))?; rt.host.navigate = Some(crate::page::resolve_url(&rt.host.url, &u)); Ok(Value::Undef) }, 1);
    rt.method(loc, "reload", |rt, _, _, _| { rt.host.reload = true; Ok(Value::Undef) }, 0);
    rt.method(loc, "toString", |rt, _, _, _| part(rt, 0), 0);

    let hist = rt.new_object().unwrap();
    rt.define(g, "history", Value::Obj(hist), false);
    rt.define(hist, "length", Value::Num(1.0), true);
    rt.define(hist, "state", Value::Null, true);
    rt.method(hist, "back", |rt, _, _, _| { rt.host.back = true; Ok(Value::Undef) }, 0);
    rt.method(hist, "go", |rt, _, a, _| { if rt.to_number(&arg(a, 0))? < 0.0 { rt.host.back = true; } Ok(Value::Undef) }, 1);
    rt.method(hist, "forward", |_, _, _, _| Ok(Value::Undef), 0);
    rt.method(hist, "pushState", |rt, _, a, _| { if let Value::Str(u) = arg(a, 2) { rt.host.url = crate::page::resolve_url(&rt.host.url, &u); } Ok(Value::Undef) }, 3);
    rt.method(hist, "replaceState", |rt, _, a, _| { if let Value::Str(u) = arg(a, 2) { rt.host.url = crate::page::resolve_url(&rt.host.url, &u); } Ok(Value::Undef) }, 3);

    let nav = rt.new_object().unwrap();
    rt.define(g, "navigator", Value::Obj(nav), false);
    rt.define(nav, "userAgent", Value::str("Mozilla/5.0 (Fer; Surface Go) FerBrowser/0.24"), true);
    rt.define(nav, "appName", Value::str("Netscape"), true);
    rt.define(nav, "appVersion", Value::str("5.0 (Fer)"), true);
    rt.define(nav, "platform", Value::str("Fer"), true);
    rt.define(nav, "vendor", Value::str("Fer"), true);
    rt.define(nav, "language", Value::str("pt-BR"), true);
    let langs = rt.new_array(vec![Value::str("pt-BR"), Value::str("pt")]).unwrap();
    rt.define(nav, "languages", langs, true);
    rt.define(nav, "onLine", Value::Bool(true), true);
    rt.define(nav, "cookieEnabled", Value::Bool(true), true);
    rt.define(nav, "maxTouchPoints", Value::Num(10.0), true);
    rt.define(nav, "hardwareConcurrency", Value::Num(2.0), true);
    let screen = rt.new_object().unwrap();
    rt.define(g, "screen", Value::Obj(screen), false);
    rt.getter(screen, "width", |rt, _, _, _| Ok(Value::Num(rt.host.viewport.0 as f64)));
    rt.getter(screen, "height", |rt, _, _, _| Ok(Value::Num(rt.host.viewport.1 as f64)));
    rt.define(screen, "colorDepth", Value::Num(24.0), true);

    // localStorage / sessionStorage (memória da página)
    let st = rt.new_object().unwrap();
    rt.method(st, "getItem", |rt, _, a, _| { let k = rt.to_str(&arg(a, 0))?; Ok(rt.host.storage.iter().find(|x| *x.0 == *k).map(|x| Value::str(&x.1)).unwrap_or(Value::Null)) }, 1);
    rt.method(st, "setItem", |rt, _, a, _| { let k = rt.to_str(&arg(a, 0))?.to_string(); let v = rt.to_str(&arg(a, 1))?.to_string(); match rt.host.storage.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 = v, None => rt.host.storage.push((k, v)) } Ok(Value::Undef) }, 2);
    rt.method(st, "removeItem", |rt, _, a, _| { let k = rt.to_str(&arg(a, 0))?; rt.host.storage.retain(|x| *x.0 != *k); Ok(Value::Undef) }, 1);
    rt.method(st, "clear", |rt, _, _, _| { rt.host.storage.clear(); Ok(Value::Undef) }, 0);
    rt.method(st, "key", |rt, _, a, _| { let i = rt.to_number(&arg(a, 0))? as usize; Ok(rt.host.storage.get(i).map(|x| Value::str(&x.0)).unwrap_or(Value::Null)) }, 1);
    rt.getter(st, "length", |rt, _, _, _| Ok(Value::Num(rt.host.storage.len() as f64)));
    rt.define(g, "localStorage", Value::Obj(st), false);
    rt.define(g, "sessionStorage", Value::Obj(st), false);

    let perf = rt.new_object().unwrap();
    rt.define(g, "performance", Value::Obj(perf), false);
    rt.method(perf, "now", |rt, _, _, _| Ok(Value::Num(rt.now_ms as f64)), 0);
    for m in ["mark", "measure", "getEntriesByName", "getEntriesByType"] { rt.method(perf, m, |rt, _, _, _| rt.new_array(Vec::new()), 0); }

    // o que ainda não existe no Fer: presente para o script não quebrar, mas avisa
    // pedidos de rede da página (fetch/XMLHttpRequest são escritos em JS sobre isto: ver prelude.js)
    rt.method(g, "__fer_request", |rt, _, a, _| {
        let method = rt.to_string_lossy(&arg(a, 0)).to_ascii_uppercase();
        let rel = rt.to_string_lossy(&arg(a, 1));
        let url = crate::page::resolve_url(&rt.host.url, rel.trim());
        let content_type = match arg(a, 2) { Value::Undef | Value::Null => String::new(), v => rt.to_string_lossy(&v) };
        let body = match arg(a, 3) { Value::Undef | Value::Null => String::new(), v => rt.to_string_lossy(&v) };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            let e = rt.error_obj(rt.protos.type_error, &format!("fetch: endereço não suportado ({url})"));
            return crate::builtins::promise_rejected(rt, e);
        }
        if rt.host.pending.len() >= MAX_PENDING_REQUESTS || body.len() > MAX_REQUEST_BODY {
            let e = rt.error_obj(rt.protos.type_error, "fetch: pedidos demais ao mesmo tempo (ou corpo grande demais)");
            return crate::builtins::promise_rejected(rt, e);
        }
        rt.host.next_req = rt.host.next_req.wrapping_add(1).max(1);
        let id = rt.host.next_req;
        let p = crate::builtins::promise_new(rt)?;
        rt.host.pending.push((id, p, url.clone()));
        rt.host.requests.push(FetchReq { id, method, url, content_type, body: body.into_bytes() });
        Ok(Value::Obj(p))
    }, 4);
    rt.method(g, "__fer_resolve", |rt, _, a, _| { let b = rt.to_string_lossy(&arg(a, 0)); let r = rt.to_string_lossy(&arg(a, 1)); Ok(Value::Str(Rc::from(crate::page::resolve_url(&b, &r).as_str()))) }, 2);
    for name in ["MutationObserver", "IntersectionObserver", "ResizeObserver", "PerformanceObserver"] {
        let c = rt.native(name, |rt, this, _, _| { if let Value::Obj(o) = &this { for m in ["observe", "unobserve", "disconnect", "takeRecords"] { rt.method(*o, m, |rt, _, _, _| rt.new_array(Vec::new()), 0); } } Ok(this) }, 1);
        rt.define(g, name, Value::Obj(c), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_the_tree_with_implied_tags_and_serializes_back() {
        let mut d = Dom::new();
        d.parse_document("<!doctype html><title>T &amp; U</title><p>um<p>dois<ul><li>a<li>b</ul><script>if (a < b) x()</script><br><img src=x.png alt='a\"b'>");
        let body = d.body().unwrap();
        let tags: Vec<&str> = d.element_children(body).iter().map(|n| d.tag(*n)).collect();
        assert_eq!(tags, ["p", "p", "ul", "script", "br", "img"]);
        let ul = d.element_children(body)[2];
        assert_eq!(d.element_children(ul).len(), 2);
        assert_eq!(d.text_content(d.find_tag(DOC, "title").unwrap()), "T & U");
        let h = d.to_html(&[]);
        assert!(h.contains("<script>if (a < b) x()</script>"), "{h}");
        assert!(h.contains("<p>um</p><p>dois</p>"), "{h}");
        assert!(h.contains("alt=\"a&quot;b\""), "{h}");
        assert!(d.to_html(&[ul]).contains("<ul><a href=\"fer-js:"));
    }
    #[test]
    fn selectors() {
        let mut d = Dom::new();
        d.parse_document(r#"<div id=a class="x y"><p class=x>1</p><span>2</span><p>3</p></div><p id=last data-k="v-1">4</p>"#);
        let q = |s: &str| d.query_all(DOC, s, false).unwrap().iter().map(|n| d.text_content(*n)).collect::<Vec<_>>();
        assert_eq!(q("p"), ["1", "3", "4"]);
        assert_eq!(q("#a > p"), ["1", "3"]);
        assert_eq!(q("div p.x"), ["1"]);
        assert_eq!(q(".x.y span"), ["2"]);
        assert_eq!(q("p:first-child, span + p"), ["1", "3"]);
        assert_eq!(q("[data-k^=v]"), ["4"]);
        assert_eq!(q("p:not(.x)"), ["3", "4"]);
        assert_eq!(q("div > :nth-child(2n+1)"), ["1", "3"]);
        assert!(d.query_all(DOC, "p[", false).is_err() || d.query_all(DOC, ">>", false).is_err());
    }
}

fn rect_obj(rt: &mut Rt, w: f64, h: f64) -> Res {
    let o = rt.new_object()?;
    for (k, v) in [("x", 0.0), ("y", 0.0), ("top", 0.0), ("left", 0.0), ("right", w), ("bottom", h), ("width", w), ("height", h)] { rt.define(o, k, Value::Num(v), true); }
    Ok(Value::Obj(o))
}
