//! Folhas de estilo (C3.193): leitura do CSS, seletores com especificidade, `@media` avaliado na largura real da
//! janela, e os valores (cores, comprimentos, `calc()`).
//!
//! Seletores aceitos:
//! - tipo, `*`, `#id`, `.classe`, `[attr]`, `[attr=v]`, `~=`, `|=`, `^=`, `$=` e `*=`;
//! - os combinadores descendente, `>`, `+` e `~`;
//! - `:first-child`, `:last-child`, `:only-child`, `:nth-child()`, `:nth-last-child()`, `:first-of-type`,
//!   `:last-of-type`, `:not()`, `:is()`, `:where()`, `:root`, `:link`, `:empty` e `:checked`/`:disabled` pelo atributo.
//!
//! `:hover`, `:focus`, `:active` e `:visited` nunca valem (a página é desenhada parada).
//!
//! Pseudo-elementos (C3.195): `::before` e `::after` (e as formas antigas `:before`/`:after`) ficam marcados no seletor
//! (`Selector::pe`) e o estilo cria a caixa deles. Os outros (`::placeholder`, `::selection`, `::marker`...)
//! descartam a regra.
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::dom::Dom;

pub type Rgba = u32;

#[derive(Clone, Debug, PartialEq)]
pub struct Decl { pub name: String, pub value: String, pub important: bool }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrOp { Exists, Eq, Word, Dash, Prefix, Suffix, Contains }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrSel { pub name: String, pub op: AttrOp, pub value: String }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pseudo {
    FirstChild, LastChild, OnlyChild, NthChild(i32, i32), NthLastChild(i32, i32), FirstOfType, LastOfType,
    Root, Link, Empty, Checked, Disabled, Not(Vec<Selector>), Is(Vec<Selector>), Where(Vec<Selector>), Never,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compound { pub tag: Option<String>, pub id: Option<String>, pub classes: Vec<String>, pub attrs: Vec<AttrSel>, pub pseudos: Vec<Pseudo> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comb { Desc, Child, Adj, Sib }

/// Da direita para a esquerda: `comps[0]` é o elemento estilizado; `combs[i]` liga `comps[i]` a `comps[i + 1]`.
/// `pe`: pseudo-elemento do fim do seletor (0 nenhum, [`PE_BEFORE`], [`PE_AFTER`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selector { pub comps: Vec<Compound>, pub combs: Vec<Comb>, pub pe: u8 }

pub const PE_BEFORE: u8 = 1;
pub const PE_AFTER: u8 = 2;

#[derive(Clone, Debug)]
pub struct Rule { pub sel: Selector, pub spec: u32, pub block: u32, pub order: u32 }

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    pub blocks: Vec<Vec<Decl>>,
    by_id: BTreeMap<String, Vec<u32>>,
    by_class: BTreeMap<String, Vec<u32>>,
    by_tag: BTreeMap<String, Vec<u32>>,
    /// Regras cujo elemento só se reconhece por atributo (`[type=button]`, `[data-x]`): só para quem tem o atributo.
    by_attr: BTreeMap<String, Vec<u32>>,
    /// `.row > *`: só para filhos de quem tem a classe.
    by_parent_class: BTreeMap<String, Vec<u32>>,
    universal: Vec<u32>,
}

/// Janela usada no `@media` e nas unidades `vw`/`vh`.
#[derive(Clone, Copy, Debug)]
pub struct Viewport { pub w: f32, pub h: f32 }

// ───────────── leitura ─────────────
fn strip_comments(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i + 1 < b.len() {
        if b[i] == b'/' && b[i + 1] == b'*' {
            out.push_str(&s[last..i]);
            let end = s[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            i = end;
            last = end;
            continue;
        }
        i += 1;
    }
    if last < s.len() { out.push_str(&s[last..]); }
    out
}

/// Acha o `}` que fecha o bloco que começa em `from` (logo depois do `{`), respeitando aspas e blocos aninhados.
fn block_end(b: &[u8], from: usize) -> usize {
    let (mut depth, mut i, mut q) = (1i32, from, 0u8);
    while i < b.len() {
        let c = b[i];
        if q != 0 { if c == b'\\' { i += 1; } else if c == q { q = 0; } }
        else if c == b'"' || c == b'\'' { q = c; }
        else if c == b'{' { depth += 1; }
        else if c == b'}' { depth -= 1; if depth == 0 { return i; } }
        i += 1;
    }
    b.len()
}

/// Divide por `sep` fora de parênteses, colchetes e aspas.
pub fn split_top(s: &str, sep: u8) -> Vec<&str> {
    let b = s.as_bytes();
    let (mut out, mut st, mut depth, mut q) = (Vec::new(), 0usize, 0i32, 0u8);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if q != 0 { if c == b'\\' { i += 1; } else if c == q { q = 0; } }
        else if c == b'"' || c == b'\'' { q = c; }
        else if c == b'(' || c == b'[' { depth += 1; }
        else if c == b')' || c == b']' { depth -= 1; }
        else if c == sep && depth <= 0 { out.push(&s[st..i]); st = i + 1; }
        i += 1;
    }
    out.push(&s[st..]);
    out
}

pub fn parse_decls(body: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    for item in split_top(body, b';') {
        let Some((k, v)) = item.split_once(':') else { continue };
        let name = k.trim().to_ascii_lowercase();
        if name.is_empty() || name.contains(' ') { continue; }
        let mut v = v.trim();
        let mut important = false;
        if let Some(p) = v.to_ascii_lowercase().rfind("!important") { v = v[..p].trim(); important = true; }
        if v.is_empty() { continue; }
        out.push(Decl { name: if name.starts_with("--") { String::from(k.trim()) } else { name }, value: String::from(v), important });
    }
    out
}

impl Sheet {
    /// Acrescenta uma folha de estilo (as regras vêm depois das que já existem, na cascata).
    pub fn add(&mut self, css: &str, vp: Viewport) {
        let clean = strip_comments(css);
        self.add_clean(&clean, vp, 0);
    }

