//! Tokenizador HTML5 (especificação HTML, §13.2.5), guiado pelo construtor da árvore: ele muda o estado
//! (`RcData`, `RawText`, `ScriptData`, `PlainText`) depois de certas marcas de início e liga o `CDATA` no conteúdo
//! estrangeiro (SVG/MathML).
use crate::entities::ENTITIES;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr { pub name: String, pub value: String }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Doctype { name: Option<String>, public: Option<String>, system: Option<String>, force_quirks: bool },
    Start { name: String, attrs: Vec<Attr>, self_closing: bool },
    End { name: String },
    Comment(String),
    Char(char),
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Data, RcData, RawText, ScriptData, PlainText, TagOpen, EndTagOpen, TagName,
    RcDataLt, RcDataEndOpen, RcDataEndName, RawTextLt, RawTextEndOpen, RawTextEndName,
    ScriptLt, ScriptEndOpen, ScriptEndName, ScriptEscapeStart, ScriptEscapeStartDash, ScriptEscaped, ScriptEscapedDash,
    ScriptEscapedDashDash, ScriptEscapedLt, ScriptEscapedEndOpen, ScriptEscapedEndName, ScriptDoubleEscapeStart,
    ScriptDoubleEscaped, ScriptDoubleEscapedDash, ScriptDoubleEscapedDashDash, ScriptDoubleEscapedLt, ScriptDoubleEscapeEnd,
    BeforeAttrName, AttrName, AfterAttrName, BeforeAttrValue, AttrValueDq, AttrValueSq, AttrValueUnq, AfterAttrValueQuoted,
    SelfClosingStart, BogusComment, MarkupDeclOpen, CommentStart, CommentStartDash, Comment, CommentLt, CommentLtBang,
    CommentLtBangDash, CommentLtBangDashDash, CommentEndDash, CommentEnd, CommentEndBang,
    Doctype, BeforeDoctypeName, DoctypeName, AfterDoctypeName, AfterDoctypePublicKw, BeforeDoctypePublicId,
    DoctypePublicIdDq, DoctypePublicIdSq, AfterDoctypePublicId, BetweenDoctypeIds, AfterDoctypeSystemKw,
    BeforeDoctypeSystemId, DoctypeSystemIdDq, DoctypeSystemIdSq, AfterDoctypeSystemId, BogusDoctype, CdataSection,
    CdataSectionBracket, CdataSectionEnd,
}

pub struct Tokenizer {
    input: Vec<char>,
    pos: usize,
    pub state: State,
    ret: State,
    pub last_start: String,
    /// O nó atual ajustado é estrangeiro: `<![CDATA[` vale.
    pub allow_cdata: bool,
    out: alloc::collections::VecDeque<Token>,
    // marca em construção
    tag_name: String, tag_end: bool, attrs: Vec<Attr>, self_closing: bool,
    attr_name: String, attr_value: String,
    comment: String,
    dt_name: Option<String>, dt_public: Option<String>, dt_system: Option<String>, dt_quirks: bool,
    tmp: String,
    eof_sent: bool,
    pub errors: usize,
}

fn is_ws(c: char) -> bool { matches!(c, '\t' | '\n' | '\x0C' | ' ') }

