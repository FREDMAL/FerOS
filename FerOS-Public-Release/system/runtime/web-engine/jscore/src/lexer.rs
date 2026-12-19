//! Léxico do JavaScript: números (decimal, hex, octal, binário, expoente, `_`), strings com escapes, templates
//! (`` `a${b}c` ``), regex literal (decidido pelo token anterior), comentários, e o "houve quebra de linha antes"
//! que a inserção automática de ponto e vírgula precisa.
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    /// C31: literal `123n` (dígitos decimais, já convertidos de hexa/octal/binário).
    BigInt(alloc::rc::Rc<str>),
    Str(Rc<str>),
    /// Template: pedaços de texto (já sem escapes) e as expressões entre eles, ainda como código-fonte.
    Template(Vec<Rc<str>>, Vec<String>),
    Regex(Rc<str>, Rc<str>),
    Ident(Rc<str>),
    /// Palavra reservada ou pontuação.
    P(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token { pub tok: Tok, pub nl_before: bool, pub pos: usize }

#[cfg(test)]
const PUNCT: [&str; 54] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=",
    "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**",
    "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?",
];
#[cfg(test)]
const PUNCT1: [&str; 3] = [":", "=", "."];

pub const KEYWORDS: [&str; 36] = [
    "var", "let", "const", "function", "return", "if", "else", "for", "while", "do", "break", "continue", "new", "delete",
    "typeof", "instanceof", "in", "of", "this", "null", "true", "false", "throw", "try", "catch", "finally", "switch", "case",
    "default", "void", "class", "extends", "super", "async", "await", "yield",
];

/// C28: palavra reservada por `match` (o compilador separa pelo tamanho e pelos bytes; antes eram 36 comparações de texto
/// por identificador, e a análise de um script grande passava um quarto do tempo comparando textos).
fn kw(s: &str) -> Option<&'static str> {
    if s.len() < 2 || s.len() > 10 || !s.as_bytes()[0].is_ascii_lowercase() { return None; }
    Some(match s {
        "var" => "var", "let" => "let", "const" => "const", "function" => "function", "return" => "return", "if" => "if", "else" => "else",
        "for" => "for", "while" => "while", "do" => "do", "break" => "break", "continue" => "continue", "new" => "new", "delete" => "delete",
        "typeof" => "typeof", "instanceof" => "instanceof", "in" => "in", "of" => "of", "this" => "this", "null" => "null", "true" => "true",
        "false" => "false", "throw" => "throw", "try" => "try", "catch" => "catch", "finally" => "finally", "switch" => "switch", "case" => "case",
        "default" => "default", "void" => "void", "class" => "class", "extends" => "extends", "super" => "super", "async" => "async",
        "await" => "await", "yield" => "yield",
        _ => return None,
    })
}

/// C28: pontuação pelo primeiro byte (a mais longa que casa), sem percorrer a lista inteira.
fn punct(b: &[u8]) -> Option<&'static str> {
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let (c1, c2, c3) = (at(1), at(2), at(3));
    Some(match at(0) {
        b'>' => match (c1, c2, c3) { (b'>', b'>', b'=') => ">>>=", (b'>', b'>', _) => ">>>", (b'>', b'=', _) => ">>=", (b'>', _, _) => ">>", (b'=', _, _) => ">=", _ => ">" },
        b'.' => if c1 == b'.' && c2 == b'.' { "..." } else { "." },
        b'=' => match (c1, c2) { (b'=', b'=') => "===", (b'=', _) => "==", (b'>', _) => "=>", _ => "=" },
        b'!' => match (c1, c2) { (b'=', b'=') => "!==", (b'=', _) => "!=", _ => "!" },
        b'*' => match (c1, c2) { (b'*', b'=') => "**=", (b'*', _) => "**", (b'=', _) => "*=", _ => "*" },
        b'<' => match (c1, c2) { (b'<', b'=') => "<<=", (b'<', _) => "<<", (b'=', _) => "<=", _ => "<" },
        b'&' => match (c1, c2) { (b'&', b'=') => "&&=", (b'&', _) => "&&", (b'=', _) => "&=", _ => "&" },
        b'|' => match (c1, c2) { (b'|', b'=') => "||=", (b'|', _) => "||", (b'=', _) => "|=", _ => "|" },
        b'?' => match (c1, c2) { (b'?', b'=') => "??=", (b'?', _) => "??", (b'.', _) => "?.", _ => "?" },
        b'+' => match c1 { b'+' => "++", b'=' => "+=", _ => "+" },
        b'-' => match c1 { b'-' => "--", b'=' => "-=", _ => "-" },
        b'/' => if c1 == b'=' { "/=" } else { "/" },
        b'%' => if c1 == b'=' { "%=" } else { "%" },
        b'^' => if c1 == b'=' { "^=" } else { "^" },
        b'{' => "{", b'}' => "}", b'(' => "(", b')' => ")", b'[' => "[", b']' => "]", b';' => ";", b',' => ",", b'~' => "~", b':' => ":",
        _ => return None,
    })
}