    fn add_clean(&mut self, s: &str, vp: Viewport, depth: u32) {
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b';' || b[i] == b'}') { i += 1; }
            if i >= b.len() { break; }
            let Some(rel) = s[i..].find(|c| c == '{' || c == ';') else { break };
            let open = i + rel;
            let prelude = s[i..open].trim();
            if b[open] == b';' {
                // `@import`, `@charset`, `@namespace`: ignorados
                i = open + 1;
                continue;
            }
            let end = block_end(b, open + 1);
            let body = &s[open + 1..end.min(s.len())];
            i = end + 1;
            if let Some(at) = prelude.strip_prefix('@') {
                let lower = at.to_ascii_lowercase();
                if depth < 8 {
                    if let Some(q) = lower.strip_prefix("media") {
                        if media_matches(q.trim(), vp) { self.add_clean(body, vp, depth + 1); }
                    } else if lower.starts_with("supports") || lower.starts_with("layer") || lower.starts_with("container") || lower.starts_with("document") || lower.starts_with("-moz-document") {
                        self.add_clean(body, vp, depth + 1);
                    }
                }
                // `@font-face`, `@keyframes`, `@page`...: fora
                continue;
            }
            if self.rules.len() > 60_000 { return; }
            let decls = parse_decls(body);
            if decls.is_empty() { continue; }
            let block = self.blocks.len() as u32;
            let mut any = false;
            for sel_s in split_top(prelude, b',') {
                let Some(sel) = parse_selector(sel_s.trim()) else { continue };
                let spec = specificity(&sel);
                let idx = self.rules.len() as u32;
                let key = &sel.comps[0];
                if let Some(id) = &key.id { self.by_id.entry(id.clone()).or_default().push(idx); }
                else if let Some(c) = key.classes.first() { self.by_class.entry(c.clone()).or_default().push(idx); }
                else if let Some(t) = &key.tag { self.by_tag.entry(t.clone()).or_default().push(idx); }
                else if let Some(a) = key.attrs.first() { self.by_attr.entry(a.name.clone()).or_default().push(idx); }
                else if key.pseudos.contains(&Pseudo::Root) { self.by_tag.entry(String::from("html")).or_default().push(idx); }
                else if let (Some(Comb::Child), Some(c)) = (sel.combs.first(), sel.comps.get(1).and_then(|p| p.classes.first())) { self.by_parent_class.entry(c.clone()).or_default().push(idx); }
                else { self.universal.push(idx); }
                self.rules.push(Rule { sel, spec, block, order: idx });
                any = true;
            }
            if any { self.blocks.push(decls); }
        }
    }

    /// Regras candidatas para um elemento (pelo id, classes e tag); a conferência completa é de quem chama.
    pub fn candidates(&self, tag: &str, id: Option<&str>, classes: &[String], attrs: &[(String, String)], parent_classes: &[String], out: &mut Vec<u32>) {
        out.clear();
        for c in parent_classes { if let Some(v) = self.by_parent_class.get(c.as_str()) { out.extend_from_slice(v); } }
        if let Some(id) = id { if let Some(v) = self.by_id.get(id) { out.extend_from_slice(v); } }
        for c in classes { if let Some(v) = self.by_class.get(c.as_str()) { out.extend_from_slice(v); } }
        if let Some(v) = self.by_tag.get(tag) { out.extend_from_slice(v); }
        if !self.by_attr.is_empty() { for (k, _) in attrs { if let Some(v) = self.by_attr.get(k.as_str()) { out.extend_from_slice(v); } } }
        out.extend_from_slice(&self.universal);
        out.sort_unstable();
        out.dedup();
    }
}

// ───────────── @media ─────────────
pub fn media_matches(q: &str, vp: Viewport) -> bool {
    let q = q.to_ascii_lowercase();
    if q.is_empty() { return true; }
    q.split(',').any(|alt| {
        let alt = alt.trim();
        let (neg, alt) = match alt.strip_prefix("not ") { Some(r) => (true, r), None => (false, alt) };
        let alt = alt.strip_prefix("only ").unwrap_or(alt);
        let ok = alt.split(" and ").all(|t| {
            let t = t.trim();
            match t {
                "" | "all" | "screen" => true,
                "print" | "speech" => false,
                _ if t.starts_with('(') => {
                    let inner = t.trim_matches(|c| c == '(' || c == ')').trim();
                    // forma nova: (width >= 600px), (400px <= width <= 800px)
                    for op in [">=", "<=", ">", "<"] {
                        if let Some((a, b)) = inner.split_once(op) {
                            let (a, b) = (a.trim(), b.trim());
                            let w = |k: &str| if k == "width" { Some(vp.w) } else if k == "height" { Some(vp.h) } else { None };
                            let (lhs, rhs) = match (w(a), w(b)) { (Some(x), _) => (x, media_px(b)), (_, Some(x)) => (media_px(a).unwrap_or(0.0), Some(x)), _ => return true };
                            let Some(rhs) = rhs else { return true };
                            return match op { ">=" => lhs >= rhs, "<=" => lhs <= rhs, ">" => lhs > rhs, _ => lhs < rhs };
                        }
                    }
                    let (k, v) = inner.split_once(':').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((inner, ""));
                    match k {
                        "min-width" => media_px(v).is_none_or(|x| vp.w >= x),
                        "max-width" => media_px(v).is_none_or(|x| vp.w <= x),
                        "min-height" => media_px(v).is_none_or(|x| vp.h >= x),
                        "max-height" => media_px(v).is_none_or(|x| vp.h <= x),
                        "orientation" => (v == "landscape") == (vp.w >= vp.h),
                        "prefers-color-scheme" => v == "light",
                        "prefers-reduced-motion" => v == "reduce",
                        "hover" | "any-hover" => v != "none",
                        "pointer" | "any-pointer" => v != "none",
                        "prefers-contrast" | "forced-colors" | "inverted-colors" => v == "none" || v == "no-preference",
                        _ => true,
                    }
                }
                _ => true,
            }
        });
        ok != neg
    })
}

