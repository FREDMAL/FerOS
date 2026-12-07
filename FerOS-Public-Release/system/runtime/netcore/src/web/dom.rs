//! Árvore do documento (C3.193): o HTML vira nós de verdade (elementos com atributos, filhos e texto), e não mais uma
//! lista achatada de blocos de texto. É o que o CSS precisa para seletores (`div > p`, `.menu a`) e para o layout em
//! caixas.
//!
//! O analisador é tolerante como o de um navegador, só que mais simples:
//! - fecha sozinho `<p>`, `<li>`, `<dt>`/`<dd>`, `<tr>`, `<td>`/`<th>` e `<option>` quando o próximo começa;
//! - ignora fechamento sem abertura;
//! - um fechamento fecha também o que ficou aberto dentro.
//!
//! O conteúdo de `<script>`, `<noscript>`, `<template>`, `<svg>`, `<iframe>`, `<object>` e `<canvas>` é pulado.
//! O texto de `<style>` fica guardado para o CSS.
use alloc::string::String;
use alloc::vec::Vec;

/// Teto de nós (uma página gigante não esgota a memória do app).
pub const MAX_NODES: usize = 120_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Element { tag: String, attrs: Vec<(String, String)> },
    Text(String),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub parent: usize,
    pub children: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Dom {
    pub nodes: Vec<Node>,
    /// Texto de todas as `<style>` (na ordem) e os endereços de `<link rel=stylesheet>`.
    pub styles: Vec<String>,
    pub sheets: Vec<String>,
    pub title: String,
    pub base: Option<String>,
}

impl Dom {
    pub fn tag(&self, n: usize) -> &str { match &self.nodes[n].kind { NodeKind::Element { tag, .. } => tag, _ => "" } }
    pub fn attr(&self, n: usize, k: &str) -> Option<&str> {
        match &self.nodes[n].kind { NodeKind::Element { attrs, .. } => attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()), _ => None }
    }
    pub fn is_element(&self, n: usize) -> bool { matches!(self.nodes[n].kind, NodeKind::Element { .. }) }
    /// Irmãos elementos (para `:first-child`, `+`, `~`, `:nth-child`).
    pub fn element_siblings(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        let p = self.nodes[n].parent;
        self.nodes[p].children.iter().copied().filter(move |&c| self.is_element(c))
    }
    /// Texto de todos os descendentes (rótulo de `<button>`, `<title>`, `<option>`).
    pub fn text_of(&self, n: usize) -> String {
        let mut out = String::new();
        let mut st = alloc::vec![n];
        while let Some(x) = st.pop() {
            match &self.nodes[x].kind {
                NodeKind::Text(t) => out.push_str(t),
                _ => for &c in self.nodes[x].children.iter().rev() { st.push(c); },
            }
        }
        out
    }
}