pub struct Lexer<'a> {
    src: &'a [u8],
    text: &'a str,
    pub pos: usize,
    /// C28: nomes e strings curtas já vistos. Num script minificado os mesmos `a`, `b`, `e`, `t` se repetem
    /// milhares de vezes; com a tabela cada repetição custa um contador do `Rc`, não uma alocação nova.
    names: Vec<Option<Rc<str>>>,
}

const NAMES: usize = 2048;

#[derive(Debug, Clone, PartialEq)]
pub struct LexError { pub pos: usize, pub msg: &'static str }

fn is_id_start(c: char) -> bool { c.is_alphabetic() || c == '_' || c == '$' }
fn is_id_part(c: char) -> bool { c.is_alphanumeric() || c == '_' || c == '$' || c == '\u{200c}' || c == '\u{200d}' }

impl<'a> Lexer<'a> {
    /// C28: depois de um `(` em `pos`, diz se o parêntese que fecha é seguido de `=>` na mesma linha.
    /// `Some(false)` = certamente não é seta; `None` = não deu para saber (barra, crase ou fim), e o parser tenta do
    /// jeito antigo. Uma barra pode ser regex com `)` dentro, por isso ela desiste em vez de adivinhar.
    pub fn arrow_after_paren(&self, pos: usize) -> Option<bool> {
        let b = self.src;
        let mut i = pos;
        let mut depth = 1usize;
        while i < b.len() {
            match b[i] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        if b[i] != b')' { return Some(false); }
                        i += 1;
                        while i < b.len() && matches!(b[i], b' ' | b'\t') { i += 1; }
                        if i < b.len() && b[i] == b'/' { return None; }
                        return Some(b.get(i) == Some(&b'=') && b.get(i + 1) == Some(&b'>'));
                    }
                }
                q @ (b'"' | b'\'') => {
                    i += 1;
                    while i < b.len() && b[i] != q { if b[i] == b'\\' { i += 1; } else if b[i] == b'\n' { return None; } i += 1; }
                }
                b'/' | b'`' => return None,
                _ => {}
            }
            i += 1;
        }
        None
    }
    pub fn new(text: &'a str) -> Lexer<'a> { Lexer { src: text.as_bytes(), text, pos: 0, names: Vec::new() } }

    /// O mesmo `Rc<str>` para o mesmo texto (até 32 bytes); colisão na tabela só troca a entrada.
    fn intern(&mut self, t: &str) -> Rc<str> {
        if t.len() > 32 { return Rc::from(t); }
        if self.names.is_empty() { self.names.resize(NAMES, None); }
        let mut h: u32 = 0x811c_9dc5;
        for &b in t.as_bytes() { h = (h ^ b as u32).wrapping_mul(0x0100_0193); }
        let slot = &mut self.names[(h as usize) & (NAMES - 1)];
        if let Some(r) = slot { if &**r == t { return r.clone(); } }
        let r: Rc<str> = Rc::from(t);
        *slot = Some(r.clone());
        r
    }

    fn peek(&self, k: usize) -> u8 { *self.src.get(self.pos + k).unwrap_or(&0) }
    #[inline]
    fn ch(&self) -> Option<char> {
        // C28: ASCII (quase todo o código) sem decodificar UTF-8
        match self.src.get(self.pos) { None => None, Some(&b) if b < 0x80 => Some(b as char), Some(_) => self.text[self.pos..].chars().next() }
    }

    /// Pula espaços e comentários; devolve se passou por uma quebra de linha.
    fn skip(&mut self) -> Result<bool, LexError> {
        let mut nl = false;
        loop {
            let Some(c) = self.ch() else { return Ok(nl) };
            if c == '\n' || c == '\r' || c == '\u{2028}' || c == '\u{2029}' { nl = true; self.pos += c.len_utf8(); }
            else if c.is_whitespace() || c == '\u{feff}' { self.pos += c.len_utf8(); }
            else if c == '/' && self.peek(1) == b'/' { while self.pos < self.src.len() && self.src[self.pos] != b'\n' { self.pos += 1; } }
            else if c == '/' && self.peek(1) == b'*' {
                let Some(end) = self.text[self.pos + 2..].find("*/") else { return Err(LexError { pos: self.pos, msg: "comentário sem fim" }) };
                if self.text[self.pos..self.pos + 2 + end].contains('\n') { nl = true; }
                self.pos += end + 4;
            } else if c == '<' && self.text[self.pos..].starts_with("<!--") { while self.pos < self.src.len() && self.src[self.pos] != b'\n' { self.pos += 1; } }
            else if c == '-' && nl && self.text[self.pos..].starts_with("-->") { while self.pos < self.src.len() && self.src[self.pos] != b'\n' { self.pos += 1; } }
            else { return Ok(nl); }
        }
    }

    /// Próximo token. `regex_ok` = uma `/` aqui começa uma regex (o parser sabe pelo token anterior).
    pub fn next(&mut self, regex_ok: bool) -> Result<Token, LexError> {
        let nl = self.skip()?;
        let pos = self.pos;
        let Some(c) = self.ch() else { return Ok(Token { tok: Tok::Eof, nl_before: nl, pos }) };
        let tok = if c.is_ascii_digit() || (c == '.' && self.peek(1).is_ascii_digit()) { self.number()? }
            else if c == '"' || c == '\'' {
                // C28: string sem escape: o pedaço do texto direto (sem `String` no meio), curtas pela tabela
                let q = c as u8;
                let mut i = self.pos + 1;
                while i < self.src.len() && self.src[i] != q && self.src[i] != b'\\' && self.src[i] != b'\n' && self.src[i] != b'\r' { i += 1; }
                if i < self.src.len() && self.src[i] == q {
                    let start = self.pos + 1;
                    self.pos = i + 1;
                    Tok::Str(self.intern(&self.text[start..i]))
                } else { Tok::Str(self.string(c)?.into()) }
            }
            else if c == '`' { self.template()? }
            else if c.is_ascii_alphabetic() || c == '_' || c == '$' {
                // C28: nome só com ASCII: um pedaço do texto direto para o `Rc` (sem `String` no meio)
                let start = self.pos;
                let mut i = start;
                while i < self.src.len() && (self.src[i].is_ascii_alphanumeric() || self.src[i] == b'_' || self.src[i] == b'$') { i += 1; }
                if i == self.src.len() || (self.src[i] < 0x80 && self.src[i] != b'\\') {
                    self.pos = i;
                    let t = &self.text[start..i];
                    match kw(t) { Some(k) => Tok::P(k), None => Tok::Ident(self.intern(t)) }
                } else {
                    let s = self.ident()?;
                    match kw(&s) { Some(k) => Tok::P(k), None => Tok::Ident(s.into()) }
                }
            }
            else if is_id_start(c) || c == '\\' {
                let s = self.ident()?;
                match kw(&s) { Some(k) => Tok::P(k), None => Tok::Ident(s.into()) }
            }
            else if c == '/' && regex_ok { self.regex()? }
            else if c == '#' && self.peek(1) != b'!' { self.pos += 1; let s = self.ident()?; Tok::Ident(alloc::format!("#{s}").into()) }
            else if c == '#' && pos == 0 { while self.pos < self.src.len() && self.src[self.pos] != b'\n' { self.pos += 1; } return self.next(regex_ok); }
            else {
                let rest = &self.text[self.pos..];
                if rest.starts_with("?.") && self.peek(2).is_ascii_digit() { self.pos += 1; Tok::P("?") }
                else if let Some(p) = punct(rest.as_bytes()) { self.pos += p.len(); Tok::P(p) }
                else { return Err(LexError { pos, msg: "caractere inesperado" }); }
            };
        Ok(Token { tok, nl_before: nl, pos })
    }

    fn number(&mut self) -> Result<Tok, LexError> {
        let start = self.pos;
        let radix = if self.peek(0) == b'0' { match self.peek(1) | 0x20 { b'x' => 16, b'o' => 8, b'b' => 2, _ => 10 } } else { 10 };
        if radix != 10 {
            self.pos += 2;
            let mut v = 0f64;
            let mut any = false;
            while let Some(d) = (self.peek(0) as char).to_digit(radix).or(if self.peek(0) == b'_' { Some(99) } else { None }) {
                self.pos += 1;
                if d == 99 { continue; }
                v = v * radix as f64 + d as f64;
                any = true;
            }
            if !any { return Err(LexError { pos: start, msg: "número inválido" }); }
            if self.peek(0) == b'n' {
                let digits: String = core::str::from_utf8(&self.src[start + 2..self.pos]).unwrap_or("").chars().filter(|c| *c != '_').collect();
                self.pos += 1;
                let b = crate::bigint::BigInt::parse(&digits, radix).unwrap_or_default();
                return Ok(Tok::BigInt(alloc::rc::Rc::from(b.to_string_radix(10).as_str())));
            }
            return Ok(Tok::Num(v));
        }
        // C28: inteiro curto sem ponto, expoente, `_` nem `n` (o caso comum): sem `String` no meio
        {
            let mut i = self.pos;
            let mut v: u64 = 0;
            while i < self.src.len() && self.src[i].is_ascii_digit() && i - self.pos < 15 { v = v * 10 + (self.src[i] - b'0') as u64; i += 1; }
            let n = i - self.pos;
            let after = self.src.get(i).copied().unwrap_or(0);
            if n > 0 && n < 15 && !(after.is_ascii_digit() || matches!(after, b'.' | b'e' | b'E' | b'_' | b'n')) && (n == 1 || self.src[self.pos] != b'0') {
                self.pos = i;
                return Ok(Tok::Num(v as f64));
            }
        }
        let mut s = String::new();
        let mut seen_dot = false;
        let mut seen_e = false;
        loop {
            let c = self.peek(0);
            if c.is_ascii_digit() { s.push(c as char); }
            else if c == b'_' {}
            else if c == b'.' && !seen_dot && !seen_e { seen_dot = true; s.push('.'); }
            else if (c | 0x20) == b'e' && !seen_e { seen_e = true; s.push('e'); if matches!(self.peek(1), b'+' | b'-') { self.pos += 1; s.push(self.peek(0) as char); } }
            else { break; }
            self.pos += 1;
        }
        if self.peek(0) == b'n' {
            self.pos += 1;
            if seen_dot || seen_e || (s.len() > 1 && s.starts_with('0')) { return Err(LexError { pos: start, msg: "BigInt inválido" }); }
            return Ok(Tok::BigInt(alloc::rc::Rc::from(s.as_str())));
        }
        // legado: 0755 é octal
        if s.len() > 1 && s.starts_with('0') && s.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            return Ok(Tok::Num(s.bytes().fold(0f64, |a, b| a * 8.0 + (b - b'0') as f64)));
        }
        Ok(Tok::Num(parse_f64(&s).unwrap_or(f64::NAN)))
    }

    fn escape(&mut self, out: &mut String) -> Result<(), LexError> {
        // em `\`: pula a barra
        self.pos += 1;
        let Some(c) = self.ch() else { return Err(LexError { pos: self.pos, msg: "escape no fim" }) };
        self.pos += c.len_utf8();
        match c {
            'n' => out.push('\n'), 't' => out.push('\t'), 'r' => out.push('\r'), 'b' => out.push('\u{8}'), 'f' => out.push('\u{c}'), 'v' => out.push('\u{b}'),
            '0' if !self.peek(0).is_ascii_digit() => out.push('\0'),
            'x' => { let h = self.hex(2)?; out.push(char::from_u32(h).unwrap_or('\u{fffd}')); }
            'u' => {
                let cp = if self.peek(0) == b'{' {
                    self.pos += 1;
                    let end = self.text[self.pos..].find('}').ok_or(LexError { pos: self.pos, msg: "\\u{ sem fim" })?;
                    let v = u32::from_str_radix(&self.text[self.pos..self.pos + end], 16).map_err(|_| LexError { pos: self.pos, msg: "\\u inválido" })?;
                    self.pos += end + 1;
                    v
                } else { self.hex(4)? };
                // par substituto UTF-16
                if (0xD800..0xDC00).contains(&cp) && self.text[self.pos..].starts_with("\\u") {
                    let save = self.pos;
                    self.pos += 2;
                    match self.hex(4) { Ok(lo) if (0xDC00..0xE000).contains(&lo) => { out.push(char::from_u32(0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00)).unwrap_or('\u{fffd}')); return Ok(()); } _ => self.pos = save }
                }
                out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
            }
            '\r' => { if self.peek(0) == b'\n' { self.pos += 1; } }
            '\n' | '\u{2028}' | '\u{2029}' => {}
            c => out.push(c),
        }
        Ok(())
    }
    fn hex(&mut self, n: usize) -> Result<u32, LexError> {
        let s = self.text.get(self.pos..self.pos + n).ok_or(LexError { pos: self.pos, msg: "escape hexadecimal curto" })?;
        let v = u32::from_str_radix(s, 16).map_err(|_| LexError { pos: self.pos, msg: "escape hexadecimal inválido" })?;
        self.pos += n;
        Ok(v)
    }

    fn string(&mut self, q: char) -> Result<String, LexError> {
        let start = self.pos;
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.ch() else { return Err(LexError { pos: start, msg: "string sem fim" }) };
            if c == q { self.pos += 1; return Ok(out); }
            if c == '\\' { self.escape(&mut out)?; continue; }
            if c == '\n' { return Err(LexError { pos: start, msg: "string sem fim" }); }
            out.push(c);
            self.pos += c.len_utf8();
        }
    }

    fn template(&mut self) -> Result<Tok, LexError> {
        let start = self.pos;
        self.pos += 1;
        let mut parts = Vec::new();
        let mut exprs = Vec::new();
        let mut cur = String::new();
        loop {
            let Some(c) = self.ch() else { return Err(LexError { pos: start, msg: "template sem fim" }) };
            if c == '`' { self.pos += 1; parts.push(cur.into()); return Ok(Tok::Template(parts, exprs)); }
            if c == '\\' { self.escape(&mut cur)?; continue; }
            if c == '$' && self.peek(1) == b'{' {
                self.pos += 2;
                parts.push(core::mem::take(&mut cur).into());
                // acha o `}` que fecha lendo TOKENS de verdade (strings, regex como /"/g, comentários e templates
                // aninhados não confundem a contagem de chaves)
                let from = self.pos;
                let mut depth = 0usize;
                let mut prev_expr = false;
                let end = loop {
                    let t = self.next(!prev_expr).map_err(|_| LexError { pos: start, msg: "template sem fim" })?;
                    match &t.tok {
                        Tok::Eof => return Err(LexError { pos: start, msg: "template sem fim" }),
                        Tok::P("{") => depth += 1,
                        Tok::P("}") if depth == 0 => break t.pos,
                        Tok::P("}") => depth -= 1,
                        _ => {}
                    }
                    prev_expr = match &t.tok { Tok::Num(_) | Tok::BigInt(_) | Tok::Str(_) | Tok::Template(..) | Tok::Regex(..) | Tok::Ident(_) => true, Tok::P(p) => matches!(*p, ")" | "]" | "}" | "this" | "null" | "true" | "false" | "super"), Tok::Eof => false };
                };
                exprs.push(String::from(&self.text[from..end]));
                self.pos = end + 1;
                continue;
            }
            cur.push(c);
            self.pos += c.len_utf8();
        }
    }

    fn ident(&mut self) -> Result<String, LexError> {
        // C28: caminho rápido: só ASCII até o fim do nome (um pedaço do texto, sem empurrar caractere por caractere)
        let start = self.pos;
        let mut i = start;
        while i < self.src.len() && (self.src[i].is_ascii_alphanumeric() || self.src[i] == b'_' || self.src[i] == b'$') { i += 1; }
        if i > start && (i == self.src.len() || (self.src[i] < 0x80 && self.src[i] != b'\\')) { self.pos = i; return Ok(String::from(&self.text[start..i])); }
        let mut s = String::new();
        while let Some(c) = self.ch() {
            if c == '\\' && self.peek(1) == b'u' { self.escape(&mut s)?; continue; }
            if !is_id_part(c) { break; }
            s.push(c);
            self.pos += c.len_utf8();
        }
        if s.is_empty() { return Err(LexError { pos: self.pos, msg: "identificador vazio" }); }
        Ok(s)
    }

    fn regex(&mut self) -> Result<Tok, LexError> {
        let start = self.pos;
        self.pos += 1;
        let mut class = false;
        let from = self.pos;
        loop {
            let c = self.peek(0);
            if c == 0 || c == b'\n' { return Err(LexError { pos: start, msg: "regex sem fim" }); }
            if c == b'\\' { self.pos += 2; continue; }
            if c == b'[' { class = true; } else if c == b']' { class = false; } else if c == b'/' && !class { break; }
            self.pos += 1;
        }
        let body = String::from(&self.text[from..self.pos]);
        self.pos += 1;
        let fstart = self.pos;
        while self.peek(0).is_ascii_alphabetic() { self.pos += 1; }
        Ok(Tok::Regex(body.into(), self.text[fstart..self.pos].into()))
    }
}

