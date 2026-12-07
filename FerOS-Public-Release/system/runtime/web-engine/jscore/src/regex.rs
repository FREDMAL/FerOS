//! Expressões regulares do JavaScript por retrocesso (backtracking): alternância, grupos (de captura, sem captura,
//! nomeados), lookahead/lookbehind, quantificadores gulosos e preguiçosos, classes (`[a-z]`, `\d\w\s`, negadas),
//! âncoras, `\b`, referências (`\1`, `\k<nome>`) e as flags `i`, `g`, `m`, `s`, `y`, `u`. Trabalha sobre caracteres
//! Unicode (índices de caractere; o chamador converte para UTF-16).
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone)]
enum Node {
    Char(char),
    Any,
    Class(Vec<ClassItem>, bool),
    Start,
    End,
    WordB(bool),
    Group(Box<Node>, Option<usize>),
    Look(Box<Node>, bool, bool),
    BackRef(usize),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, usize, usize, bool),
}

#[derive(Debug, Clone)]
enum ClassItem { Range(char, char), Digit(bool), Word(bool), Space(bool) }

#[derive(Debug)]
pub struct Regex { node: Node, pub groups: usize, pub names: Vec<(String, usize)>, pub icase: bool, pub multiline: bool, pub dotall: bool, pub global: bool, pub sticky: bool, pub source: String, pub flags: String }

/// Teto de passos de uma busca (regex patológica não trava a GUI).
const MAX_STEPS: usize = 5_000_000;

struct P<'a> { s: &'a [char], i: usize, groups: usize, names: Vec<(String, usize)> }

impl<'a> P<'a> {
    fn peek(&self) -> Option<char> { self.s.get(self.i).copied() }
    fn eat(&mut self, c: char) -> bool { if self.peek() == Some(c) { self.i += 1; true } else { false } }

