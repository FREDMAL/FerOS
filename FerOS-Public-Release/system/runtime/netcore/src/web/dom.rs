//! Árvore do documento (C3.193): o HTML vira nós de verdade (elementos com atributos, filhos e texto), e não mais uma
//! lista achatada de blocos de texto. É o que o CSS precisa para seletores (`div > p`, `.menu a`) e para o layout em
//! caixas.
//!
//! C24: a análise é a do crate `html5` (especificação HTML inteira, 100% da suíte do html5lib), a mesma que monta o
//! DOM do JavaScript; esta árvore é a cópia enxuta que o CSS e o layout usam.
//!
//! Ficam de fora `<script>`, `<noscript>`, `<template>`, `<style>`, `<title>`, `<link>`, `<base>` e o MathML; de
//! `<svg>`, `<iframe>`, `<object>` e `<canvas>` fica só a caixa. O texto de `<style>` fica guardado para o CSS.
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
/// Elementos que não entram na árvore do desenho (nem eles nem o conteúdo).
fn is_dropped(n: &str) -> bool { matches!(n, "script" | "noscript" | "template" | "style" | "title" | "link" | "base") }
/// Destes fica o elemento sem o conteúdo: ocupam o espaço deles no layout (ícones SVG, quadros, objetos).
fn keeps_box(n: &str) -> bool { matches!(n, "svg" | "iframe" | "canvas" | "object") }

fn find_ci(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    if pat.is_empty() || b.len() < pat.len() { return None; }
    let mut i = from;
    while i + pat.len() <= b.len() {
        if b[i..i + pat.len()].iter().zip(pat).all(|(a, c)| a.to_ascii_lowercase() == *c) { return Some(i); }
        i += 1;
    }
    None
}

/// Monta a árvore a partir do HTML. C24: quem analisa é o `html5` (a especificação inteira, a mesma árvore que o
/// JavaScript vê); aqui só se copia o que o desenho usa, e se recolhem as folhas de estilo, o título e a base.
pub fn parse(bytes: &[u8]) -> Dom {
    let s = String::from_utf8_lossy(bytes);
    let t = html5::parse_document(&s, html5::Options { scripting: true });
    from_tree(&t)
}

/// Converte a árvore do `html5` (o DOM único) na árvore do desenho.
pub fn from_tree(t: &html5::Tree) -> Dom {
    let mut dom = Dom { nodes: alloc::vec![Node { kind: NodeKind::Document, parent: 0, children: Vec::new() }], styles: Vec::new(), sheets: Vec::new(), title: String::new(), base: None };
    // (nó do html5, pai no Dom)
    let mut st: Vec<(usize, usize)> = t.nodes[0].children.iter().rev().map(|&c| (c, 0)).collect();
    while let Some((n, parent)) = st.pop() {
        if dom.nodes.len() >= MAX_NODES { break; }
        let kind = match &t.nodes[n].kind {
            html5::Kind::Text(x) => NodeKind::Text(x.clone()),
            html5::Kind::Element { ns, name, attrs } => {
                let foreign = *ns != html5::Ns::Html;
                let tag = name.as_str();
                let pairs = || attrs.iter().filter(|a| a.prefix.is_none()).map(|a| (a.name.clone(), a.value.clone())).collect::<Vec<_>>();
                if !foreign {
                    match tag {
                        "style" => { if media_attr_ok(&pairs()) && !in_template(t, n) { dom.styles.push(t_text(t, n)); } }
                        "title" => { if dom.title.is_empty() && !in_template(t, n) { dom.title = String::from(t_text(t, n).trim()); } }
                        "link" => {
                            let a = pairs();
                            let rel = a.iter().find(|(k, _)| k == "rel").map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
                            if rel.split_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate") && media_attr_ok(&a) {
                                if let Some((_, h)) = a.iter().find(|(k, _)| k == "href") { if !h.trim().is_empty() { dom.sheets.push(String::from(h.trim())); } }
                            }
                        }
                        "base" => { if dom.base.is_none() { dom.base = pairs().into_iter().find(|(k, _)| k == "href").map(|(_, v)| v); } }
                        _ => {}
                    }
                    if is_dropped(tag) { continue; }
                } else if tag != "svg" {
                    // MathML e o resto do SVG não se desenham (ainda); o `<svg>` fica como caixa
                    continue;
                }
                NodeKind::Element { tag: String::from(tag), attrs: pairs() }
            }
            _ => continue,
        };
        let id = dom.nodes.len();
        let skip_kids = matches!(&kind, NodeKind::Element { tag, .. } if keeps_box(tag));
        dom.nodes.push(Node { kind, parent, children: Vec::new() });
        dom.nodes[parent].children.push(id);
        if !skip_kids { for &c in t.nodes[n].children.iter().rev() { st.push((c, id)); } }
    }
    dom
}

fn t_text(t: &html5::Tree, n: usize) -> String {
    let mut out = String::new();
    for &c in &t.nodes[n].children { if let html5::Kind::Text(x) = &t.nodes[c].kind { out.push_str(x); } }
    out
}
fn in_template(t: &html5::Tree, mut n: usize) -> bool {
    while let Some(p) = t.nodes[n].parent { if matches!(t.nodes[p].kind, html5::Kind::Fragment) { return true; } n = p; }
    false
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
