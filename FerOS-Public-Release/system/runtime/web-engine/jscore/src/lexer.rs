//! Léxico do JavaScript: números (decimal, hex, octal, binário, expoente, `_`), strings com escapes, templates
//! (`` `a${b}c` ``), regex literal (decidido pelo token anterior), comentários, e o "houve quebra de linha antes"
//! que a inserção automática de ponto e vírgula precisa.
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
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

const PUNCT: [&str; 54] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=",
    "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**",
    "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?",
];
const PUNCT1: [&str; 3] = [":", "=", "."];

pub const KEYWORDS: [&str; 36] = [
    "var", "let", "const", "function", "return", "if", "else", "for", "while", "do", "break", "continue", "new", "delete",
    "typeof", "instanceof", "in", "of", "this", "null", "true", "false", "throw", "try", "catch", "finally", "switch", "case",
    "default", "void", "class", "extends", "super", "async", "await", "yield",
];

fn kw(s: &str) -> Option<&'static str> { KEYWORDS.iter().copied().find(|k| *k == s) }

pub struct Lexer<'a> { src: &'a [u8], text: &'a str, pub pos: usize }

#[derive(Debug, Clone, PartialEq)]
pub struct LexError { pub pos: usize, pub msg: &'static str }

fn is_id_start(c: char) -> bool { c.is_alphabetic() || c == '_' || c == '$' }
fn is_id_part(c: char) -> bool { c.is_alphanumeric() || c == '_' || c == '$' || c == '\u{200c}' || c == '\u{200d}' }

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Lexer<'a> { Lexer { src: text.as_bytes(), text, pos: 0 } }

    fn peek(&self, k: usize) -> u8 { *self.src.get(self.pos + k).unwrap_or(&0) }
    fn ch(&self) -> Option<char> { self.text[self.pos..].chars().next() }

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
            else if c == '"' || c == '\'' { Tok::Str(self.string(c)?.into()) }
            else if c == '`' { self.template()? }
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
                else if let Some(p) = PUNCT.iter().chain(PUNCT1.iter()).find(|p| rest.starts_with(**p)) { self.pos += p.len(); Tok::P(p) }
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
            if self.peek(0) == b'n' { self.pos += 1; }
            return Ok(Tok::Num(v));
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
        if self.peek(0) == b'n' { self.pos += 1; }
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
                    prev_expr = match &t.tok { Tok::Num(_) | Tok::Str(_) | Tok::Template(..) | Tok::Regex(..) | Tok::Ident(_) => true, Tok::P(p) => matches!(*p, ")" | "]" | "}" | "this" | "null" | "true" | "false" | "super"), Tok::Eof => false };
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