    fn alt(&mut self) -> Result<Node, &'static str> {
        let mut v = vec_one(self.concat()?);
        while self.eat('|') { v.push(self.concat()?); }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Node::Alt(v) })
    }
    fn concat(&mut self) -> Result<Node, &'static str> {
        let mut v = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' { break; }
            let atom = self.atom()?;
            v.push(self.quant(atom)?);
        }
        Ok(Node::Concat(v))
    }
    fn number(&mut self) -> Option<usize> {
        let st = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) { self.i += 1; }
        if st == self.i { return None; }
        self.s[st..self.i].iter().collect::<String>().parse().ok()
    }
    fn quant(&mut self, atom: Node) -> Result<Node, &'static str> {
        let (min, max) = match self.peek() {
            Some('*') => { self.i += 1; (0, usize::MAX) }
            Some('+') => { self.i += 1; (1, usize::MAX) }
            Some('?') => { self.i += 1; (0, 1) }
            Some('{') => {
                let save = self.i;
                self.i += 1;
                match self.number() {
                    Some(a) => {
                        let b = if self.eat(',') { self.number().unwrap_or(usize::MAX) } else { a };
                        if !self.eat('}') { self.i = save; return Ok(atom); }
                        (a, b)
                    }
                    None => { self.i = save; return Ok(atom); }
                }
            }
            _ => return Ok(atom),
        };
        let lazy = self.eat('?');
        Ok(Node::Repeat(Box::new(atom), min, max, !lazy))
    }
    fn escape_class(&mut self, c: char) -> Option<ClassItem> {
        Some(match c { 'd' => ClassItem::Digit(true), 'D' => ClassItem::Digit(false), 'w' => ClassItem::Word(true), 'W' => ClassItem::Word(false), 's' => ClassItem::Space(true), 'S' => ClassItem::Space(false), _ => return None })
    }
    fn escape_char(&mut self, c: char) -> Result<char, &'static str> {
        Ok(match c {
            'n' => '\n', 't' => '\t', 'r' => '\r', 'f' => '\u{c}', 'v' => '\u{b}', '0' => '\0',
            'x' => { let h: String = self.s.get(self.i..self.i + 2).ok_or("\\x curto")?.iter().collect(); self.i += 2; char::from_u32(u32::from_str_radix(&h, 16).map_err(|_| "\\x inválido")?).unwrap_or('\u{fffd}') }
            'u' => {
                if self.eat('{') {
                    let st = self.i;
                    while self.peek().is_some_and(|c| c != '}') { self.i += 1; }
                    let h: String = self.s[st..self.i].iter().collect();
                    self.i += 1;
                    char::from_u32(u32::from_str_radix(&h, 16).map_err(|_| "\\u inválido")?).unwrap_or('\u{fffd}')
                } else {
                    let h: String = self.s.get(self.i..self.i + 4).ok_or("\\u curto")?.iter().collect();
                    self.i += 4;
                    char::from_u32(u32::from_str_radix(&h, 16).map_err(|_| "\\u inválido")?).unwrap_or('\u{fffd}')
                }
            }
            'c' => { let l = self.peek().ok_or("\\c")?; self.i += 1; char::from_u32(l as u32 % 32).unwrap_or('\0') }
            c => c,
        })
    }
    fn atom(&mut self) -> Result<Node, &'static str> {
        let c = self.peek().ok_or("regex incompleta")?;
        self.i += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '(' => {
                let mut cap = true;
                let mut look = None;
                let mut name = None;
                if self.eat('?') {
                    if self.eat(':') { cap = false; }
                    else if self.eat('=') { look = Some((true, false)); }
                    else if self.eat('!') { look = Some((false, false)); }
                    else if self.eat('<') {
                        if self.eat('=') { look = Some((true, true)); } else if self.eat('!') { look = Some((false, true)); }
                        else {
                            let st = self.i;
                            while self.peek().is_some_and(|c| c != '>') { self.i += 1; }
                            name = Some(self.s[st..self.i].iter().collect::<String>());
                            self.i += 1;
                        }
                    } else { return Err("grupo (?...) desconhecido"); }
                }
                if look.is_some() { cap = false; }
                let idx = if cap { self.groups += 1; Some(self.groups) } else { None };
                if let (Some(n), Some(i)) = (name, idx) { self.names.push((n, i)); }
                let inner = self.alt()?;
                if !self.eat(')') { return Err("falta ')'"); }
                match look { Some((pos, behind)) => Node::Look(Box::new(inner), pos, behind), None => Node::Group(Box::new(inner), idx) }
            }
            '[' => {
                let neg = self.eat('^');
                let mut items = Vec::new();
                let mut first = true;
                loop {
                    let c = self.peek().ok_or("falta ']'")?;
                    self.i += 1;
                    if c == ']' && !first { break; }
                    if c == ']' && first { break; }
                    first = false;
                    let lo = if c == '\\' {
                        let e = self.peek().ok_or("escape incompleto")?;
                        self.i += 1;
                        if let Some(ci) = self.escape_class(e) { items.push(ci); continue; }
                        if e == 'b' { '\u{8}' } else { self.escape_char(e)? }
                    } else { c };
                    if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|c| *c != ']') {
                        self.i += 1;
                        let h = self.peek().ok_or("faixa incompleta")?;
                        self.i += 1;
                        let hi = if h == '\\' { let e = self.peek().ok_or("escape")?; self.i += 1; self.escape_char(e)? } else { h };
                        items.push(ClassItem::Range(lo, hi));
                    } else { items.push(ClassItem::Range(lo, lo)); }
                }
                Node::Class(items, neg)
            }
            '\\' => {
                let e = self.peek().ok_or("escape no fim")?;
                self.i += 1;
                if let Some(ci) = self.escape_class(e) { return Ok(Node::Class(vec_one(ci), false)); }
                match e {
                    'b' => Node::WordB(true),
                    'B' => Node::WordB(false),
                    '1'..='9' => { self.i -= 1; Node::BackRef(self.number().unwrap_or(1)) }
                    'k' if self.peek() == Some('<') => {
                        self.i += 1;
                        let st = self.i;
                        while self.peek().is_some_and(|c| c != '>') { self.i += 1; }
                        let n: String = self.s[st..self.i].iter().collect();
                        self.i += 1;
                        let idx = self.names.iter().find(|x| x.0 == n).map(|x| x.1).unwrap_or(0);
                        Node::BackRef(idx)
                    }
                    e => Node::Char(self.escape_char(e)?),
                }
            }
            c => Node::Char(c),
        })
    }
}