fn media_px(v: &str) -> Option<f32> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix("px") { return n.trim().parse().ok(); }
    if let Some(n) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) { return n.trim().parse::<f32>().ok().map(|x| x * 16.0); }
    v.parse().ok()
}

// ───────────── seletores ─────────────
fn ident_end(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'_' || b[i] >= 0x80 || b[i] == b'\\') {
        if b[i] == b'\\' { i += 1; }
        i += 1;
    }
    i.min(b.len())
}
fn unescape(s: &str) -> String { s.replace('\\', "") }

pub fn parse_selector(s: &str) -> Option<Selector> {
    let b = s.as_bytes();
    if b.is_empty() { return None; }
    let mut comps: Vec<Compound> = Vec::new();
    let mut combs: Vec<Comb> = Vec::new();
    let mut cur = Compound::default();
    let mut has = false;
    let mut pending: Option<Comb> = None;
    let mut pe = 0u8;
    let mut i = 0;
    let finish = |cur: &mut Compound, has: &mut bool, comps: &mut Vec<Compound>, combs: &mut Vec<Comb>, pend: &mut Option<Comb>| {
        if *has {
            if !comps.is_empty() { combs.push(pend.take().unwrap_or(Comb::Desc)); }
            comps.push(core::mem::take(cur));
            *has = false;
        }
    };
    while i < b.len() {
        let c = b[i];
        // depois do pseudo-elemento não vem mais nada (só pseudo-classes de interação, que nunca valem)
        if pe != 0 && !c.is_ascii_whitespace() { return None; }
        match c {
            b' ' | b'\t' | b'\n' | b'\r' => {
                finish(&mut cur, &mut has, &mut comps, &mut combs, &mut pending);
                i += 1;
            }
            b'>' | b'+' | b'~' => {
                finish(&mut cur, &mut has, &mut comps, &mut combs, &mut pending);
                if comps.is_empty() { return None; }
                pending = Some(match c { b'>' => Comb::Child, b'+' => Comb::Adj, _ => Comb::Sib });
                i += 1;
            }
            b'*' => { has = true; i += 1; }
            b'#' => { let e = ident_end(b, i + 1); if e == i + 1 { return None; } cur.id = Some(unescape(&s[i + 1..e])); has = true; i = e; }
            b'.' => { let e = ident_end(b, i + 1); if e == i + 1 { return None; } cur.classes.push(unescape(&s[i + 1..e])); has = true; i = e; }
            b'[' => {
                let end = s[i..].find(']')? + i;
                let inner = &s[i + 1..end];
                let ops = [("~=", AttrOp::Word), ("|=", AttrOp::Dash), ("^=", AttrOp::Prefix), ("$=", AttrOp::Suffix), ("*=", AttrOp::Contains), ("=", AttrOp::Eq)];
                let mut sel = AttrSel { name: String::from(inner.trim()).to_ascii_lowercase(), op: AttrOp::Exists, value: String::new() };
                for (op, kind) in ops {
                    if let Some((n, v)) = inner.split_once(op) {
                        let v = v.trim();
                        let v = v.strip_suffix(" i").or_else(|| v.strip_suffix(" s")).unwrap_or(v).trim();
                        sel = AttrSel { name: n.trim().to_ascii_lowercase(), op: kind, value: String::from(v.trim_matches(|c| c == '"' || c == '\'')) };
                        break;
                    }
                }
                cur.attrs.push(sel);
                has = true;
                i = end + 1;
            }
            b':' => {
                let double = b.get(i + 1) == Some(&b':');
                let st = i + 1 + double as usize;
                let e = ident_end(b, st);
                let name = s[st..e].to_ascii_lowercase();
                match name.as_str() {
                    "before" => { pe = PE_BEFORE; has = true; i = e; continue; }
                    "after" => { pe = PE_AFTER; has = true; i = e; continue; }
                    _ if double => return None, // ::placeholder, ::selection, ::marker...
                    _ => {}
                }
                let mut arg = "";
                let mut j = e;
                if b.get(e) == Some(&b'(') {
                    let mut depth = 1;
                    j = e + 1;
                    while j < b.len() && depth > 0 { if b[j] == b'(' { depth += 1; } else if b[j] == b')' { depth -= 1; } j += 1; }
                    arg = &s[e + 1..j.saturating_sub(1).max(e + 1)];
                }
                let p = match name.as_str() {
                    "first-child" => Pseudo::FirstChild, "last-child" => Pseudo::LastChild, "only-child" => Pseudo::OnlyChild,
                    "first-of-type" => Pseudo::FirstOfType, "last-of-type" => Pseudo::LastOfType,
                    "root" => Pseudo::Root, "link" | "any-link" => Pseudo::Link, "empty" => Pseudo::Empty,
                    "checked" => Pseudo::Checked, "disabled" => Pseudo::Disabled, "enabled" => Pseudo::Not(alloc::vec![Selector { comps: alloc::vec![Compound { pseudos: alloc::vec![Pseudo::Disabled], ..Default::default() }], combs: Vec::new(), pe: 0 }]),
                    "nth-child" => { let (a, bb) = parse_nth(arg)?; Pseudo::NthChild(a, bb) }
                    "nth-last-child" => { let (a, bb) = parse_nth(arg)?; Pseudo::NthLastChild(a, bb) }
                    "not" => Pseudo::Not(split_top(arg, b',').into_iter().filter_map(|x| parse_selector(x.trim())).collect()),
                    "is" | "where" | "matches" | "-webkit-any" | "-moz-any" => {
                        let v: Vec<Selector> = split_top(arg, b',').into_iter().filter_map(|x| parse_selector(x.trim())).collect();
                        if v.is_empty() { Pseudo::Never } else if name == "where" { Pseudo::Where(v) } else { Pseudo::Is(v) }
                    }
                    _ => Pseudo::Never, // :hover, :focus, :visited, desconhecidos
                };
                cur.pseudos.push(p);
                has = true;
                i = j;
            }
            _ if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                let e = ident_end(b, i);
                cur.tag = Some(s[i..e].to_ascii_lowercase());
                has = true;
                i = e;
            }
            _ => return None,
        }
    }
    finish(&mut cur, &mut has, &mut comps, &mut combs, &mut pending);
    if comps.is_empty() || pending.is_some() { return None; }
    comps.reverse();
    combs.reverse();
    Some(Selector { comps, combs, pe })
}

