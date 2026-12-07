//! Parser do JavaScript (ES5 inteiro + o ES2015-2020 que as páginas mais usam): `let`/`const`, setas, classes,
//! templates, desestruturação, espalhamento, parâmetros padrão, `?.`, `??`, `**`, `async`/`await`, `for…of`,
//! rótulos, e a inserção automática de ponto e vírgula. Expressões por precedência (Pratt).
use crate::ast::*;
use crate::lexer::{LexError, Lexer, Tok, Token};
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq)]
pub struct SyntaxError { pub pos: usize, pub msg: String }

impl From<LexError> for SyntaxError { fn from(e: LexError) -> Self { SyntaxError { pos: e.pos, msg: e.msg.into() } } }

type R<T> = Result<T, SyntaxError>;

/// Aninhamento máximo de expressões/blocos (a pilha do Fer é pequena; código gerado patológico não derruba a GUI).
const MAX_DEPTH: usize = 400;

pub struct Parser<'a> {
    lx: Lexer<'a>,
    cur: Token,
    /// O último token consumido termina uma expressão (então uma `/` a seguir é divisão).
    prev_ends_expr: bool,
    depth: usize,
    in_func: bool,
    in_async: bool,
    in_generator: bool,
    uses_args: bool,
}

fn binprec(p: &str) -> Option<u8> {
    Some(match p {
        "??" => 1, "||" => 2, "&&" => 3, "|" => 4, "^" => 5, "&" => 6,
        "==" | "!=" | "===" | "!==" => 7, "<" | ">" | "<=" | ">=" | "instanceof" | "in" => 8,
        "<<" | ">>" | ">>>" => 9, "+" | "-" => 10, "*" | "/" | "%" => 11, "**" => 12,
        _ => return None,
    })
}

const ASSIGN_OPS: [&str; 16] = ["=", "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=", "||=", "??="];

