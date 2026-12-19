//! C24 (navegador, etapa N2½): **analisador HTML5 do Fer**, pela especificação (HTML Living Standard §13.2):
//! tokenizador com todos os estados, referências de caractere (a tabela inteira de 2231 nomes) e construtor da árvore
//! com os modos de inserção, a pilha de elementos abertos, a lista de formatação ativa (algoritmo de adoção),
//! *foster parenting* das tabelas, conteúdo estrangeiro (SVG e MathML, com os ajustes de nomes), `<template>` e o modo
//! *quirks*.
//!
//! Até a C23 havia dois analisadores simplificados (o do desenho, `netcore::web::dom`, e o dos scripts, `jscore::dom`),
//! cada um com suas regras de fechamento; a mesma página dava árvores diferentes para o CSS e para o JavaScript. Agora
//! os dois montam o DOM a partir desta árvore.
//!
//! A régua é a suíte `tree-construction` do html5lib (`tests/dados`, licença MIT): `cargo test -p html5 --release`.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

mod builder;
mod entities;
pub mod tokenizer;

use alloc::string::String;
use alloc::vec::Vec;

pub use builder::{parse_document, parse_fragment, Options};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ns { Html, Svg, MathMl }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quirks { No, Limited, Full }

/// Atributo; `prefix` só nos atributos estrangeiros ajustados (`xlink:href` → prefixo `xlink`, nome `href`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr { pub prefix: Option<&'static str>, pub name: String, pub value: String }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Document,
    Doctype { name: String, public: String, system: String },
    Element { ns: Ns, name: String, attrs: Vec<Attr> },
    Text(String),
    Comment(String),
    /// Conteúdo de um `<template>` (e a raiz de uma análise de fragmento).
    Fragment,
}

#[derive(Clone, Debug)]
pub struct Node { pub kind: Kind, pub parent: Option<usize>, pub children: Vec<usize>, /// `<template>`: o fragmento do conteúdo.
    pub template: Option<usize> }

#[derive(Clone, Debug)]
pub struct Tree { pub nodes: Vec<Node>, pub quirks: Quirks, pub errors: usize }

/// Teto de nós (uma página gigante não esgota a memória do processo).
pub const MAX_NODES: usize = 400_000;

impl Tree {
    pub fn root(&self) -> usize { 0 }
    pub fn name(&self, n: usize) -> &str { match &self.nodes[n].kind { Kind::Element { name, .. } => name, _ => "" } }
    pub fn ns(&self, n: usize) -> Option<Ns> { match &self.nodes[n].kind { Kind::Element { ns, .. } => Some(*ns), _ => None } }
    pub fn is_html(&self, n: usize, name: &str) -> bool { matches!(&self.nodes[n].kind, Kind::Element { ns: Ns::Html, name: m, .. } if m == name) }
    pub fn attrs(&self, n: usize) -> &[Attr] { match &self.nodes[n].kind { Kind::Element { attrs, .. } => attrs, _ => &[] } }
    pub fn attr(&self, n: usize, k: &str) -> Option<&str> { self.attrs(n).iter().find(|a| a.prefix.is_none() && a.name == k).map(|a| a.value.as_str()) }

    /// A árvore no formato dos testes do html5lib (`| <html>`, dois espaços por nível, atributos em ordem alfabética).
    pub fn dump(&self, from: usize) -> String {
        let mut out = String::new();
        for &c in &self.nodes[from].children { self.dump_node(c, 0, &mut out); }
        out
    }
    fn dump_node(&self, n: usize, depth: usize, out: &mut String) {
        let pad = |o: &mut String, d: usize| { o.push_str("| "); for _ in 0..d { o.push_str("  "); } };
        pad(out, depth);
        match &self.nodes[n].kind {
            Kind::Doctype { name, public, system } => {
                if public.is_empty() && system.is_empty() { out.push_str(&alloc::format!("<!DOCTYPE {}>\n", name)); }
                else { out.push_str(&alloc::format!("<!DOCTYPE {} \"{}\" \"{}\">\n", name, public, system)); }
            }
            Kind::Element { ns, name, attrs } => {
                match ns { Ns::Html => out.push_str(&alloc::format!("<{}>\n", name)), Ns::Svg => out.push_str(&alloc::format!("<svg {}>\n", name)), Ns::MathMl => out.push_str(&alloc::format!("<math {}>\n", name)) }
                let mut a: Vec<(String, &str)> = attrs.iter().map(|a| (match a.prefix { Some(p) => alloc::format!("{} {}", p, a.name), None => a.name.clone() }, a.value.as_str())).collect();
                a.sort();
                for (k, v) in a { pad(out, depth + 1); out.push_str(&alloc::format!("{}=\"{}\"\n", k, v)); }
                if let Some(t) = self.nodes[n].template {
                    pad(out, depth + 1);
                    out.push_str("content\n");
                    for &c in &self.nodes[t].children { self.dump_node(c, depth + 2, out); }
                }
            }
            Kind::Text(t) => out.push_str(&alloc::format!("\"{}\"\n", t)),
            Kind::Comment(t) => out.push_str(&alloc::format!("<!-- {} -->\n", t)),
            Kind::Document | Kind::Fragment => {}
        }
        for &c in &self.nodes[n].children { self.dump_node(c, depth + 1, out); }
    }
}