fn parse_nth(arg: &str) -> Option<(i32, i32)> {
    let a = arg.trim().to_ascii_lowercase();
    let a = a.split(" of ").next().unwrap_or("").replace(' ', "");
    match a.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    if let Some((x, y)) = a.split_once('n') {
        let k = match x { "" | "+" => 1, "-" => -1, _ => x.parse().ok()? };
        let off = if y.is_empty() { 0 } else { y.parse().ok()? };
        Some((k, off))
    } else { Some((0, a.parse().ok()?)) }
}

/// (ids, classes+atributos+pseudo-classes, tipos), com 8 bits cada.
pub fn specificity(s: &Selector) -> u32 {
    let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
    for comp in &s.comps {
        if comp.id.is_some() { a += 1; }
        b += (comp.classes.len() + comp.attrs.len()) as u32;
        for p in &comp.pseudos {
            match p {
                Pseudo::Not(v) | Pseudo::Is(v) => { let m = v.iter().map(specificity).max().unwrap_or(0); a += m >> 16; b += (m >> 8) & 0xff; c += m & 0xff; }
                Pseudo::Where(_) => {}
                _ => b += 1,
            }
        }
        if comp.tag.is_some() { c += 1; }
    }
    if s.pe != 0 { c += 1; }
    (a.min(255) << 16) | (b.min(255) << 8) | c.min(255)
}

// ───────────── casamento ─────────────
/// O que o casamento precisa de cada elemento (pré-calculado uma vez por página).
pub struct ElemInfo { pub id: Option<String>, pub classes: Vec<String> }

pub struct MatchCtx<'a> { pub dom: &'a Dom, pub info: &'a [ElemInfo] }