pub fn is_void(n: &str) -> bool { matches!(n, "br" | "hr" | "img" | "input" | "meta" | "link" | "area" | "base" | "col" | "embed" | "source" | "track" | "wbr" | "param") }
fn is_raw_skip(n: &str) -> bool { matches!(n, "script" | "noscript" | "template" | "svg" | "iframe" | "object" | "canvas" | "math") }
/// Destes fica o elemento (sem o conteúdo): ocupam o espaço deles no layout (ícones SVG, quadros).
fn keeps_box(n: &str) -> bool { matches!(n, "svg" | "iframe" | "canvas" | "object") }
/// Elementos de bloco que fecham um `<p>` aberto.
fn closes_p(n: &str) -> bool {
    matches!(n, "address" | "article" | "aside" | "blockquote" | "details" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "form"
        | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hr" | "main" | "menu" | "nav" | "ol" | "p" | "pre" | "section" | "table" | "ul")
}

fn find_ci(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    if pat.is_empty() || b.len() < pat.len() { return None; }
    let mut i = from;
    while i + pat.len() <= b.len() {
        if b[i..i + pat.len()].iter().zip(pat).all(|(a, c)| a.to_ascii_lowercase() == *c) { return Some(i); }
        i += 1;
    }
    None
}

struct Builder { dom: Dom, stack: Vec<usize> }

impl Builder {
    fn cur(&self) -> usize { *self.stack.last().unwrap_or(&0) }
    fn push_node(&mut self, kind: NodeKind) -> Option<usize> {
        if self.dom.nodes.len() >= MAX_NODES { return None; }
        let parent = self.cur();
        let id = self.dom.nodes.len();
        self.dom.nodes.push(Node { kind, parent, children: Vec::new() });
        self.dom.nodes[parent].children.push(id);
        Some(id)
    }
    fn text(&mut self, t: &str) {
        if t.is_empty() { return; }
        let p = self.cur();
        // junta com o texto anterior do mesmo pai (entidades e quebras de pedaço não criam nós a mais)
        if let Some(&last) = self.dom.nodes[p].children.last() {
            if let NodeKind::Text(s) = &mut self.dom.nodes[last].kind { s.push_str(t); return; }
        }
        let _ = self.push_node(NodeKind::Text(String::from(t)));
    }
    fn open_index(&self, tag: &str) -> Option<usize> {
        self.stack.iter().rposition(|&n| self.dom.tag(n) == tag)
    }
    /// Fecha até (inclusive) o elemento aberto `tag`, se houver um "no escopo" (sem atravessar `stop`).
    /// `<html>` e `<body>` (os 3 primeiros da pilha) nunca fecham.
    fn close(&mut self, tag: &str, stop: &[&str]) -> bool {
        for i in (3..self.stack.len()).rev() {
            let t = self.dom.tag(self.stack[i]);
            if t == tag { self.stack.truncate(i); return true; }
            if stop.contains(&t) { return false; }
        }
        false
    }
    fn open(&mut self, tag: String, attrs: Vec<(String, String)>) {
        // fechamentos implícitos
        match tag.as_str() {
            "li" => { self.close("li", &["ul", "ol", "menu"]); }
            "dt" | "dd" => { if !self.close("dd", &["dl"]) { self.close("dt", &["dl"]); } }
            "tr" => { self.close("tr", &["table", "tbody", "thead", "tfoot"]); }
            "td" | "th" => { if !self.close("td", &["tr", "table"]) { self.close("th", &["tr", "table"]); } }
            "option" => { self.close("option", &["select", "datalist"]); }
            "tbody" | "thead" | "tfoot" => { for t in ["tbody", "thead", "tfoot"] { self.close(t, &["table"]); } }
            _ => {}
        }
        if closes_p(&tag) && self.open_index("p").is_some() { self.close("p", &["button", "td", "th", "li", "table"]); }
        let void = is_void(&tag);
        if let Some(id) = self.push_node(NodeKind::Element { tag, attrs }) { if !void { self.stack.push(id); } }
    }
}

/// Monta a árvore a partir do HTML.
pub fn parse(bytes: &[u8]) -> Dom {
    let s = String::from_utf8_lossy(bytes);
    let b = s.as_bytes();
    // `<html>`, `<head>` e `<body>` existem sempre (como num navegador), mesmo que a página não os escreva
    let el = |tag: &str, parent: usize, children: Vec<usize>| Node { kind: NodeKind::Element { tag: String::from(tag), attrs: Vec::new() }, parent, children };
    let mut bd = Builder {
        dom: Dom { nodes: alloc::vec![Node { kind: NodeKind::Document, parent: 0, children: alloc::vec![1] }, el("html", 0, alloc::vec![2, 3]), el("head", 1, Vec::new()), el("body", 1, Vec::new())],
            styles: Vec::new(), sheets: Vec::new(), title: String::new(), base: None },
        stack: alloc::vec![0, 1, 3],
    };
    let mut i = 0;
    let mut text_start = 0;
    while i < b.len() {
        if b[i] != b'<' { i += 1; continue; }
        // texto até aqui
        if text_start < i { let t = crate::html::decode(&s[text_start..i]); bd.text(&t); }
        if b[i..].starts_with(b"<!--") {
            i = find_ci(b, i + 4, b"-->").map_or(b.len(), |e| e + 3);
            text_start = i;
            continue;
        }
        if i + 1 < b.len() && (b[i + 1] == b'!' || b[i + 1] == b'?') {
            i = b[i..].iter().position(|&c| c == b'>').map_or(b.len(), |e| i + e + 1);
            text_start = i;
            continue;
        }
        let closing = i + 1 < b.len() && b[i + 1] == b'/';
        let ns = i + 1 + closing as usize;
        let mut ne = ns;
        while ne < b.len() && (b[ne].is_ascii_alphanumeric() || b[ne] == b'-' || b[ne] == b':') { ne += 1; }
        if ne == ns {
            // `<` solto no texto
            i += 1;
            continue;
        }
        let name = s[ns..ne].to_ascii_lowercase();
        // fim da tag, respeitando aspas
        let mut j = ne;
        let mut q = 0u8;
        while j < b.len() {
            let c = b[j];
            if q != 0 { if c == q { q = 0; } } else if c == b'"' || c == b'\'' { q = c; } else if c == b'>' { break; }
            j += 1;
            if j - i > 8000 { break; }
        }
        let tag_end = (j + 1).min(b.len());
        if closing {
            match name.as_str() {
                "html" | "head" | "body" => {}
                "p" if bd.open_index("p").is_none() => { bd.open(String::from("p"), Vec::new()); bd.close("p", &[]); }
                "br" => bd.open(String::from("br"), Vec::new()),
                _ => { bd.close(&name, &[]); }
            }
            i = tag_end;
            text_start = i;
            continue;
        }
        let attrs = crate::html::parse_attrs(s.get(ne..j.min(b.len())).unwrap_or(""));
        i = tag_end;
        text_start = i;
        if is_raw_skip(&name) {
            if keeps_box(&name) && !b[..tag_end].ends_with(b"/>") {
                if let Some(id) = bd.push_node(NodeKind::Element { tag: name.clone(), attrs: attrs.clone() }) { let _ = id; }
            } else if keeps_box(&name) {
                let _ = bd.push_node(NodeKind::Element { tag: name.clone(), attrs: attrs.clone() });
                continue;
            }
            // pula até `</nome`
            let mut pat = Vec::from(&b"</"[..]);
            pat.extend_from_slice(name.as_bytes());
            let end = find_ci(b, i, &pat).unwrap_or(b.len());
            i = b[end..].iter().position(|&c| c == b'>').map_or(b.len(), |e| end + e + 1);
            text_start = i;
            continue;
        }
        if name == "style" || name == "title" || name == "textarea" {
            let mut pat = Vec::from(&b"</"[..]);
            pat.extend_from_slice(name.as_bytes());
            let end = find_ci(b, i, &pat).unwrap_or(b.len());
            let raw = &s[i..end];
            match name.as_str() {
                "style" => { if media_attr_ok(&attrs) { bd.dom.styles.push(String::from(raw)); } }
                "title" => { if bd.dom.title.is_empty() { bd.dom.title = String::from(crate::html::decode(raw).trim()); } }
                _ => {
                    bd.open(name.clone(), attrs);
                    let t = crate::html::decode(raw);
                    bd.text(&t);
                    bd.close("textarea", &[]);
                }
            }
            i = b[end..].iter().position(|&c| c == b'>').map_or(b.len(), |e| end + e + 1);
            text_start = i;
            continue;
        }
        if name == "link" {
            let rel = attrs.iter().find(|(k, _)| k == "rel").map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
            if rel.split_whitespace().any(|r| r == "stylesheet") && media_attr_ok(&attrs) {
                if let Some((_, h)) = attrs.iter().find(|(k, _)| k == "href") { if !h.trim().is_empty() { bd.dom.sheets.push(String::from(h.trim())); } }
            }
            continue;
        }
        if matches!(name.as_str(), "html" | "body") {
            // atributos (class, style, bgcolor) vão para o elemento que já existe
            let id = if name == "html" { 1 } else { 3 };
            if let NodeKind::Element { attrs: a, .. } = &mut bd.dom.nodes[id].kind { for kv in attrs { if !a.iter().any(|(k, _)| *k == kv.0) { a.push(kv); } } }
            continue;
        }
        if name == "head" { continue; }
        if name == "base" {
            if let Some((_, h)) = attrs.iter().find(|(k, _)| k == "href") { bd.dom.base = Some(h.clone()); }
            continue;
        }
        bd.open(name, attrs);
    }
    if text_start < b.len() { let t = crate::html::decode(&s[text_start..]); bd.text(&t); }
    bd.dom
}

/// Só os endereços de `<link rel=stylesheet>` (para pedir as folhas logo que a página chega, sem montar a árvore).
pub fn stylesheet_links(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = find_ci(bytes, i, b"<link") {
        let end = bytes[p..].iter().position(|&c| c == b'>').map_or(bytes.len(), |e| p + e);
        let attrs = crate::html::parse_attrs(&String::from_utf8_lossy(&bytes[p + 5..end]));
        let rel = attrs.iter().find(|(k, _)| k == "rel").map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
        if rel.split_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate") && media_attr_ok(&attrs) {
            if let Some((_, h)) = attrs.iter().find(|(k, _)| k == "href") { if !h.trim().is_empty() { out.push(String::from(h.trim())); } }
        }
        i = end;
        if out.len() >= 64 { break; }
    }
    out
}