/// Palavras reservadas que valem como identificador fora do seu contexto.
fn contextual(p: &str) -> bool { matches!(p, "of" | "async" | "await" | "yield" | "let") }

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> R<Parser<'a>> {
        let mut lx = Lexer::new(src);
        let cur = lx.next(true)?;
        Ok(Parser { lx, cur, prev_ends_expr: false, depth: 0, in_func: false, in_async: false, in_generator: false, uses_args: false })
    }

    fn err<T>(&self, msg: &str) -> R<T> { Err(SyntaxError { pos: self.cur.pos, msg: msg.into() }) }
    fn unexpected<T>(&self) -> R<T> {
        let what = match &self.cur.tok { Tok::P(p) => format!("'{p}'"), Tok::Ident(n) => format!("'{n}'"), Tok::Eof => "fim do código".into(), Tok::Num(_) => "número".into(), Tok::Str(_) => "string".into(), _ => "token".into() };
        self.err(&format!("{what} inesperado"))
    }

    fn ends_expr(t: &Tok) -> bool {
        match t { Tok::Num(_) | Tok::Str(_) | Tok::Template(..) | Tok::Regex(..) | Tok::Ident(_) => true, Tok::P(p) => matches!(*p, ")" | "]" | "}" | "this" | "null" | "true" | "false" | "super"), Tok::Eof => false }
    }
    fn bump(&mut self) -> R<Token> {
        self.prev_ends_expr = Self::ends_expr(&self.cur.tok);
        let next = self.lx.next(!self.prev_ends_expr)?;
        Ok(core::mem::replace(&mut self.cur, next))
    }
    fn is(&self, p: &str) -> bool { matches!(&self.cur.tok, Tok::P(x) if *x == p) }
    fn eat(&mut self, p: &str) -> R<bool> { if self.is(p) { self.bump()?; Ok(true) } else { Ok(false) } }
    fn expect(&mut self, p: &str) -> R<()> { if self.eat(p)? { Ok(()) } else { self.err(&format!("esperava '{p}'")) } }
    fn save(&self) -> (usize, Token, bool) { (self.lx.pos, self.cur.clone(), self.prev_ends_expr) }
    fn restore(&mut self, s: (usize, Token, bool)) { self.lx.pos = s.0; self.cur = s.1; self.prev_ends_expr = s.2; }

    /// Fim de instrução: `;`, ou (inserção automática) quebra de linha antes, `}` ou fim.
    fn semi(&mut self) -> R<()> {
        if self.eat(";")? { return Ok(()); }
        if self.cur.nl_before || self.is("}") || self.cur.tok == Tok::Eof { return Ok(()); }
        self.unexpected()
    }

    fn ident_name(&self) -> Option<Name> {
        match &self.cur.tok { Tok::Ident(n) => Some(n.clone()), Tok::P(p) if contextual(p) => Some(Rc::from(*p)), _ => None }
    }
    fn ident(&mut self) -> R<Name> {
        match self.ident_name() { Some(n) => { self.bump()?; Ok(n) } None => self.err("esperava um nome") }
    }
    /// Nome de propriedade depois de `.`: qualquer palavra, reservada ou não.
    fn prop_ident(&mut self) -> R<Name> {
        let n = match &self.cur.tok { Tok::Ident(n) => n.clone(), Tok::P(p) if p.chars().all(|c| c.is_ascii_alphabetic()) => Rc::from(*p), _ => return self.err("esperava o nome de uma propriedade") };
        self.bump()?;
        Ok(n)
    }

    fn enter(&mut self) -> R<()> { self.depth += 1; if self.depth > MAX_DEPTH { return self.err("código aninhado demais"); } Ok(()) }

    // ───────────── programa e instruções ─────────────

    pub fn program(&mut self) -> R<Vec<Stmt>> {
        let mut v = Vec::new();
        while self.cur.tok != Tok::Eof { v.push(self.stmt()?); }
        Ok(v)
    }

    fn block_body(&mut self) -> R<Vec<Stmt>> {
        self.expect("{")?;
        let mut v = Vec::new();
        while !self.is("}") {
            if self.cur.tok == Tok::Eof { return self.err("bloco sem '}'"); }
            v.push(self.stmt()?);
        }
        self.bump()?;
        Ok(v)
    }

    fn stmt(&mut self) -> R<Stmt> {
        self.enter()?;
        let r = self.stmt_inner();
        self.depth -= 1;
        r
    }

    fn stmt_inner(&mut self) -> R<Stmt> {
        let Tok::P(p) = self.cur.tok.clone() else {
            // rótulo `nome:`
            if let Tok::Ident(n) = &self.cur.tok {
                let n = n.clone();
                let s = self.save();
                self.bump()?;
                if self.eat(":")? { let body = self.stmt()?; return Ok(Stmt::Labeled(n, Box::new(body))); }
                if &*n == "with" && self.eat("(")? {
                    let o = self.expr()?;
                    self.expect(")")?;
                    return Ok(Stmt::With(o, Box::new(self.stmt()?)));
                }
                self.restore(s);
            }
            let e = self.expr()?;
            self.semi()?;
            return Ok(Stmt::Expr(e));
        };
        match p {
            "{" => Ok(Stmt::Block(self.block_body()?)),
            ";" => { self.bump()?; Ok(Stmt::Empty) }
            "var" | "const" => { self.bump()?; let k = if p == "var" { VarKind::Var } else { VarKind::Const }; let d = self.var_decls(k, false)?; self.semi()?; Ok(Stmt::Var(k, d)) }
            "let" => {
                let s = self.save();
                self.bump()?;
                if self.ident_name().is_some() || self.is("[") || self.is("{") { let d = self.var_decls(VarKind::Let, false)?; self.semi()?; return Ok(Stmt::Var(VarKind::Let, d)); }
                self.restore(s);
                let e = self.expr()?; self.semi()?; Ok(Stmt::Expr(e))
            }
            "function" => { let f = self.function(false, false)?; Ok(Stmt::Func(f)) }
            "async" => {
                let s = self.save();
                self.bump()?;
                if self.is("function") && !self.cur.nl_before { let f = self.function(true, false)?; return Ok(Stmt::Func(f)); }
                self.restore(s);
                let e = self.expr()?; self.semi()?; Ok(Stmt::Expr(e))
            }
            "class" => { let c = self.class()?; if c.name.is_none() { return self.err("classe sem nome"); } Ok(Stmt::Class(c)) }
            "return" => {
                self.bump()?;
                let e = if self.is(";") || self.is("}") || self.cur.nl_before || self.cur.tok == Tok::Eof { None } else { Some(self.expr()?) };
                self.semi()?;
                Ok(Stmt::Return(e))
            }
            "if" => {
                self.bump()?;
                self.expect("(")?; let c = self.expr()?; self.expect(")")?;
                let t = self.stmt()?;
                let e = if self.eat("else")? { Some(Box::new(self.stmt()?)) } else { None };
                Ok(Stmt::If(c, Box::new(t), e))
            }
            "while" => { self.bump()?; self.expect("(")?; let c = self.expr()?; self.expect(")")?; Ok(Stmt::While(c, Box::new(self.stmt()?))) }
            "do" => {
                self.bump()?;
                let b = self.stmt()?;
                self.expect("while")?; self.expect("(")?; let c = self.expr()?; self.expect(")")?;
                self.eat(";")?;
                Ok(Stmt::DoWhile(Box::new(b), c))
            }
            "for" => self.for_stmt(),
            "break" | "continue" => {
                self.bump()?;
                let label = if !self.cur.nl_before { if let Tok::Ident(n) = &self.cur.tok { let n = n.clone(); self.bump()?; Some(n) } else { None } } else { None };
                self.semi()?;
                Ok(if p == "break" { Stmt::Break(label) } else { Stmt::Continue(label) })
            }
            "throw" => { self.bump()?; if self.cur.nl_before { return self.err("quebra de linha depois de throw"); } let e = self.expr()?; self.semi()?; Ok(Stmt::Throw(e)) }
            "try" => {
                self.bump()?;
                let b = self.block_body()?;
                let c = if self.eat("catch")? {
                    let param = if self.eat("(")? { let p = self.binding()?; self.expect(")")?; Some(p) } else { None };
                    Some((param, self.block_body()?))
                } else { None };
                let f = if self.eat("finally")? { Some(self.block_body()?) } else { None };
                if c.is_none() && f.is_none() { return self.err("try sem catch nem finally"); }
                Ok(Stmt::Try(b, c, f))
            }
            "switch" => {
                self.bump()?;
                self.expect("(")?; let d = self.expr()?; self.expect(")")?;
                self.expect("{")?;
                let mut cases = Vec::new();
                while !self.eat("}")? {
                    let test = if self.eat("case")? { Some(self.expr()?) } else if self.eat("default")? { None } else { return self.unexpected() };
                    self.expect(":")?;
                    let mut body = Vec::new();
                    while !self.is("case") && !self.is("default") && !self.is("}") {
                        if self.cur.tok == Tok::Eof { return self.err("switch sem '}'"); }
                        body.push(self.stmt()?);
                    }
                    cases.push((test, body));
                }
                Ok(Stmt::Switch(d, cases))
            }
            _ => {
                let e = self.expr()?;
                self.semi()?;
                Ok(Stmt::Expr(e))
            }
        }
    }

    fn var_decls(&mut self, k: VarKind, no_in: bool) -> R<Vec<(Pat, Option<Expr>)>> {
        let mut v = Vec::new();
        loop {
            let p = self.binding()?;
            let init = if self.eat("=")? { Some(self.assign(no_in)?) } else { None };
            if init.is_none() && k == VarKind::Const && !no_in { return self.err("const sem valor"); }
            v.push((p, init));
            if !self.eat(",")? { return Ok(v); }
        }
    }

    fn for_stmt(&mut self) -> R<Stmt> {
        self.bump()?;
        if self.is("await") { self.bump()?; }
        self.expect("(")?;
        let mut init = None;
        if !self.is(";") {
            let kind = match &self.cur.tok { Tok::P("var") => Some(VarKind::Var), Tok::P("const") => Some(VarKind::Const), Tok::P("let") => Some(VarKind::Let), _ => None };
            if let Some(k) = kind {
                self.bump()?;
                let d = self.var_decls(k, true)?;
                if (self.is("of") || self.is("in")) && d.len() == 1 && d[0].1.is_none() {
                    let of = self.is("of");
                    self.bump()?;
                    let obj = if of { self.assign(false)? } else { self.expr()? };
                    self.expect(")")?;
                    let body = self.stmt()?;
                    let pat = d.into_iter().next().unwrap().0;
                    return Ok(Stmt::ForIn(Some(k), pat, of, obj, Box::new(body)));
                }
                init = Some(ForInit::Var(k, d));
            } else {
                let e = self.expr_no_in()?;
                if self.is("of") || self.is("in") {
                    let of = self.is("of");
                    self.bump()?;
                    let obj = if of { self.assign(false)? } else { self.expr()? };
                    self.expect(")")?;
                    let body = self.stmt()?;
                    return Ok(Stmt::ForIn(None, self.to_pat(e)?, of, obj, Box::new(body)));
                }
                init = Some(ForInit::Expr(e));
            }
        }
        self.expect(";")?;
        let test = if self.is(";") { None } else { Some(self.expr()?) };
        self.expect(";")?;
        let upd = if self.is(")") { None } else { Some(self.expr()?) };
        self.expect(")")?;
        let body = self.stmt()?;
        Ok(Stmt::For(init, test, upd, Box::new(body)))
    }

    // ───────────── padrões (desestruturação) ─────────────

    fn binding(&mut self) -> R<Pat> {
        if self.eat("[")? {
            let mut items = Vec::new();
            let mut rest = None;
            while !self.eat("]")? {
                if self.eat(",")? { items.push(None); continue; }
                if self.eat("...")? { rest = Some(Box::new(self.binding()?)); self.eat(",")?; continue; }
                let p = self.binding()?;
                let d = if self.eat("=")? { Some(self.assign(false)?) } else { None };
                items.push(Some((p, d)));
                if !self.is("]") { self.expect(",")?; }
            }
            return Ok(Pat::Arr(items, rest));
        }
        if self.eat("{")? {
            let mut props = Vec::new();
            let mut rest = None;
            while !self.eat("}")? {
                if self.eat("...")? { rest = Some(Box::new(self.binding()?)); self.eat(",")?; continue; }
                let key = self.prop_name()?;
                let p = if self.eat(":")? { self.binding()? } else {
                    match &key { PropName::Id(n) => Pat::Id(n.clone()), _ => return self.err("desestruturação sem nome") }
                };
                let d = if self.eat("=")? { Some(self.assign(false)?) } else { None };
                props.push((key, p, d));
                if !self.is("}") { self.expect(",")?; }
            }
            return Ok(Pat::Obj(props, rest));
        }
        Ok(Pat::Id(self.ident()?))
    }

    /// Expressão já lida (`[a, b] = …`, `{x} = …`, `a.b = …`) como alvo de atribuição.
    fn to_pat(&self, e: Expr) -> R<Pat> {
        Ok(match e {
            Expr::Id(n) => Pat::Id(n),
            Expr::Member(..) | Expr::Index(..) => Pat::Expr(Box::new(e)),
            Expr::Array(items) => {
                let mut v = Vec::new();
                let mut rest = None;
                for it in items {
                    match it {
                        None => v.push(None),
                        Some(Expr::Spread(x)) => rest = Some(Box::new(self.to_pat(*x)?)),
                        Some(Expr::Assign("=", p, d)) => v.push(Some((*p, Some(*d)))),
                        Some(x) => v.push(Some((self.to_pat(x)?, None))),
                    }
                }
                Pat::Arr(v, rest)
            }
            Expr::Object(props) => {
                let mut v = Vec::new();
                let mut rest = None;
                for p in props {
                    match p {
                        Prop::KV(k, Expr::Assign("=", p, d)) => v.push((k, *p, Some(*d))),
                        Prop::KV(k, x) => v.push((k, self.to_pat(x)?, None)),
                        Prop::Spread(x) => rest = Some(Box::new(self.to_pat(x)?)),
                        _ => return self.err("alvo de atribuição inválido"),
                    }
                }
                Pat::Obj(v, rest)
            }
            _ => return self.err("alvo de atribuição inválido"),
        })
    }

    // ───────────── funções e classes ─────────────

    fn params(&mut self) -> R<(Vec<(Pat, Option<Expr>)>, Option<Pat>)> {
        self.expect("(")?;
        let mut v = Vec::new();
        let mut rest = None;
        while !self.eat(")")? {
            if self.eat("...")? { rest = Some(self.binding()?); self.eat(",")?; continue; }
            let p = self.binding()?;
            let d = if self.eat("=")? { Some(self.assign(false)?) } else { None };
            v.push((p, d));
            if !self.is(")") { self.expect(",")?; }
        }
        Ok((v, rest))
    }

    /// Corpo de função com o contexto certo (`arguments`, `await`, `yield`).
    fn func_body(&mut self, is_async: bool, generator: bool, arrow: bool) -> R<(Vec<Stmt>, bool)> {
        let saved = (self.in_func, self.in_async, self.in_generator, self.uses_args);
        self.in_func = true; self.in_async = is_async; self.in_generator = generator;
        if !arrow { self.uses_args = false; }
        let r = self.block_body();
        let uses = self.uses_args;
        self.in_func = saved.0; self.in_async = saved.1; self.in_generator = saved.2;
        self.uses_args = if arrow { saved.3 || uses } else { saved.3 };
        Ok((r?, uses))
    }

    fn function(&mut self, is_async: bool, expr: bool) -> R<Rc<Func>> {
        self.expect("function")?;
        let generator = self.eat("*")?;
        let name = if self.ident_name().is_some() { Some(self.ident()?) } else if expr { None } else { return self.err("função sem nome") };
        let (params, rest) = self.params()?;
        let (body, uses_args) = self.func_body(is_async, generator, false)?;
        Ok(Rc::new(Func { name, params, rest, body, expr_body: None, arrow: false, is_async, generator, uses_args, derived: false }))
    }

    fn method(&mut self, name: Option<Name>, is_async: bool, generator: bool, derived: bool) -> R<Rc<Func>> {
        let (params, rest) = self.params()?;
        let (body, uses_args) = self.func_body(is_async, generator, false)?;
        Ok(Rc::new(Func { name, params, rest, body, expr_body: None, arrow: false, is_async, generator, uses_args, derived }))
    }

    fn arrow_body(&mut self, params: Vec<(Pat, Option<Expr>)>, rest: Option<Pat>, is_async: bool) -> R<Expr> {
        if self.is("{") {
            let (body, _) = self.func_body(is_async, false, true)?;
            return Ok(Expr::Function(Rc::new(Func { name: None, params, rest, body, expr_body: None, arrow: true, is_async, generator: false, uses_args: false, derived: false })));
        }
        let saved = self.in_async;
        self.in_async = is_async;
        let e = self.assign(false);
        self.in_async = saved;
        Ok(Expr::Function(Rc::new(Func { name: None, params, rest, body: Vec::new(), expr_body: Some(Box::new(e?)), arrow: true, is_async, generator: false, uses_args: false, derived: false })))
    }

    fn prop_name(&mut self) -> R<PropName> {
        let k = match self.cur.tok.clone() {
            Tok::Ident(n) => n,
            Tok::Str(s) => s,
            Tok::Num(n) => Rc::from(crate::value::num_to_string(n).as_str()),
            Tok::P("[") => { self.bump()?; let e = self.assign(false)?; self.expect("]")?; return Ok(PropName::Computed(Box::new(e))); }
            Tok::P(p) if p.chars().all(|c| c.is_ascii_alphabetic()) => Rc::from(p),
            _ => return self.unexpected(),
        };
        self.bump()?;
        Ok(PropName::Id(k))
    }

    fn class(&mut self) -> R<Rc<Class>> {
        self.expect("class")?;
        let name = if self.ident_name().is_some() && !self.is("extends") { Some(self.ident()?) } else { None };
        let extends = if self.eat("extends")? { Some(Box::new(self.unary_postfix()?)) } else { None };
        let derived = extends.is_some();
        self.expect("{")?;
        let mut ctor = None;
        let mut members = Vec::new();
        while !self.eat("}")? {
            if self.eat(";")? { continue; }
            let mut is_static = false;
            if self.is("static") || matches!(&self.cur.tok, Tok::Ident(n) if &**n == "static") {
                let s = self.save();
                self.bump()?;
                if self.is("(") || self.is("=") { self.restore(s); } else { is_static = true; }
                if is_static && self.is("{") { // bloco estático
                    let (body, _) = self.func_body(false, false, false)?;
                    let f = Rc::new(Func { name: None, params: Vec::new(), rest: None, body, expr_body: None, arrow: false, is_async: false, generator: false, uses_args: false, derived: false });
                    members.push((true, PropName::Id(Rc::from("")), MemberKind::Field, Expr::Call(Box::new(Expr::Function(f)), Vec::new(), false)));
                    continue;
                }
            }
            let mut kind = MemberKind::Method;
            let mut is_async = false;
            let mut generator = false;
            for (word, k) in [("get", MemberKind::Get), ("set", MemberKind::Set)] {
                if matches!(&self.cur.tok, Tok::Ident(n) if &**n == word) {
                    let s = self.save();
                    self.bump()?;
                    if self.is("(") || self.is("=") || self.is(";") || self.is("}") { self.restore(s); } else { kind = k; }
                }
            }
            if self.is("async") {
                let s = self.save();
                self.bump()?;
                if self.is("(") || self.is("=") || self.cur.nl_before { self.restore(s); } else { is_async = true; }
            }
            if self.eat("*")? { generator = true; }
            let key = self.prop_name()?;
            if self.is("(") {
                let mname = match &key { PropName::Id(n) => Some(n.clone()), _ => None };
                let is_ctor = !is_static && kind == MemberKind::Method && matches!(&key, PropName::Id(n) if &**n == "constructor");
                let f = self.method(mname, is_async, generator, is_ctor && derived)?;
                if is_ctor { ctor = Some(f); } else { members.push((is_static, key, kind, Expr::Function(f))); }
            } else {
                // campo: `x = valor;` ou `x;`
                let v = if self.eat("=")? {
                    let saved = (self.in_func, self.uses_args);
                    self.in_func = true;
                    let e = self.assign(false)?;
                    self.in_func = saved.0; self.uses_args = saved.1;
                    e
                } else { Expr::Undefined };
                self.semi()?;
                members.push((is_static, key, MemberKind::Field, v));
            }
        }
        Ok(Rc::new(Class { name, extends, ctor, members }))
    }

    // ───────────── expressões ─────────────

    pub fn expr(&mut self) -> R<Expr> { self.seq(false) }
    fn expr_no_in(&mut self) -> R<Expr> { self.seq(true) }

    fn seq(&mut self, no_in: bool) -> R<Expr> {
        let first = self.assign(no_in)?;
        if !self.is(",") { return Ok(first); }
        let mut v = vec![first];
        while self.eat(",")? { v.push(self.assign(no_in)?); }
        Ok(Expr::Seq(v))
    }

    /// Tenta ler `(a, b = 1, ...c) =>`: devolve os parâmetros se for mesmo uma seta.
    fn try_arrow_params(&mut self) -> Option<(Vec<(Pat, Option<Expr>)>, Option<Pat>)> {
        let s = self.save();
        let ok = self.params().ok().filter(|_| self.is("=>") && !self.cur.nl_before);
        if ok.is_none() { self.restore(s); }
        ok
    }

    fn assign(&mut self, no_in: bool) -> R<Expr> {
        self.enter()?;
        let r = self.assign_inner(no_in);
        self.depth -= 1;
        r
    }

    fn assign_inner(&mut self, no_in: bool) -> R<Expr> {
        // setas
        if self.is("(") {
            if let Some((params, rest)) = self.try_arrow_params() { self.bump()?; return self.arrow_body(params, rest, false); }
        }
        if self.is("async") {
            let s = self.save();
            self.bump()?;
            if !self.cur.nl_before {
                if self.is("(") { if let Some((params, rest)) = self.try_arrow_params() { self.bump()?; return self.arrow_body(params, rest, true); } }
                else if let Some(n) = self.ident_name() {
                    let s2 = self.save();
                    self.bump()?;
                    if self.is("=>") { self.bump()?; return self.arrow_body(vec![(Pat::Id(n), None)], None, true); }
                    self.restore(s2);
                }
            }
            self.restore(s);
        }
        if self.is("yield") && self.in_generator {
            self.bump()?;
            let delegate = self.eat("*")?;
            let arg = if self.cur.nl_before || self.is(")") || self.is("]") || self.is("}") || self.is(",") || self.is(";") || self.is(":") || self.cur.tok == Tok::Eof { None } else { Some(Box::new(self.assign(no_in)?)) };
            return Ok(Expr::Yield(arg, delegate));
        }
        if let Some(n) = self.ident_name() {
            let s = self.save();
            self.bump()?;
            if self.is("=>") && !self.cur.nl_before { self.bump()?; return self.arrow_body(vec![(Pat::Id(n), None)], None, false); }
            self.restore(s);
        }
        let lhs = self.cond(no_in)?;
        if let Tok::P(p) = self.cur.tok {
            if let Some(op) = ASSIGN_OPS.iter().find(|o| **o == p) {
                let target = if *op == "=" { self.to_pat(lhs)? } else {
                    match lhs { Expr::Id(_) | Expr::Member(..) | Expr::Index(..) => self.to_pat(lhs)?, _ => return self.err("alvo de atribuição inválido") }
                };
                self.bump()?;
                let rhs = self.assign(no_in)?;
                return Ok(Expr::Assign(op, Box::new(target), Box::new(rhs)));
            }
        }
        Ok(lhs)
    }

    fn cond(&mut self, no_in: bool) -> R<Expr> {
        let c = self.binary(0, no_in)?;
        if !self.eat("?")? { return Ok(c); }
        let a = self.assign(false)?;
        self.expect(":")?;
        let b = self.assign(no_in)?;
        Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)))
    }

    fn binary(&mut self, min: u8, no_in: bool) -> R<Expr> {
        let mut lhs = self.unary()?;
        let mut chain = 0usize;
        loop {
            chain += 1;
            if chain > 3000 { return self.err("expressão longa demais"); }
            let Tok::P(op) = self.cur.tok else { break };
            if no_in && op == "in" { break; }
            let Some(prec) = binprec(op) else { break };
            if prec <= min && !(op == "**" && prec == min && min == 12) { if prec <= min { break; } }
            self.bump()?;
            // `**` associa à direita
            let rhs = if op == "**" { self.binary(prec - 1, no_in)? } else { self.binary(prec, no_in)? };
            lhs = if matches!(op, "&&" | "||" | "??") { Expr::Logical(op, Box::new(lhs), Box::new(rhs)) } else { Expr::Binary(op, Box::new(lhs), Box::new(rhs)) };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> R<Expr> {
        self.enter()?;
        let r = self.unary_inner();
        self.depth -= 1;
        r
    }

    fn unary_inner(&mut self) -> R<Expr> {
        if let Tok::P(p) = self.cur.tok {
            match p {
                "!" | "-" | "+" | "~" | "typeof" | "void" | "delete" => { self.bump()?; let e = self.unary()?; return Ok(Expr::Unary(p, Box::new(e))); }
                "++" | "--" => { self.bump()?; let e = self.unary()?; return Ok(Expr::Update(true, if p == "++" { 1.0 } else { -1.0 }, Box::new(e))); }
                "await" if self.in_async || !self.in_func => {
                    let s = self.save();
                    self.bump()?;
                    if self.is(")") || self.is(";") || self.is(",") || self.cur.tok == Tok::Eof { self.restore(s); } else { let e = self.unary()?; return Ok(Expr::Await(Box::new(e))); }
                }
                _ => {}
            }
        }
        self.unary_postfix()
    }

    fn unary_postfix(&mut self) -> R<Expr> {
        let e = self.call_member()?;
        if (self.is("++") || self.is("--")) && !self.cur.nl_before {
            let d = if self.is("++") { 1.0 } else { -1.0 };
            self.bump()?;
            return Ok(Expr::Update(false, d, Box::new(e)));
        }
        Ok(e)
    }

    fn args(&mut self) -> R<Vec<Expr>> {
        self.expect("(")?;
        let mut v = Vec::new();
        while !self.eat(")")? {
            if self.eat("...")? { v.push(Expr::Spread(Box::new(self.assign(false)?))); } else { v.push(self.assign(false)?); }
            if !self.is(")") { self.expect(",")?; }
        }
        Ok(v)
    }

    fn call_member(&mut self) -> R<Expr> {
        let mut e = if self.is("new") { self.new_expr()? } else { self.primary()? };
        loop {
            if self.eat(".")? {
                let n = self.prop_ident()?;
                e = Expr::Member(Box::new(e), n, false);
            } else if self.is("?.") {
                self.bump()?;
                if self.is("(") { let a = self.args()?; e = Expr::Call(Box::new(e), a, true); }
                else if self.eat("[")? { let i = self.expr()?; self.expect("]")?; e = Expr::Index(Box::new(e), Box::new(i), true); }
                else { let n = self.prop_ident()?; e = Expr::Member(Box::new(e), n, true); }
            } else if self.is("[") {
                self.bump()?;
                let i = self.expr()?;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(i), false);
            } else if self.is("(") {
                let a = self.args()?;
                e = Expr::Call(Box::new(e), a, false);
            } else if let Tok::Template(parts, srcs) = self.cur.tok.clone() {
                if self.cur.nl_before && false { break; }
                self.bump()?;
                let exprs = self.template_exprs(&srcs)?;
                e = Expr::Tagged(Box::new(e), parts, exprs);
            } else { break; }
        }
        Ok(e)
    }

    fn new_expr(&mut self) -> R<Expr> {
        self.expect("new")?;
        if self.eat(".")? { let n = self.prop_ident()?; if &*n != "target" { return self.err("new.target"); } return Ok(Expr::NewTarget); }
        let mut callee = if self.is("new") { self.new_expr()? } else { self.primary()? };
        loop {
            if self.eat(".")? { let n = self.prop_ident()?; callee = Expr::Member(Box::new(callee), n, false); }
            else if self.is("[") { self.bump()?; let i = self.expr()?; self.expect("]")?; callee = Expr::Index(Box::new(callee), Box::new(i), false); }
            else { break; }
        }
        let args = if self.is("(") { self.args()? } else { Vec::new() };
        Ok(Expr::New(Box::new(callee), args))
    }

    fn template_exprs(&mut self, srcs: &[String]) -> R<Vec<Expr>> {
        let mut out = Vec::new();
        for s in srcs {
            let mut p = Parser::new(s)?;
            p.in_func = self.in_func; p.in_async = self.in_async; p.depth = self.depth;
            let e = p.expr()?;
            if p.uses_args { self.uses_args = true; }
            out.push(e);
        }
        Ok(out)
    }

    fn primary(&mut self) -> R<Expr> {
        let t = self.cur.tok.clone();
        match t {
            Tok::Num(n) => { self.bump()?; Ok(Expr::Num(n)) }
            Tok::Str(s) => { self.bump()?; Ok(Expr::Str(s)) }
            Tok::Template(parts, srcs) => { self.bump()?; let e = self.template_exprs(&srcs)?; Ok(Expr::Template(parts, e)) }
            Tok::Regex(b, f) => { self.bump()?; Ok(Expr::Regex(b, f)) }
            Tok::Ident(n) => {
                self.bump()?;
                if &*n == "arguments" && self.in_func { self.uses_args = true; }
                if &*n == "undefined" { return Ok(Expr::Id(n)); }
                Ok(Expr::Id(n))
            }
            Tok::P(p) => match p {
                "(" => {
                    self.bump()?;
                    let e = self.expr()?;
                    self.expect(")")?;
                    Ok(e)
                }
                "[" => {
                    self.bump()?;
                    let mut v = Vec::new();
                    while !self.eat("]")? {
                        if self.is(",") { self.bump()?; v.push(None); continue; }
                        let item = if self.eat("...")? { Expr::Spread(Box::new(self.assign(false)?)) } else { self.assign(false)? };
                        v.push(Some(item));
                        if !self.is("]") { self.expect(",")?; }
                    }
                    Ok(Expr::Array(v))
                }
                "{" => self.object(),
                "function" => Ok(Expr::Function(self.function(false, true)?)),
                "async" => {
                    let s = self.save();
                    self.bump()?;
                    if self.is("function") && !self.cur.nl_before { return Ok(Expr::Function(self.function(true, true)?)); }
                    self.restore(s);
                    self.bump()?;
                    Ok(Expr::Id(Rc::from("async")))
                }
                "class" => Ok(Expr::Class(self.class()?)),
                "this" => { self.bump()?; Ok(Expr::This) }
                "super" => { self.bump()?; Ok(Expr::Super) }
                "null" => { self.bump()?; Ok(Expr::Null) }
                "true" => { self.bump()?; Ok(Expr::Bool(true)) }
                "false" => { self.bump()?; Ok(Expr::Bool(false)) }
                p if contextual(p) => { self.bump()?; Ok(Expr::Id(Rc::from(p))) }
                _ => self.unexpected(),
            },
            Tok::Eof => self.err("fim inesperado do código"),
        }
    }

    fn object(&mut self) -> R<Expr> {
        self.expect("{")?;
        let mut props = Vec::new();
        while !self.eat("}")? {
            if self.eat("...")? { props.push(Prop::Spread(self.assign(false)?)); if !self.is("}") { self.expect(",")?; } continue; }
            let mut is_async = false;
            let mut generator = false;
            let mut accessor: Option<&str> = None;
            for word in ["get", "set", "async"] {
                if matches!(&self.cur.tok, Tok::Ident(n) if &**n == word) || (word == "async" && self.is("async")) {
                    let s = self.save();
                    self.bump()?;
                    if self.is(",") || self.is(":") || self.is("(") || self.is("}") || self.is("=") { self.restore(s); }
                    else if word == "async" { is_async = true; } else { accessor = Some(word); }
                }
            }
            if self.eat("*")? { generator = true; }
            let shorthand_name = self.ident_name();
            let key = self.prop_name()?;
            if let Some(a) = accessor {
                let name = match &key { PropName::Id(n) => Some(n.clone()), _ => None };
                let f = self.method(name, false, false, false)?;
                props.push(if a == "get" { Prop::Get(key, f) } else { Prop::Set(key, f) });
            } else if self.is("(") {
                let name = match &key { PropName::Id(n) => Some(n.clone()), _ => None };
                let f = self.method(name, is_async, generator, false)?;
                props.push(Prop::KV(key, Expr::Function(f)));
            } else if self.eat(":")? {
                props.push(Prop::KV(key, self.assign(false)?));
            } else {
                // `{a}` ou `{a = 1}` (este só vale como padrão de desestruturação)
                let Some(n) = shorthand_name else { return self.unexpected() };
                if self.eat("=")? { let d = self.assign(false)?; props.push(Prop::KV(key, Expr::Assign("=", Box::new(Pat::Id(n)), Box::new(d)))); }
                else { props.push(Prop::KV(key, Expr::Id(n))); }
            }
            if !self.is("}") { self.expect(",")?; }
        }
        Ok(Expr::Object(props))
    }
}

/// Lê um programa inteiro.
pub fn parse(src: &str) -> Result<Vec<Stmt>, SyntaxError> { Parser::new(src)?.program() }