impl MatchCtx<'_> {
    fn parent_el(&self, n: usize) -> Option<usize> {
        let p = self.dom.nodes[n].parent;
        if p != n && self.dom.is_element(p) { Some(p) } else { None }
    }
    fn prev_el(&self, n: usize) -> Option<usize> {
        let p = self.dom.nodes[n].parent;
        let sib = &self.dom.nodes[p].children;
        let k = sib.iter().position(|&c| c == n)?;
        sib[..k].iter().rev().copied().find(|&c| self.dom.is_element(c))
    }

    pub fn matches(&self, sel: &Selector, n: usize) -> bool { self.match_from(sel, 0, n) }

    fn match_from(&self, sel: &Selector, k: usize, n: usize) -> bool {
        if !self.compound(&sel.comps[k], n) { return false; }
        if k + 1 == sel.comps.len() { return true; }
        match sel.combs[k] {
            Comb::Child => self.parent_el(n).is_some_and(|p| self.match_from(sel, k + 1, p)),
            Comb::Desc => {
                let mut p = self.parent_el(n);
                while let Some(x) = p { if self.match_from(sel, k + 1, x) { return true; } p = self.parent_el(x); }
                false
            }
            Comb::Adj => self.prev_el(n).is_some_and(|p| self.match_from(sel, k + 1, p)),
            Comb::Sib => {
                let mut p = self.prev_el(n);
                while let Some(x) = p { if self.match_from(sel, k + 1, x) { return true; } p = self.prev_el(x); }
                false
            }
        }
    }

    fn compound(&self, c: &Compound, n: usize) -> bool {
        let d = self.dom;
        if let Some(t) = &c.tag { if d.tag(n) != t { return false; } }
        let info = &self.info[n];
        if let Some(id) = &c.id { if info.id.as_deref() != Some(id.as_str()) { return false; } }
        for cl in &c.classes { if !info.classes.iter().any(|x| x == cl) { return false; } }
        for a in &c.attrs {
            let Some(v) = d.attr(n, &a.name) else { return false };
            let ok = match a.op {
                AttrOp::Exists => true,
                AttrOp::Eq => v == a.value,
                AttrOp::Word => v.split_whitespace().any(|w| w == a.value),
                AttrOp::Dash => v == a.value || v.starts_with(&(a.value.clone() + "-")),
                AttrOp::Prefix => !a.value.is_empty() && v.starts_with(a.value.as_str()),
                AttrOp::Suffix => !a.value.is_empty() && v.ends_with(a.value.as_str()),
                AttrOp::Contains => !a.value.is_empty() && v.contains(a.value.as_str()),
            };
            if !ok { return false; }
        }
        for p in &c.pseudos {
            let ok = match p {
                Pseudo::Never => false,
                Pseudo::Root => self.parent_el(n).is_none() && d.tag(n) == "html",
                Pseudo::Link => d.tag(n) == "a" && d.attr(n, "href").is_some(),
                Pseudo::Empty => d.nodes[n].children.iter().all(|&ch| match &d.nodes[ch].kind { super::dom::NodeKind::Text(t) => t.is_empty(), _ => false }),
                Pseudo::Checked => d.attr(n, "checked").is_some() || d.attr(n, "selected").is_some(),
                Pseudo::Disabled => d.attr(n, "disabled").is_some(),
                Pseudo::FirstChild => self.prev_el(n).is_none(),
                Pseudo::LastChild => d.element_siblings(n).last() == Some(n),
                Pseudo::OnlyChild => d.element_siblings(n).count() == 1,
                Pseudo::FirstOfType => d.element_siblings(n).find(|&s| d.tag(s) == d.tag(n)) == Some(n),
                Pseudo::LastOfType => d.element_siblings(n).filter(|&s| d.tag(s) == d.tag(n)).last() == Some(n),
                Pseudo::NthChild(a, b) => { let pos = d.element_siblings(n).position(|s| s == n).unwrap_or(0) as i32 + 1; nth(*a, *b, pos) }
                Pseudo::NthLastChild(a, b) => { let v: Vec<usize> = d.element_siblings(n).collect(); let pos = v.len() as i32 - v.iter().position(|&s| s == n).unwrap_or(0) as i32; nth(*a, *b, pos) }
                Pseudo::Not(v) => !v.iter().any(|s| self.matches(s, n)),
                Pseudo::Is(v) | Pseudo::Where(v) => v.iter().any(|s| self.matches(s, n)),
            };
            if !ok { return false; }
        }
        true
    }
}

fn nth(a: i32, b: i32, pos: i32) -> bool {
    if a == 0 { return pos == b; }
    let d = pos - b;
    d % a == 0 && d / a >= 0
}

// ───────────── valores ─────────────
fn hexv(s: &str) -> Option<u32> { u32::from_str_radix(s, 16).ok() }

pub fn named_color(n: &str) -> Option<Rgba> {
    let v = match n {
        "black" => 0x000000, "white" => 0xffffff, "red" => 0xff0000, "green" => 0x008000, "blue" => 0x0000ff, "yellow" => 0xffff00,
        "gray" | "grey" => 0x808080, "silver" => 0xc0c0c0, "orange" => 0xffa500, "purple" => 0x800080, "navy" => 0x000080,
        "teal" => 0x008080, "maroon" => 0x800000, "lime" => 0x00ff00, "aqua" | "cyan" => 0x00ffff, "fuchsia" | "magenta" => 0xff00ff,
        "olive" => 0x808000, "brown" => 0xa52a2a, "pink" => 0xffc0cb, "darkgray" | "darkgrey" => 0xa9a9a9, "lightgray" | "lightgrey" => 0xd3d3d3,
        "darkblue" => 0x00008b, "darkred" => 0x8b0000, "darkgreen" => 0x006400, "gold" => 0xffd700, "whitesmoke" => 0xf5f5f5,
        "gainsboro" => 0xdcdcdc, "dimgray" | "dimgrey" => 0x696969, "lightblue" => 0xadd8e6, "skyblue" => 0x87ceeb, "steelblue" => 0x4682b4,
        "royalblue" => 0x4169e1, "dodgerblue" => 0x1e90ff, "deepskyblue" => 0x00bfff, "cornflowerblue" => 0x6495ed, "midnightblue" => 0x191970,
        "lightgreen" => 0x90ee90, "forestgreen" => 0x228b22, "seagreen" => 0x2e8b57, "limegreen" => 0x32cd32, "tomato" => 0xff6347,
        "crimson" => 0xdc143c, "firebrick" => 0xb22222, "coral" => 0xff7f50, "salmon" => 0xfa8072, "orangered" => 0xff4500,
        "darkorange" => 0xff8c00, "khaki" => 0xf0e68c, "beige" => 0xf5f5dc, "ivory" => 0xfffff0, "linen" => 0xfaf0e6, "snow" => 0xfffafa,
        "aliceblue" => 0xf0f8ff, "ghostwhite" => 0xf8f8ff, "honeydew" => 0xf0fff0, "mintcream" => 0xf5fffa, "azure" => 0xf0ffff,
        "lavender" => 0xe6e6fa, "violet" => 0xee82ee, "indigo" => 0x4b0082, "slategray" | "slategrey" => 0x708090,
        "lightslategray" | "lightslategrey" => 0x778899, "darkslategray" | "darkslategrey" => 0x2f4f4f, "chocolate" => 0xd2691e,
        "tan" => 0xd2b48c, "wheat" => 0xf5deb3, "plum" => 0xdda0dd, "orchid" => 0xda70d6, "turquoise" => 0x40e0d0, "rebeccapurple" => 0x663399,
        "darkviolet" => 0x9400d3, "hotpink" => 0xff69b4, "deeppink" => 0xff1493, "lightyellow" => 0xffffe0, "lightpink" => 0xffb6c1,
        "lightcyan" => 0xe0ffff, "darkcyan" => 0x008b8b, "darkmagenta" => 0x8b008b, "darkolivegreen" => 0x556b2f, "sienna" => 0xa0522d,
        "peru" => 0xcd853f, "goldenrod" => 0xdaa520, "cadetblue" => 0x5f9ea0, "powderblue" => 0xb0e0e6, "mediumblue" => 0x0000cd,
        "papayawhip" => 0xffefd5, "oldlace" => 0xfdf5e6, "floralwhite" => 0xfffaf0, "seashell" => 0xfff5ee, "mistyrose" => 0xffe4e1,
        "canvas" => 0xffffff, "canvastext" => 0x000000, "buttonface" => 0xefefef, "buttontext" => 0x000000, "linktext" => 0x0000ee,
        _ => return None,
    };
    Some(0xff00_0000 | v)
}