impl Tokenizer {
    pub fn new(src: &str) -> Tokenizer {
        // pré-processamento: CRLF e CR viram LF
        let mut input = Vec::with_capacity(src.len());
        let mut it = src.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\r' { if it.peek() == Some(&'\n') { it.next(); } input.push('\n'); } else { input.push(c); }
        }
        Tokenizer { input, pos: 0, state: State::Data, ret: State::Data, last_start: String::new(), allow_cdata: false, out: Default::default(),
            tag_name: String::new(), tag_end: false, attrs: Vec::new(), self_closing: false, attr_name: String::new(), attr_value: String::new(),
            comment: String::new(), dt_name: None, dt_public: None, dt_system: None, dt_quirks: false, tmp: String::new(), eof_sent: false, errors: 0 }
    }

    fn next_char(&mut self) -> Option<char> { let c = self.input.get(self.pos).copied(); if c.is_some() { self.pos += 1; } c }
    fn reconsume(&mut self) { self.pos -= 1; }
    fn peek_is(&self, s: &str, ci: bool) -> bool {
        let mut i = self.pos;
        for c in s.chars() {
            match self.input.get(i) { Some(&d) if (if ci { d.to_ascii_lowercase() == c } else { d == c }) => i += 1, _ => return false }
        }
        true
    }
    fn err(&mut self) { self.errors += 1; }
    fn emit(&mut self, t: Token) { self.out.push_back(t); }
    fn emit_str(&mut self, s: &str) { for c in s.chars() { self.out.push_back(Token::Char(c)); } }

    fn new_tag(&mut self, end: bool) { self.tag_name.clear(); self.tag_end = end; self.attrs.clear(); self.self_closing = false; }
    fn start_attr(&mut self) { self.finish_attr(); self.attr_name.clear(); self.attr_value.clear(); }
    fn finish_attr(&mut self) {
        if self.attr_name.is_empty() { return; }
        let name = core::mem::take(&mut self.attr_name);
        let value = core::mem::take(&mut self.attr_value);
        // atributo repetido: vale o primeiro
        if self.attrs.iter().any(|a| a.name == name) { self.errors += 1; } else { self.attrs.push(Attr { name, value }); }
    }
    fn emit_tag(&mut self) {
        self.finish_attr();
        let name = core::mem::take(&mut self.tag_name);
        if self.tag_end {
            self.emit(Token::End { name });
        } else {
            self.last_start = name.clone();
            let attrs = core::mem::take(&mut self.attrs);
            self.emit(Token::Start { name, attrs, self_closing: self.self_closing });
        }
    }
    fn appropriate_end(&self) -> bool { self.tag_end && self.tag_name == self.last_start }
    fn emit_doctype(&mut self) {
        let t = Token::Doctype { name: self.dt_name.take(), public: self.dt_public.take(), system: self.dt_system.take(), force_quirks: self.dt_quirks };
        self.dt_quirks = false;
        self.emit(t);
    }

    /// Referência de caractere (`&` já consumido). Devolve o texto a emitir.
    fn char_ref(&mut self, in_attr: bool) -> String {
        let start = self.pos;
        match self.input.get(self.pos).copied() {
            Some('#') => {
                self.pos += 1;
                let hex = matches!(self.input.get(self.pos), Some('x') | Some('X'));
                if hex { self.pos += 1; }
                let ds = self.pos;
                let mut v: u32 = 0;
                let mut over = false;
                while let Some(&c) = self.input.get(self.pos) {
                    let d = if hex { c.to_digit(16) } else { c.to_digit(10) };
                    match d { Some(d) => { v = v.saturating_mul(if hex { 16 } else { 10 }).saturating_add(d); if v > 0x10FFFF { over = true; } self.pos += 1; } None => break }
                }
                if self.pos == ds { self.err(); self.pos = start; return String::from("&"); }
                if self.input.get(self.pos) == Some(&';') { self.pos += 1; } else { self.err(); }
                let c = numeric(if over { 0x110000 } else { v });
                let mut s = String::new(); s.push(c); s
            }
            Some(c) if c.is_ascii_alphanumeric() => {
                // o maior nome da tabela que é prefixo do que vem
                let mut cand = String::new();
                let mut i = self.pos;
                while let Some(&c) = self.input.get(i) {
                    if cand.len() >= 40 { break; }
                    if c.is_ascii_alphanumeric() { cand.push(c); i += 1; } else { if c == ';' { cand.push(';'); } break; }
                }
                let mut best: Option<(usize, &str)> = None;
                for l in (1..=cand.len()).rev() {
                    if let Ok(k) = ENTITIES.binary_search_by(|e| e.0.cmp(&cand[..l])) { best = Some((l, ENTITIES[k].1)); break; }
                }
                match best {
                    Some((l, val)) => {
                        let ends_semi = cand[..l].ends_with(';');
                        let next = self.input.get(self.pos + l).copied();
                        if in_attr && !ends_semi && next.is_some_and(|n| n == '=' || n.is_ascii_alphanumeric()) {
                            return String::from("&");
                        }
                        if !ends_semi { self.err(); }
                        self.pos += l;
                        String::from(val)
                    }
                    None => String::from("&"),
                }
            }
            _ => String::from("&"),
        }
    }

    /// Próxima marca.
    pub fn next(&mut self) -> Token {
        loop {
            if let Some(t) = self.out.pop_front() { return t; }
            if self.eof_sent { return Token::Eof; }
            self.step();
        }
    }

    fn step(&mut self) {
        use State::*;
        let c = self.next_char();
        match self.state {
            Data => match c {
                Some('&') => { let s = self.char_ref(false); self.emit_str(&s); }
                Some('<') => self.state = TagOpen,
                Some('\0') => { self.err(); self.emit(Token::Char('\0')); }
                Some(c) => self.emit(Token::Char(c)),
                None => self.eof(),
            },
            RcData => match c {
                Some('&') => { let s = self.char_ref(false); self.emit_str(&s); }
                Some('<') => self.state = RcDataLt,
                Some('\0') => { self.err(); self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => self.emit(Token::Char(c)),
                None => self.eof(),
            },
            RawText => match c {
                Some('<') => self.state = RawTextLt,
                Some('\0') => { self.err(); self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => self.emit(Token::Char(c)),
                None => self.eof(),
            },
            ScriptData => match c {
                Some('<') => self.state = ScriptLt,
                Some('\0') => { self.err(); self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => self.emit(Token::Char(c)),
                None => self.eof(),
            },
            PlainText => match c {
                Some('\0') => { self.err(); self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => self.emit(Token::Char(c)),
                None => self.eof(),
            },
            TagOpen => match c {
                Some('!') => self.state = MarkupDeclOpen,
                Some('/') => self.state = EndTagOpen,
                Some(c) if c.is_ascii_alphabetic() => { self.new_tag(false); self.reconsume(); self.state = TagName; }
                Some('?') => { self.err(); self.comment.clear(); self.reconsume(); self.state = BogusComment; }
                None => { self.err(); self.emit(Token::Char('<')); self.eof(); }
                Some(_) => { self.err(); self.emit(Token::Char('<')); self.reconsume(); self.state = Data; }
            },
            EndTagOpen => match c {
                Some(c) if c.is_ascii_alphabetic() => { self.new_tag(true); self.reconsume(); self.state = TagName; }
                Some('>') => { self.err(); self.state = Data; }
                None => { self.err(); self.emit_str("</"); self.eof(); }
                Some(_) => { self.err(); self.comment.clear(); self.reconsume(); self.state = BogusComment; }
            },
            TagName => match c {
                Some(c) if is_ws(c) => self.state = BeforeAttrName,
                Some('/') => self.state = SelfClosingStart,
                Some('>') => { self.state = Data; self.emit_tag(); }
                Some('\0') => { self.err(); self.tag_name.push('\u{FFFD}'); }
                Some(c) => self.tag_name.push(c.to_ascii_lowercase()),
                None => { self.err(); self.eof(); }
            },
            RcDataLt => self.lt(c, RcDataEndOpen, RcData),
            RawTextLt => self.lt(c, RawTextEndOpen, RawText),
            RcDataEndOpen => self.end_open(c, RcDataEndName, RcData),
            RawTextEndOpen => self.end_open(c, RawTextEndName, RawText),
            ScriptEndOpen => self.end_open(c, ScriptEndName, ScriptData),
            RcDataEndName => self.end_name(c, RcData),
            RawTextEndName => self.end_name(c, RawText),
            ScriptEndName => self.end_name(c, ScriptData),
            ScriptLt => match c {
                Some('/') => { self.tmp.clear(); self.state = ScriptEndOpen; }
                Some('!') => { self.state = ScriptEscapeStart; self.emit_str("<!"); }
                _ => { self.emit(Token::Char('<')); if c.is_some() { self.reconsume(); } self.state = ScriptData; }
            },
            ScriptEscapeStart => match c {
                Some('-') => { self.state = ScriptEscapeStartDash; self.emit(Token::Char('-')); }
                _ => { if c.is_some() { self.reconsume(); } self.state = ScriptData; }
            },
            ScriptEscapeStartDash => match c {
                Some('-') => { self.state = ScriptEscapedDashDash; self.emit(Token::Char('-')); }
                _ => { if c.is_some() { self.reconsume(); } self.state = ScriptData; }
            },
            ScriptEscaped => match c {
                Some('-') => { self.state = ScriptEscapedDash; self.emit(Token::Char('-')); }
                Some('<') => self.state = ScriptEscapedLt,
                Some('\0') => { self.err(); self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => self.emit(Token::Char(c)),
                None => { self.err(); self.eof(); }
            },
            ScriptEscapedDash => match c {
                Some('-') => { self.state = ScriptEscapedDashDash; self.emit(Token::Char('-')); }
                Some('<') => self.state = ScriptEscapedLt,
                Some('\0') => { self.err(); self.state = ScriptEscaped; self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => { self.state = ScriptEscaped; self.emit(Token::Char(c)); }
                None => { self.err(); self.eof(); }
            },
            ScriptEscapedDashDash => match c {
                Some('-') => self.emit(Token::Char('-')),
                Some('<') => self.state = ScriptEscapedLt,
                Some('>') => { self.state = ScriptData; self.emit(Token::Char('>')); }
                Some('\0') => { self.err(); self.state = ScriptEscaped; self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => { self.state = ScriptEscaped; self.emit(Token::Char(c)); }
                None => { self.err(); self.eof(); }
            },
            ScriptEscapedLt => match c {
                Some('/') => { self.tmp.clear(); self.state = ScriptEscapedEndOpen; }
                Some(c) if c.is_ascii_alphabetic() => { self.tmp.clear(); self.emit(Token::Char('<')); self.reconsume(); self.state = ScriptDoubleEscapeStart; }
                _ => { self.emit(Token::Char('<')); if c.is_some() { self.reconsume(); } self.state = ScriptEscaped; }
            },
            ScriptEscapedEndOpen => self.end_open(c, ScriptEscapedEndName, ScriptEscaped),
            ScriptEscapedEndName => self.end_name(c, ScriptEscaped),
            ScriptDoubleEscapeStart => match c {
                Some(c) if is_ws(c) || c == '/' || c == '>' => { self.state = if self.tmp == "script" { ScriptDoubleEscaped } else { ScriptEscaped }; self.emit(Token::Char(c)); }
                Some(c) if c.is_ascii_alphabetic() => { self.tmp.push(c.to_ascii_lowercase()); self.emit(Token::Char(c)); }
                _ => { if c.is_some() { self.reconsume(); } self.state = ScriptEscaped; }
            },
            ScriptDoubleEscaped => match c {
                Some('-') => { self.state = ScriptDoubleEscapedDash; self.emit(Token::Char('-')); }
                Some('<') => { self.state = ScriptDoubleEscapedLt; self.emit(Token::Char('<')); }
                Some('\0') => { self.err(); self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => self.emit(Token::Char(c)),
                None => { self.err(); self.eof(); }
            },
            ScriptDoubleEscapedDash => match c {
                Some('-') => { self.state = ScriptDoubleEscapedDashDash; self.emit(Token::Char('-')); }
                Some('<') => { self.state = ScriptDoubleEscapedLt; self.emit(Token::Char('<')); }
                Some('\0') => { self.err(); self.state = ScriptDoubleEscaped; self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => { self.state = ScriptDoubleEscaped; self.emit(Token::Char(c)); }
                None => { self.err(); self.eof(); }
            },
            ScriptDoubleEscapedDashDash => match c {
                Some('-') => self.emit(Token::Char('-')),
                Some('<') => { self.state = ScriptDoubleEscapedLt; self.emit(Token::Char('<')); }
                Some('>') => { self.state = ScriptData; self.emit(Token::Char('>')); }
                Some('\0') => { self.err(); self.state = ScriptDoubleEscaped; self.emit(Token::Char('\u{FFFD}')); }
                Some(c) => { self.state = ScriptDoubleEscaped; self.emit(Token::Char(c)); }
                None => { self.err(); self.eof(); }
            },
            ScriptDoubleEscapedLt => match c {
                Some('/') => { self.tmp.clear(); self.state = ScriptDoubleEscapeEnd; self.emit(Token::Char('/')); }
                _ => { if c.is_some() { self.reconsume(); } self.state = ScriptDoubleEscaped; }
            },
            ScriptDoubleEscapeEnd => match c {
                Some(c) if is_ws(c) || c == '/' || c == '>' => { self.state = if self.tmp == "script" { ScriptEscaped } else { ScriptDoubleEscaped }; self.emit(Token::Char(c)); }
                Some(c) if c.is_ascii_alphabetic() => { self.tmp.push(c.to_ascii_lowercase()); self.emit(Token::Char(c)); }
                _ => { if c.is_some() { self.reconsume(); } self.state = ScriptDoubleEscaped; }
            },
            BeforeAttrName => match c {
                Some(c) if is_ws(c) => {}
                Some('/') | Some('>') => { self.reconsume(); self.state = AfterAttrName; }
                None => { self.err(); self.eof(); }
                Some('=') => { self.err(); self.start_attr(); self.attr_name.push('='); self.state = AttrName; }
                Some(_) => { self.start_attr(); self.reconsume(); self.state = AttrName; }
            },
            AttrName => match c {
                Some(c) if is_ws(c) || c == '/' || c == '>' => { self.reconsume(); self.state = AfterAttrName; }
                None => { self.state = AfterAttrName; self.err(); self.eof(); }
                Some('=') => self.state = BeforeAttrValue,
                Some('\0') => { self.err(); self.attr_name.push('\u{FFFD}'); }
                Some(c) => { if matches!(c, '"' | '\'' | '<') { self.err(); } self.attr_name.push(c.to_ascii_lowercase()); }
            },
            AfterAttrName => match c {
                Some(c) if is_ws(c) => {}
                Some('/') => self.state = SelfClosingStart,
                Some('=') => self.state = BeforeAttrValue,
                Some('>') => { self.state = Data; self.emit_tag(); }
                None => { self.err(); self.eof(); }
                Some(_) => { self.start_attr(); self.reconsume(); self.state = AttrName; }
            },
            BeforeAttrValue => match c {
                Some(c) if is_ws(c) => {}
                Some('"') => self.state = AttrValueDq,
                Some('\'') => self.state = AttrValueSq,
                Some('>') => { self.err(); self.state = Data; self.emit_tag(); }
                _ => { if c.is_some() { self.reconsume(); } self.state = AttrValueUnq; }
            },
            AttrValueDq | AttrValueSq => {
                let q = if self.state == AttrValueDq { '"' } else { '\'' };
                match c {
                    Some(x) if x == q => self.state = AfterAttrValueQuoted,
                    Some('&') => { let s = self.char_ref(true); self.attr_value.push_str(&s); }
                    Some('\0') => { self.err(); self.attr_value.push('\u{FFFD}'); }
                    Some(x) => self.attr_value.push(x),
                    None => { self.err(); self.eof(); }
                }
            }
            AttrValueUnq => match c {
                Some(c) if is_ws(c) => self.state = BeforeAttrName,
                Some('&') => { let s = self.char_ref(true); self.attr_value.push_str(&s); }
                Some('>') => { self.state = Data; self.emit_tag(); }
                Some('\0') => { self.err(); self.attr_value.push('\u{FFFD}'); }
                Some(c) => { if matches!(c, '"' | '\'' | '<' | '=' | '`') { self.err(); } self.attr_value.push(c); }
                None => { self.err(); self.eof(); }
            },
            AfterAttrValueQuoted => match c {
                Some(c) if is_ws(c) => self.state = BeforeAttrName,
                Some('/') => self.state = SelfClosingStart,
                Some('>') => { self.state = Data; self.emit_tag(); }
                None => { self.err(); self.eof(); }
                Some(_) => { self.err(); self.reconsume(); self.state = BeforeAttrName; }
            },
            SelfClosingStart => match c {
                Some('>') => { self.self_closing = true; self.state = Data; self.emit_tag(); }
                None => { self.err(); self.eof(); }
                Some(_) => { self.err(); self.reconsume(); self.state = BeforeAttrName; }
            },
            BogusComment => match c {
                Some('>') => { self.state = Data; let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); }
                None => { let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); self.eof(); }
                Some('\0') => self.comment.push('\u{FFFD}'),
                Some(c) => self.comment.push(c),
            },
            MarkupDeclOpen => {
                if c.is_some() { self.reconsume(); }
                if self.peek_is("--", false) { self.pos += 2; self.comment.clear(); self.state = CommentStart; }
                else if self.peek_is("doctype", true) { self.pos += 7; self.state = Doctype; }
                else if self.peek_is("[CDATA[", false) {
                    self.pos += 7;
                    if self.allow_cdata { self.state = CdataSection; } else { self.err(); self.comment = String::from("[CDATA["); self.state = BogusComment; }
                } else { self.err(); self.comment.clear(); self.state = BogusComment; }
            }
            CommentStart => match c {
                Some('-') => self.state = CommentStartDash,
                Some('>') => { self.err(); self.state = Data; let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); }
                _ => { if c.is_some() { self.reconsume(); } self.state = Comment; }
            },
            CommentStartDash => match c {
                Some('-') => self.state = CommentEnd,
                Some('>') => { self.err(); self.state = Data; let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); }
                None => { self.err(); let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); self.eof(); }
                Some(_) => { self.comment.push('-'); self.reconsume(); self.state = Comment; }
            },
            Comment => match c {
                Some('<') => { self.comment.push('<'); self.state = CommentLt; }
                Some('-') => self.state = CommentEndDash,
                Some('\0') => { self.err(); self.comment.push('\u{FFFD}'); }
                Some(c) => self.comment.push(c),
                None => { self.err(); let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); self.eof(); }
            },
            CommentLt => match c {
                Some('!') => { self.comment.push('!'); self.state = CommentLtBang; }
                Some('<') => self.comment.push('<'),
                _ => { if c.is_some() { self.reconsume(); } self.state = Comment; }
            },
            CommentLtBang => match c { Some('-') => self.state = CommentLtBangDash, _ => { if c.is_some() { self.reconsume(); } self.state = Comment; } },
            CommentLtBangDash => match c { Some('-') => self.state = CommentLtBangDashDash, _ => { if c.is_some() { self.reconsume(); } self.state = CommentEndDash; } },
            CommentLtBangDashDash => { if c.is_some() { self.reconsume(); } if !matches!(c, Some('>') | None) { self.err(); } self.state = CommentEnd; }
            CommentEndDash => match c {
                Some('-') => self.state = CommentEnd,
                None => { self.err(); let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); self.eof(); }
                Some(_) => { self.comment.push('-'); self.reconsume(); self.state = Comment; }
            },
            CommentEnd => match c {
                Some('>') => { self.state = Data; let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); }
                Some('!') => self.state = CommentEndBang,
                Some('-') => self.comment.push('-'),
                None => { self.err(); let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); self.eof(); }
                Some(_) => { self.comment.push_str("--"); self.reconsume(); self.state = Comment; }
            },
            CommentEndBang => match c {
                Some('-') => { self.comment.push_str("--!"); self.state = CommentEndDash; }
                Some('>') => { self.err(); self.state = Data; let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); }
                None => { self.err(); let t = core::mem::take(&mut self.comment); self.emit(Token::Comment(t)); self.eof(); }
                Some(_) => { self.comment.push_str("--!"); self.reconsume(); self.state = Comment; }
            },
            Doctype => match c {
                Some(c) if is_ws(c) => self.state = BeforeDoctypeName,
                Some('>') => { self.reconsume(); self.state = BeforeDoctypeName; }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some(_) => { self.err(); self.reconsume(); self.state = BeforeDoctypeName; }
            },
            BeforeDoctypeName => match c {
                Some(c) if is_ws(c) => {}
                Some('>') => { self.err(); self.dt_quirks = true; self.state = Data; self.emit_doctype(); }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some('\0') => { self.err(); self.dt_name = Some(String::from("\u{FFFD}")); self.state = DoctypeName; }
                Some(c) => { let mut s = String::new(); s.push(c.to_ascii_lowercase()); self.dt_name = Some(s); self.state = DoctypeName; }
            },
            DoctypeName => match c {
                Some(c) if is_ws(c) => self.state = AfterDoctypeName,
                Some('>') => { self.state = Data; self.emit_doctype(); }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some('\0') => { self.err(); if let Some(n) = self.dt_name.as_mut() { n.push('\u{FFFD}'); } }
                Some(c) => { if let Some(n) = self.dt_name.as_mut() { n.push(c.to_ascii_lowercase()); } }
            },
            AfterDoctypeName => match c {
                Some(c) if is_ws(c) => {}
                Some('>') => { self.state = Data; self.emit_doctype(); }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some(_) => {
                    self.reconsume();
                    if self.peek_is("public", true) { self.pos += 6; self.state = AfterDoctypePublicKw; }
                    else if self.peek_is("system", true) { self.pos += 6; self.state = AfterDoctypeSystemKw; }
                    else { self.err(); self.dt_quirks = true; self.pos += 1; self.state = BogusDoctype; }
                }
            },
            AfterDoctypePublicKw | BeforeDoctypePublicId => match c {
                Some(c) if is_ws(c) => { self.state = BeforeDoctypePublicId; }
                Some('"') => { if self.state == AfterDoctypePublicKw { self.err(); } self.dt_public = Some(String::new()); self.state = DoctypePublicIdDq; }
                Some('\'') => { if self.state == AfterDoctypePublicKw { self.err(); } self.dt_public = Some(String::new()); self.state = DoctypePublicIdSq; }
                Some('>') => { self.err(); self.dt_quirks = true; self.state = Data; self.emit_doctype(); }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some(_) => { self.err(); self.dt_quirks = true; self.reconsume(); self.state = BogusDoctype; }
            },
            DoctypePublicIdDq | DoctypePublicIdSq | DoctypeSystemIdDq | DoctypeSystemIdSq => {
                let (q, public) = match self.state { DoctypePublicIdDq => ('"', true), DoctypePublicIdSq => ('\'', true), DoctypeSystemIdDq => ('"', false), _ => ('\'', false) };
                match c {
                    Some(x) if x == q => self.state = if public { AfterDoctypePublicId } else { AfterDoctypeSystemId },
                    Some('>') => { self.err(); self.dt_quirks = true; self.state = Data; self.emit_doctype(); }
                    None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                    Some(x) => {
                        let x = if x == '\0' { '\u{FFFD}' } else { x };
                        let t = if public { self.dt_public.as_mut() } else { self.dt_system.as_mut() };
                        if let Some(t) = t { t.push(x); }
                    }
                }
            }
            AfterDoctypePublicId | BetweenDoctypeIds => match c {
                Some(c) if is_ws(c) => self.state = BetweenDoctypeIds,
                Some('>') => { self.state = Data; self.emit_doctype(); }
                Some('"') => { if self.state == AfterDoctypePublicId { self.err(); } self.dt_system = Some(String::new()); self.state = DoctypeSystemIdDq; }
                Some('\'') => { if self.state == AfterDoctypePublicId { self.err(); } self.dt_system = Some(String::new()); self.state = DoctypeSystemIdSq; }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some(_) => { self.err(); self.dt_quirks = true; self.reconsume(); self.state = BogusDoctype; }
            },
            AfterDoctypeSystemKw | BeforeDoctypeSystemId => match c {
                Some(c) if is_ws(c) => { self.state = BeforeDoctypeSystemId; }
                Some('"') => { if self.state == AfterDoctypeSystemKw { self.err(); } self.dt_system = Some(String::new()); self.state = DoctypeSystemIdDq; }
                Some('\'') => { if self.state == AfterDoctypeSystemKw { self.err(); } self.dt_system = Some(String::new()); self.state = DoctypeSystemIdSq; }
                Some('>') => { self.err(); self.dt_quirks = true; self.state = Data; self.emit_doctype(); }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some(_) => { self.err(); self.dt_quirks = true; self.reconsume(); self.state = BogusDoctype; }
            },
            AfterDoctypeSystemId => match c {
                Some(c) if is_ws(c) => {}
                Some('>') => { self.state = Data; self.emit_doctype(); }
                None => { self.err(); self.dt_quirks = true; self.emit_doctype(); self.eof(); }
                Some(_) => { self.err(); self.reconsume(); self.state = BogusDoctype; }
            },
            BogusDoctype => match c {
                Some('>') => { self.state = Data; self.emit_doctype(); }
                None => { self.emit_doctype(); self.eof(); }
                _ => {}
            },
            CdataSection => match c {
                Some(']') => self.state = CdataSectionBracket,
                Some(c) => self.emit(Token::Char(c)),
                None => { self.err(); self.eof(); }
            },
            CdataSectionBracket => match c { Some(']') => self.state = CdataSectionEnd, _ => { self.emit(Token::Char(']')); if c.is_some() { self.reconsume(); } self.state = CdataSection; } },
            CdataSectionEnd => match c {
                Some(']') => self.emit(Token::Char(']')),
                Some('>') => self.state = Data,
                _ => { self.emit_str("]]"); if c.is_some() { self.reconsume(); } self.state = CdataSection; }
            },
        }
        let _ = self.ret;
    }

    fn lt(&mut self, c: Option<char>, end_open: State, back: State) {
        match c {
            Some('/') => { self.tmp.clear(); self.state = end_open; }
            _ => { self.emit(Token::Char('<')); if c.is_some() { self.reconsume(); } self.state = back; }
        }
    }
    fn end_open(&mut self, c: Option<char>, name: State, back: State) {
        match c {
            Some(x) if x.is_ascii_alphabetic() => { self.new_tag(true); self.reconsume(); self.state = name; }
            _ => { self.emit_str("</"); if c.is_some() { self.reconsume(); } self.state = back; }
        }
    }
    fn end_name(&mut self, c: Option<char>, back: State) {
        match c {
            Some(x) if (is_ws(x) || x == '/' || x == '>') && self.appropriate_end() => {
                match x { '/' => self.state = State::SelfClosingStart, '>' => { self.state = State::Data; self.emit_tag(); } _ => self.state = State::BeforeAttrName }
            }
            Some(x) if x.is_ascii_alphabetic() => { self.tag_name.push(x.to_ascii_lowercase()); self.tmp.push(x); }
            _ => {
                let t = alloc::format!("</{}", self.tmp);
                self.emit_str(&t);
                if c.is_some() { self.reconsume(); }
                self.state = back;
            }
        }
    }
    fn eof(&mut self) { self.emit(Token::Eof); self.eof_sent = true; }
}