fn vec_one<T>(x: T) -> Vec<T> { let mut v = Vec::new(); v.push(x); v }

fn is_word(c: char) -> bool { c.is_ascii_alphanumeric() || c == '_' }
fn fold(c: char) -> char { if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) } }

impl Regex {
    pub fn new(source: &str, flags: &str) -> Result<Regex, &'static str> {
        for f in flags.chars() { if !"gimsuyd".contains(f) { return Err("flag de regex inválida"); } }
        let s: Vec<char> = source.chars().collect();
        let mut p = P { s: &s, i: 0, groups: 0, names: Vec::new() };
        let node = p.alt()?;
        if p.i < s.len() { return Err("')' sobrando na regex"); }
        Ok(Regex { node, groups: p.groups, names: p.names, icase: flags.contains('i'), multiline: flags.contains('m'), dotall: flags.contains('s'), global: flags.contains('g'), sticky: flags.contains('y'), source: source.into(), flags: flags.into() })
    }

    /// Procura a partir do caractere `start`. Devolve as posições (em caracteres) de cada grupo: [0] = o match inteiro.
    pub fn exec(&self, text: &[char], start: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let mut m = M { re: self, t: text, caps: alloc::vec![None; self.groups + 1], steps: 0, depth: 0 };
        let last = if self.sticky { start } else { text.len() };
        for st in start..=last.min(text.len()) {
            m.caps.iter_mut().for_each(|c| *c = None);
            if let Some(end) = m.run(&self.node, st, &mut |_, e| Some(e)) {
                m.caps[0] = Some((st, end));
                return Some(m.caps);
            }
            if m.steps > MAX_STEPS { return None; }
        }
        None
    }
}

struct M<'a> { re: &'a Regex, t: &'a [char], caps: Vec<Option<(usize, usize)>>, steps: usize, depth: usize }
/// Recursão máxima do casador (a pilha da GUI é pequena); acima disso a busca falha em vez de estourar.
const MAX_DEPTH: usize = 2500;

impl<'a> M<'a> {
    fn class_match(&self, items: &[ClassItem], neg: bool, c: char) -> bool {
        let hit = items.iter().any(|it| match it {
            ClassItem::Range(a, b) => {
                (*a <= c && c <= *b) || (self.re.icase && { let f = fold(c); let u = if c.is_ascii() { c.to_ascii_uppercase() } else { c.to_uppercase().next().unwrap_or(c) }; (*a <= f && f <= *b) || (*a <= u && u <= *b) })
            }
            ClassItem::Digit(p) => c.is_ascii_digit() == *p,
            ClassItem::Word(p) => is_word(c) == *p,
            ClassItem::Space(p) => (c.is_whitespace() || c == '\u{feff}') == *p,
        });
        hit != neg
    }