fn num(s: &str) -> Option<f32> { s.trim().parse::<f32>().ok().filter(|v| v.is_finite()) }
fn chan(s: &str) -> Option<u32> {
    let s = s.trim();
    if s == "none" { return Some(0); }
    Some(if let Some(p) = s.strip_suffix('%') { (num(p)?.clamp(0.0, 100.0) * 2.55 + 0.5) as u32 } else { (num(s)?.clamp(0.0, 255.0) + 0.5) as u32 })
}
fn alpha(s: &str) -> Option<u32> {
    let s = s.trim();
    Some(if let Some(p) = s.strip_suffix('%') { (num(p)?.clamp(0.0, 100.0) * 2.55 + 0.5) as u32 } else { (num(s)?.clamp(0.0, 1.0) * 255.0 + 0.5) as u32 })
}
fn hue2rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 { t += 1.0; }
    if t > 1.0 { t -= 1.0; }
    if t < 1.0 / 6.0 { p + (q - p) * 6.0 * t } else if t < 0.5 { q } else if t < 2.0 / 3.0 { p + (q - p) * (2.0 / 3.0 - t) * 6.0 } else { p }
}

/// Cor CSS em ARGB. `transparent` -> 0. `None` = não é cor.
pub fn parse_color(v: &str) -> Option<Rgba> {
    let v = v.trim().to_ascii_lowercase();
    if v == "transparent" { return Some(0); }
    if let Some(h) = v.strip_prefix('#') {
        let x = |c: u32| c * 17;
        return match h.len() {
            3 => { let n = hexv(h)?; Some(0xff00_0000 | x((n >> 8) & 15) << 16 | x((n >> 4) & 15) << 8 | x(n & 15)) }
            4 => { let n = hexv(h)?; Some(x(n & 15) << 24 | x((n >> 12) & 15) << 16 | x((n >> 8) & 15) << 8 | x((n >> 4) & 15)) }
            6 => Some(0xff00_0000 | hexv(h)?),
            8 => { let n = hexv(h)?; Some((n & 0xff) << 24 | n >> 8) }
            _ => None,
        };
    }
    let Some((fname, rest)) = v.split_once('(') else { return named_color(&v) };
    let args = rest.rsplit_once(')').map_or(rest, |r| r.0);
    let parts: Vec<&str> = args.split([',', ' ', '/']).map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    match fname.trim() {
        "rgb" | "rgba" if parts.len() >= 3 => {
            let a = parts.get(3).map_or(Some(255), |s| alpha(s))?;
            Some(a << 24 | chan(parts[0])? << 16 | chan(parts[1])? << 8 | chan(parts[2])?)
        }
        "hsl" | "hsla" if parts.len() >= 3 => {
            let h = num(parts[0].trim_end_matches("deg"))? / 360.0;
            let h = h - (h as i32) as f32;
            let s = num(parts[1].trim_end_matches('%'))?.clamp(0.0, 100.0) / 100.0;
            let l = num(parts[2].trim_end_matches('%'))?.clamp(0.0, 100.0) / 100.0;
            let a = parts.get(3).map_or(Some(255), |s| alpha(s))?;
            let (r, g, b) = if s == 0.0 { (l, l, l) } else {
                let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
                let p = 2.0 * l - q;
                (hue2rgb(p, q, h + 1.0 / 3.0), hue2rgb(p, q, h), hue2rgb(p, q, h - 1.0 / 3.0))
            };
            let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
            Some(a << 24 | c(r) << 16 | c(g) << 8 | c(b))
        }
        _ => None,
    }
    .or_else(|| named_color(&v))
}

/// Comprimento CSS ainda sem contexto: `px + pct% + em*fonte` (o `calc()` soma tudo isso).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Len { pub px: f32, pub pct: f32, pub em: f32, pub rem: f32, pub vw: f32, pub vh: f32 }