/// Referência numérica (§13.2.5.80).
fn numeric(v: u32) -> char {
    const C1: [(u32, u32); 27] = [(0x80, 0x20AC), (0x82, 0x201A), (0x83, 0x0192), (0x84, 0x201E), (0x85, 0x2026), (0x86, 0x2020), (0x87, 0x2021), (0x88, 0x02C6), (0x89, 0x2030),
        (0x8A, 0x0160), (0x8B, 0x2039), (0x8C, 0x0152), (0x8E, 0x017D), (0x91, 0x2018), (0x92, 0x2019), (0x93, 0x201C), (0x94, 0x201D), (0x95, 0x2022), (0x96, 0x2013),
        (0x97, 0x2014), (0x98, 0x02DC), (0x99, 0x2122), (0x9A, 0x0161), (0x9B, 0x203A), (0x9C, 0x0153), (0x9E, 0x017E), (0x9F, 0x0178)];
    if v == 0 || v > 0x10FFFF || (0xD800..=0xDFFF).contains(&v) { return '\u{FFFD}'; }
    if let Some(&(_, r)) = C1.iter().find(|e| e.0 == v) { return char::from_u32(r).unwrap_or('\u{FFFD}'); }
    char::from_u32(v).unwrap_or('\u{FFFD}')
}