/// `<style media="print">` e afins não valem na tela.
fn media_attr_ok(attrs: &[(String, String)]) -> bool {
    match attrs.iter().find(|(k, _)| k == "media") {
        Some((_, m)) => { let m = m.to_ascii_lowercase(); !(m.contains("print") && !m.contains("screen")) && !m.contains("speech") }
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(d: &Dom, n: usize) -> Vec<String> { d.nodes[n].children.iter().filter(|&&c| d.is_element(c)).map(|&c| String::from(d.tag(c))).collect() }

    #[test]
    fn builds_a_tree_with_implicit_closes() {
        let d = parse(b"<html><body><p>um<p>dois<ul><li>a<li>b</ul><div><span>x</span></div></body></html>");
        let body = d.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "body")).unwrap();
        assert_eq!(tags(&d, body), ["p", "p", "ul", "div"]);
        let ul = d.nodes[body].children[2];
        assert_eq!(tags(&d, ul), ["li", "li"]);
        assert_eq!(d.text_of(ul), "ab");
    }

    #[test]
    fn styles_links_title_and_skipped_content() {
        let d = parse(b"<head><title>Oi &amp; tchau</title><style>p{color:red}</style><link rel=stylesheet href=/a.css><link rel=icon href=x>\
            <style media=print>p{color:blue}</style></head><body><script>if(a<b){}</script><svg><text>no</text></svg><p>sim</p>");
        assert_eq!(d.title, "Oi & tchau");
        assert_eq!(d.styles, ["p{color:red}"]);
        assert_eq!(d.sheets, ["/a.css"]);
        assert_eq!(stylesheet_links(b"<link rel=stylesheet href=/a.css><link rel='alternate stylesheet' href=/b.css><LINK REL=\"Stylesheet\" media=print href=/p.css><link href=/c.css rel=stylesheet>"), ["/a.css", "/c.css"]);
        let all: String = d.nodes.iter().filter_map(|n| if let NodeKind::Text(t) = &n.kind { Some(t.as_str()) } else { None }).collect();
        assert_eq!(all, "sim");
    }

    #[test]
    fn attributes_entities_and_tables() {
        let d = parse(b"<a href=\"/x?a=1&amp;b=2\" class='btn big'>Ir &gt;</a><table><tr><td>1<td>2<tr><td>3</table>");
        let a = d.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "a")).unwrap();
        assert_eq!(d.attr(a, "href"), Some("/x?a=1&b=2"));
        assert_eq!(d.attr(a, "class"), Some("btn big"));
        assert_eq!(d.text_of(a), "Ir >");
        let trs = d.nodes.iter().filter(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "tr")).count();
        let tds = d.nodes.iter().filter(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "td")).count();
        assert_eq!((trs, tds), (2, 3));
    }
}