impl Len {
    pub const fn px(v: f32) -> Len { Len { px: v, pct: 0.0, em: 0.0, rem: 0.0, vw: 0.0, vh: 0.0 } }
    pub fn add(self, o: Len, sign: f32) -> Len { Len { px: self.px + sign * o.px, pct: self.pct + sign * o.pct, em: self.em + sign * o.em, rem: self.rem + sign * o.rem, vw: self.vw + sign * o.vw, vh: self.vh + sign * o.vh } }
    pub fn scale(self, k: f32) -> Len { Len { px: self.px * k, pct: self.pct * k, em: self.em * k, rem: self.rem * k, vw: self.vw * k, vh: self.vh * k } }
    pub fn has_pct(&self) -> bool { self.pct != 0.0 }
    /// Em px CSS: `base` é o tamanho de referência dos percentuais.
    pub fn resolve(&self, base: f32, font: f32, vp: Viewport) -> f32 { self.px + self.pct * base / 100.0 + self.em * font + self.rem * 16.0 + self.vw * vp.w / 100.0 + self.vh * vp.h / 100.0 }
}

/// Um comprimento (`12px`, `1.5em`, `50%`, `calc(100% - 2rem)`, `min()`/`max()`/`clamp()` pela média). `None` = não é.
pub fn parse_len(v: &str) -> Option<Len> {
    let v = v.trim();
    let lower = v.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("calc(").and_then(|r| r.strip_suffix(')')) { return calc(inner); }
    for f in ["min(", "max(", "clamp("] {
        if let Some(inner) = lower.strip_prefix(f).and_then(|r| r.strip_suffix(')')) {
            let args: Vec<Len> = split_top(inner, b',').into_iter().filter_map(parse_len).collect();
            if args.is_empty() { return None; }
            // sem o contexto aqui: `clamp(a, b, c)` fica com o valor preferido; min/max com o primeiro px fixo
            return Some(match f { "clamp(" if args.len() == 3 => args[1], "min(" => *args.iter().find(|a| !a.has_pct()).unwrap_or(&args[0]), _ => args[0] });
        }
    }
    let l = lower.as_str();
    let (n, unit) = split_unit(l)?;
    Some(match unit {
        "px" => Len::px(n), "" if n == 0.0 => Len::px(0.0), "%" => Len { pct: n, ..Default::default() },
        "em" => Len { em: n, ..Default::default() }, "rem" => Len { rem: n, ..Default::default() },
        "pt" => Len::px(n * 4.0 / 3.0), "pc" => Len::px(n * 16.0), "in" => Len::px(n * 96.0), "cm" => Len::px(n * 37.8), "mm" => Len::px(n * 3.78),
        "vw" | "vi" | "svw" | "lvw" | "dvw" => Len { vw: n, ..Default::default() },
        "vh" | "vb" | "svh" | "lvh" | "dvh" => Len { vh: n, ..Default::default() },
        "vmin" => Len { vh: n, ..Default::default() }, "vmax" => Len { vw: n, ..Default::default() },
        "ch" | "ex" => Len { em: n * 0.5, ..Default::default() },
        _ => return None,
    })
}

fn split_unit(s: &str) -> Option<(f32, &str)> {
    let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(s.len());
    if end == 0 { return None; }
    let n = s[..end].parse::<f32>().ok().filter(|v| v.is_finite())?;
    Some((n, &s[end..]))
}