    /// Casa `n` em `i`; em sucesso chama a continuação `k` com a posição final (retrocesso por continuações).
    fn run(&mut self, n: &Node, i: usize, k: &mut dyn FnMut(&mut M<'a>, usize) -> Option<usize>) -> Option<usize> {
        self.steps += 1;
        if self.steps > MAX_STEPS || self.depth > MAX_DEPTH { return None; }
        self.depth += 1;
        let r = self.run_inner(n, i, k);
        self.depth -= 1;
        r
    }

    /// Um caractere casa com um nó de um caractere só (`a`, `.`, `[a-z]`)?
    fn one(&self, n: &Node, i: usize) -> bool {
        let Some(&x) = self.t.get(i) else { return false };
        match n {
            Node::Char(c) => x == *c || (self.re.icase && fold(x) == fold(*c)),
            Node::Any => self.re.dotall || !matches!(x, '\n' | '\r' | '\u{2028}' | '\u{2029}'),
            Node::Class(items, neg) => self.class_match(items, *neg, x),
            _ => false,
        }
    }

    fn run_inner(&mut self, n: &Node, i: usize, k: &mut dyn FnMut(&mut M<'a>, usize) -> Option<usize>) -> Option<usize> {
        match n {
            Node::Char(c) => { let x = *self.t.get(i)?; if x == *c || (self.re.icase && fold(x) == fold(*c)) { k(self, i + 1) } else { None } }
            Node::Any => { let x = *self.t.get(i)?; if self.re.dotall || !matches!(x, '\n' | '\r' | '\u{2028}' | '\u{2029}') { k(self, i + 1) } else { None } }
            Node::Class(items, neg) => { let x = *self.t.get(i)?; if self.class_match(items, *neg, x) { k(self, i + 1) } else { None } }
            Node::Start => if i == 0 || (self.re.multiline && matches!(self.t[i - 1], '\n' | '\r')) { k(self, i) } else { None },
            Node::End => if i == self.t.len() || (self.re.multiline && matches!(self.t[i], '\n' | '\r')) { k(self, i) } else { None },
            Node::WordB(want) => {
                let a = i > 0 && is_word(self.t[i - 1]);
                let b = i < self.t.len() && is_word(self.t[i]);
                if (a != b) == *want { k(self, i) } else { None }
            }
            Node::BackRef(g) => {
                let Some(Some((s, e))) = self.caps.get(*g).copied() else { return k(self, i) };
                let len = e - s;
                if i + len > self.t.len() { return None; }
                for j in 0..len { let (a, b) = (self.t[s + j], self.t[i + j]); if a != b && !(self.re.icase && fold(a) == fold(b)) { return None; } }
                k(self, i + len)
            }
            Node::Group(inner, idx) => {
                let idx = *idx;
                let saved = idx.map(|g| self.caps[g]);
                let r = self.run(inner, i, &mut |m, e| {
                    let old = idx.map(|g| m.caps[g]);
                    if let Some(g) = idx { m.caps[g] = Some((i, e)); }
                    let r = k(m, e);
                    if r.is_none() { if let (Some(g), Some(o)) = (idx, old) { m.caps[g] = o; } }
                    r
                });
                if r.is_none() { if let (Some(g), Some(s)) = (idx, saved) { self.caps[g] = s; } }
                r
            }
            Node::Look(inner, pos, behind) => {
                let found = if *behind {
                    (0..=i).rev().any(|st| { let mut ok = false; self.run(inner, st, &mut |_, e| if e == i { ok = true; Some(e) } else { None }); ok })
                } else { self.run(inner, i, &mut |_, e| Some(e)).is_some() };
                if found == *pos { k(self, i) } else { None }
            }
            Node::Concat(v) => self.seq(v, 0, i, k),
            Node::Alt(v) => { for alt in v { if let Some(r) = self.run(alt, i, k) { return Some(r); } } None }
            Node::Repeat(inner, min, max, greedy) => {
                if matches!(**inner, Node::Char(_) | Node::Any | Node::Class(..)) {
                    // `a*`, `.+`, `\s{2,}`: conta quantos casam de uma vez e recua um a um (sem recursão por caractere)
                    let mut n = 0;
                    while n < *max && self.one(inner, i + n) { n += 1; }
                    if n < *min { return None; }
                    if *greedy {
                        let mut c = n;
                        loop { self.steps += 1; if self.steps > MAX_STEPS { return None; } if let Some(r) = k(self, i + c) { return Some(r); } if c == *min { return None; } c -= 1; }
                    } else {
                        for c in *min..=n { self.steps += 1; if self.steps > MAX_STEPS { return None; } if let Some(r) = k(self, i + c) { return Some(r); } }
                        return None;
                    }
                }
                self.rep(inner, *min, *max, *greedy, i, 0, k)
            }
        }
    }

    fn seq(&mut self, v: &[Node], j: usize, i: usize, k: &mut dyn FnMut(&mut M<'a>, usize) -> Option<usize>) -> Option<usize> {
        if j == v.len() { return k(self, i); }
        self.run(&v[j], i, &mut |m, e| m.seq(v, j + 1, e, k))
    }

    #[allow(clippy::too_many_arguments)]
    fn rep(&mut self, inner: &Node, min: usize, max: usize, greedy: bool, i: usize, count: usize, k: &mut dyn FnMut(&mut M<'a>, usize) -> Option<usize>) -> Option<usize> {
        if count < min { return self.run(inner, i, &mut |m, e| if e == i && count >= min { None } else { m.rep(inner, min, max, greedy, e, count + 1, k) }); }
        if greedy {
            if count < max {
                if let Some(r) = self.run(inner, i, &mut |m, e| if e == i { None } else { m.rep(inner, min, max, greedy, e, count + 1, k) }) { return Some(r); }
            }
            k(self, i)
        } else {
            if let Some(r) = k(self, i) { return Some(r); }
            if count < max { self.run(inner, i, &mut |m, e| if e == i { None } else { m.rep(inner, min, max, greedy, e, count + 1, k) }) } else { None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn find(re: &str, f: &str, t: &str) -> Option<(usize, usize)> { let r = Regex::new(re, f).unwrap(); let c: Vec<char> = t.chars().collect(); r.exec(&c, 0).and_then(|m| m[0]) }
    #[test]
    fn basics() {
        assert_eq!(find("b+", "", "abbbc"), Some((1, 4)));
        assert_eq!(find("b+?", "", "abbbc"), Some((1, 2)));
        assert_eq!(find("^\\d{3}-\\d{4}$", "", "555-1234"), Some((0, 8)));
        assert_eq!(find("[a-z]+@[a-z]+\\.com", "", "mail: ana@site.com!"), Some((6, 18)));
        assert_eq!(find("HELLO", "i", "say hello"), Some((4, 9)));
        assert_eq!(find("(a|ab)(c|bcd)(d*)", "", "abcd"), Some((0, 4)));
        assert_eq!(find("\\bfoo\\b", "", "a foo b"), Some((2, 5)));
        assert_eq!(find("(\\w)\\1", "", "abccd"), Some((2, 4)));
        assert_eq!(find("x(?=y)", "", "xzxy"), Some((2, 3)));
        assert_eq!(find("(?<!a)b", "", "abcb"), Some((3, 4)));
        assert_eq!(find("^b", "m", "a\nb"), Some((2, 3)));
        assert_eq!(find("a.c", "", "a\nc abc"), Some((4, 7)));
        assert_eq!(find("[^0-9]+", "", "123abc456"), Some((3, 6)));
        let r = Regex::new("(?<ano>\\d{4})-(?<mes>\\d\\d)", "").unwrap();
        let t: Vec<char> = "em 2026-11 ok".chars().collect();
        let m = r.exec(&t, 0).unwrap();
        assert_eq!((m[1], m[2], r.names.len()), (Some((3, 7)), Some((8, 10)), 2));
        // catastrófica não trava
        let r = Regex::new("(a+)+b", "").unwrap();
        let t: Vec<char> = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaac".chars().collect();
        assert!(r.exec(&t, 0).is_none());
        assert!(Regex::new("(a", "").is_err());
        // textos longos com repetição de um caractere não recursam por caractere
        let long: Vec<char> = core::iter::repeat_n('a', 200_000).chain("b".chars()).collect();
        assert_eq!(Regex::new("a*b", "").unwrap().exec(&long, 0).and_then(|m| m[0]), Some((0, 200_001)));
        assert_eq!(Regex::new("\\s+$", "").unwrap().exec(&"x   ".chars().collect::<Vec<_>>(), 0).and_then(|m| m[0]), Some((1, 4)));
    }
}