/// `f64` de um texto decimal (sem `std`): parte inteira, fração e expoente, com arredondamento correto para os casos
/// comuns (via a conversão de `core`).
pub fn parse_f64(s: &str) -> Option<f64> { s.parse::<f64>().ok() }

#[cfg(test)]
mod tests {
    use super::*;
    /// C28: a pontuação pelo primeiro byte dá o mesmo que a lista antiga (a mais longa que casa) em todo prefixo.
    #[test]
    fn pontuacao_igual_a_lista() {
        let cs = b"><=!.*&|?+-/%^{}()[];,~:a ";
        for &a in cs { for &b in cs { for &c in cs { for &d in cs {
            let t = [a, b, c, d];
            let s = core::str::from_utf8(&t).unwrap();
            let velho = PUNCT.iter().chain(PUNCT1.iter()).find(|p| s.starts_with(**p)).copied();
            assert_eq!(punct(&t), velho, "{s:?}");
        } } } }
        for k in KEYWORDS { assert_eq!(kw(k), Some(k)); }
        for n in ["x", "variavel", "If", "classe", "$", "_a"] { assert_eq!(kw(n), None); }
    }
    #[test]
    fn nomes_ascii_e_unicode() {
        for (src, want) in [("abc_1$ ", "abc_1$"), ("ação+", "ação"), ("x\\u0041y", "xAy"), ("end", "end")] {
            let mut l = Lexer::new(src);
            assert_eq!(l.next(false).unwrap().tok, Tok::Ident(want.into()), "{src}");
        }
    }
}