/// `calc()`: soma/subtração de termos; cada termo pode ser multiplicado ou dividido por um número.
fn calc(s: &str) -> Option<Len> {
    let mut total = Len::default();
    let mut sign = 1.0;
    let b = s.as_bytes();
    let mut i = 0;
    let mut start = 0;
    let mut depth = 0;
    let mut terms: Vec<(f32, &str)> = Vec::new();
    while i <= b.len() {
        let at_end = i == b.len();
        let c = if at_end { b' ' } else { b[i] };
        if c == b'(' { depth += 1; } else if c == b')' { depth -= 1; }
        if depth == 0 && (at_end || ((c == b'+' || c == b'-') && i > 0 && b[i - 1] == b' ')) {
            let t = s[start..i].trim();
            if !t.is_empty() { terms.push((sign, t)); }
            if !at_end { sign = if c == b'+' { 1.0 } else { -1.0 }; }
            start = i + 1;
        }
        i += 1;
    }
    for (sg, t) in terms {
        let mut factor = 1.0f32;
        let mut base: Option<Len> = None;
        for part in t.split(['*']) {
            let mut it = part.split('/');
            let head = it.next()?.trim();
            let mut l = if let Some(x) = head.strip_prefix('(').and_then(|r| r.strip_suffix(')')) { calc(x)? } else if let Some(n) = num(head) { factor *= n; Len::default() } else { parse_len(head)? };
            for d in it { let d = num(d)?; if d == 0.0 { return None; } if l == Len::default() { factor /= d; } else { l = l.scale(1.0 / d); } }
            if l != Len::default() { base = Some(base.map_or(l, |b| b.add(l, 1.0))); }
        }
        let term = base.unwrap_or(Len::px(factor)).scale(if base.is_some() { factor } else { 1.0 });
        total = total.add(term, sg);
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::dom;

    const VP: Viewport = Viewport { w: 1024.0, h: 700.0 };

    fn ctx_for(html: &str) -> (Dom, Vec<ElemInfo>) {
        let d = dom::parse(html.as_bytes());
        let info = (0..d.nodes.len()).map(|n| ElemInfo { id: d.attr(n, "id").map(String::from), classes: d.attr(n, "class").map(|c| c.split_whitespace().map(String::from).collect()).unwrap_or_default() }).collect();
        (d, info)
    }
    fn find(d: &Dom, tag: &str, nth: usize) -> usize { (0..d.nodes.len()).filter(|&n| d.tag(n) == tag).nth(nth).unwrap() }

    #[test]
    fn selectors_match_like_a_browser() {
        let (d, info) = ctx_for("<div id=a class='x y'><p>1</p><p class=z>2</p><span>3</span></div><ul><li>a<li class=on>b<li>c</ul>");
        let m = MatchCtx { dom: &d, info: &info };
        let p0 = find(&d, "p", 0);
        let p1 = find(&d, "p", 1);
        let ok = |s: &str, n: usize| m.matches(&parse_selector(s).unwrap(), n);
        assert!(ok("p", p0) && ok("div p", p0) && ok("#a > p", p0) && ok(".x.y p:first-child", p0));
        assert!(!ok("p:first-child", p1) && ok("p + p", p1) && ok("p ~ .z", p1) && ok("div > :nth-child(2)", p1));
        assert!(ok("p:not(.z)", p0) && !ok("p:not(.z)", p1) && ok(":is(.z, .q)", p1));
        assert!(!ok("p:hover", p0), ":hover nunca vale");
        assert_eq!(parse_selector("p::before").unwrap().pe, PE_BEFORE);
        assert_eq!(parse_selector(".a:after").unwrap().pe, PE_AFTER);
        assert!(ok("p::before", p0), "o seletor casa o elemento dono");
        assert!(parse_selector("p::placeholder").is_none() && parse_selector("p::before span").is_none() && parse_selector("p::first-line").is_none());
        let li = find(&d, "li", 1);
        assert!(ok("li:nth-child(even)", li) && ok("ul li.on", li) && ok("li:nth-child(2n)", li) && !ok("li:last-child", li));
        assert!(ok("[class]", li) && ok("li[class=on]", li) && ok("[class^=o]", li));
    }

    #[test]
    fn specificity_orders_id_class_type() {
        let s = |x: &str| specificity(&parse_selector(x).unwrap());
        assert!(s("#a") > s(".a.b.c") && s(".a") > s("div p span") && s("div p") > s("p"));
        assert_eq!(s("*"), 0);
    }

    #[test]
    fn sheet_with_media_comments_and_at_rules() {
        let mut sh = Sheet::default();
        sh.add("/* c */ p { color: red; } @media (max-width: 600px) { p { color: blue } } @media (min-width: 900px) { .w { width: 10px } }\
            @font-face { font-family: x; src: url(a;b) } @keyframes k { from { top: 0 } } a, b:hover, i::after { margin: 0 !important; }\
            .u { background: url(data:image/png;base64,AAA) } @supports (display:grid) { .g { display: grid } }", VP);
        let names: Vec<String> = sh.rules.iter().map(|r| r.sel.comps[0].tag.clone().or(r.sel.comps[0].classes.first().cloned()).unwrap_or_default()).collect();
        assert_eq!(names, ["p", "w", "a", "b", "i", "u", "g"]);
        assert!(sh.blocks[2][0].important);
        assert_eq!(sh.blocks[3][0].value, "url(data:image/png;base64,AAA)");
    }

    #[test]
    fn colors_and_lengths() {
        assert_eq!(parse_color("#fff"), Some(0xffffffff));
        assert_eq!(parse_color("#11223380"), Some(0x80112233));
        assert_eq!(parse_color("rgb(10 20 30 / 50%)"), Some(0x800a141e));
        assert_eq!(parse_color("rgba(255,0,0,.5)"), Some(0x80ff0000));
        assert_eq!(parse_color("hsl(120, 100%, 25%)"), Some(0xff008000));
        assert_eq!(parse_color("transparent"), Some(0));
        assert_eq!(parse_color("DodgerBlue"), Some(0xff1e90ff));
        assert_eq!(parse_color("10px"), None);
        let vp = VP;
        assert_eq!(parse_len("12px").unwrap().resolve(0.0, 16.0, vp), 12.0);
        assert_eq!(parse_len("1.5em").unwrap().resolve(0.0, 20.0, vp), 30.0);
        assert_eq!(parse_len("50%").unwrap().resolve(300.0, 16.0, vp), 150.0);
        assert_eq!(parse_len("calc(100% - 20px)").unwrap().resolve(300.0, 16.0, vp), 280.0);
        assert_eq!(parse_len("calc(2 * 1rem + 10%)").unwrap().resolve(100.0, 16.0, vp), 42.0);
        assert_eq!(parse_len("10vw").unwrap().resolve(0.0, 16.0, vp), 102.4);
        assert_eq!(parse_len("auto"), None);
    }

    #[test]
    fn media_queries_use_the_real_window() {
        let narrow = Viewport { w: 500.0, h: 800.0 };
        assert!(media_matches("(max-width: 600px)", narrow) && !media_matches("(max-width: 600px)", VP));
        assert!(media_matches("screen and (min-width: 768px)", VP) && !media_matches("print", VP));
        assert!(media_matches("(width >= 900px)", VP) && media_matches("(orientation: portrait)", narrow));
        assert!(!media_matches("(prefers-color-scheme: dark)", VP));
        assert!(media_matches("not print", VP));
    }
}
