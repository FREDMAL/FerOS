//! Tradução da AST para o bytecode de registradores ([`super::Op`]).
//!
//! Antes de traduzir uma função, duas passadas rápidas na árvore dela:
//! * **suporte**: `with` fica no interpretador de árvore (`Unsupported`); geradores, desde a C29, são traduzidos;
//! * **capturas**: os nomes que alguma função interna usa sem declarar. Uma variável local com um desses nomes vai para
//!   um escopo do heap; as outras ficam em registradores. Se a função tem classe, ou uma função interna que vai rodar na
//!   árvore, tudo vai para o heap (o código da árvore procura pelo nome).
use super::*;
use crate::ast::*;
use crate::rt::{F_CONST, F_TDZ};
use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec;

#[derive(Debug)]
pub struct Unsupported;
/// Funções internas achadas na tradução: (função, cadeia de escopos de fora, é expressão com nome). Só são traduzidas
/// na primeira chamada (um script de 2 MB tem milhares de funções que nunca rodam).
pub type Pending = Vec<(Rc<Func>, Vec<Outer>, bool)>;

/// Um escopo do heap de uma função de fora (para as funções internas acharem as variáveis dela): os nomes na ordem
/// das posições.
pub type Outer = Vec<Name>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Loc { Reg(R), Env(u16) }

struct CScope {
    vars: Vec<(Name, Loc, bool)>,
    /// nome → posição em `vars` (funções grandes têm centenas de variáveis)
    ix: alloc::collections::BTreeMap<Name, usize>,
    /// Escopo do heap deste bloco (layout) — `None` se todas as variáveis dele estão em registradores.
    layout: Option<u16>,
    program: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Where { Reg(R, bool), Env(u16, u16), Callee, Name }

/// Alvo de `break`/`continue`.
struct Jt {
    labels: Vec<Name>,
    is_loop: bool,
    breaks: Vec<usize>,
    conts: Vec<usize>,
    /// Profundidade de escopos do heap no ponto de saída (`break`) e no de recomeço (`continue`); finallys abertos.
    break_depth: u16,
    cont_depth: u16,
    fins: usize,
    /// C29: `finally`s abertos no ponto do `continue` (o for…of abre um que fecha o iterador: o `break` passa por
    /// ele, o `continue` não).
    cfins: usize,
}

/// `try … finally` aberto: registradores do código de saída e do valor, entradas que pulam para o `finally`, saídas.
struct Fin { comp: R, val: R, entry: Vec<usize>, exits: Vec<Exit>, depth: u16 }
#[derive(Clone, Copy)]
#[allow(dead_code)]
enum Exit { Return, Jump { jt: usize, cont: bool } }

struct Fx {
    ops: Vec<Op>,
    strs: Vec<Rc<str>>,
    funcs: Vec<Rc<Func>>,
    classes: Vec<Rc<Class>>,
    tmpl: Vec<Vec<Name>>,
    handlers: Vec<Handler>,
    tables: Vec<Vec<u32>>,
    layouts: Vec<Vec<(Name, u8)>>,
    nics: u32,
    nname_ics: u32,
    scopes: Vec<CScope>,
    next: u32,
    max: u32,
    chain: Vec<Outer>,
    captured: BTreeSet<Name>,
    all_heap: bool,
    dyn_this: bool,
    program: bool,
    callee: Option<Name>,
    jts: Vec<Jt>,
    fins: Vec<Fin>,
    pending: Pending,
    /// Registrador do valor do programa (última expressão do nível de cima).
    completion: R,
    /// (instrução, nome da expressão) para as mensagens de erro de leitura.
    errnames: Vec<(u32, u32)>,
    str_ix: alloc::collections::BTreeMap<Rc<str>, u32>,
    funcs_expr: Vec<bool>,
    /// C29: função geradora / async (o `yield` de um gerador async espera o valor antes).
    gen: bool,
    asy: bool,
}

// ───────────────────────── passadas de análise ─────────────────────────

/// `with` fica na árvore (geradores e `async` são corrotinas do bytecode desde a C29).
fn supported(f: &Func) -> bool { body_ok(&f.body) && f.expr_body.as_deref().map_or(true, expr_ok) && f.params.iter().all(|(p, d)| pat_ok(p) && d.as_ref().map_or(true, expr_ok)) }
fn body_ok(b: &[Stmt]) -> bool { b.iter().all(stmt_ok) }
fn stmt_ok(s: &Stmt) -> bool {
    match s {
        Stmt::With(..) | Stmt::Import(..) | Stmt::Export(_) => false,
        Stmt::Expr(e) | Stmt::Throw(e) => expr_ok(e),
        Stmt::Var(_, d) => d.iter().all(|(p, e)| pat_ok(p) && e.as_ref().map_or(true, expr_ok)),
        Stmt::Func(_) | Stmt::Class(_) | Stmt::Empty | Stmt::Break(_) | Stmt::Continue(_) => true,
        Stmt::Return(e) => e.as_ref().map_or(true, expr_ok),
        Stmt::If(c, t, e) => expr_ok(c) && stmt_ok(t) && e.as_deref().map_or(true, stmt_ok),
        Stmt::Block(b) => body_ok(b),
        Stmt::For(i, t, u, b) => (match i { Some(ForInit::Var(_, d)) => d.iter().all(|(p, e)| pat_ok(p) && e.as_ref().map_or(true, expr_ok)), Some(ForInit::Expr(e)) => expr_ok(e), None => true })
            && t.as_ref().map_or(true, expr_ok) && u.as_ref().map_or(true, expr_ok) && stmt_ok(b),
        Stmt::ForIn(_, p, _, o, b) => pat_ok(p) && expr_ok(o) && stmt_ok(b),
        Stmt::While(c, b) | Stmt::DoWhile(b, c) => expr_ok(c) && stmt_ok(b),
        Stmt::Try(b, c, f) => body_ok(b) && c.as_ref().map_or(true, |(p, c)| p.as_ref().map_or(true, pat_ok) && body_ok(c)) && f.as_deref().map_or(true, body_ok),
        Stmt::Switch(d, cases) => expr_ok(d) && cases.iter().all(|(t, b)| t.as_ref().map_or(true, expr_ok) && body_ok(b)),
        Stmt::Labeled(_, b) => stmt_ok(b),
    }
}
fn pat_ok(p: &Pat) -> bool {
    match p {
        Pat::Id(_) => true,
        Pat::Expr(e) => expr_ok(e),
        Pat::Obj(v, r) => v.iter().all(|(k, _, _)| matches!(k, PropName::Id(_)) || matches!(k, PropName::Computed(e) if expr_ok(e))) && v.iter().all(|(_, p, d)| pat_ok(p) && d.as_ref().map_or(true, expr_ok)) && r.as_deref().map_or(true, pat_ok),
        Pat::Arr(v, r) => v.iter().flatten().all(|(p, d)| pat_ok(p) && d.as_ref().map_or(true, expr_ok)) && r.as_deref().map_or(true, pat_ok),
    }
}
fn expr_ok(e: &Expr) -> bool {
    match e {
        Expr::Yield(x, _) => x.as_deref().map_or(true, expr_ok),
        // C31: import() e import.meta rodam na árvore (precisam do módulo de quem chama)
        Expr::ImportCall(_) | Expr::ImportMeta => false,
        Expr::Num(_) | Expr::BigInt(_) | Expr::Str(_) | Expr::Regex(..) | Expr::Bool(_) | Expr::Null | Expr::Undefined | Expr::This | Expr::Super | Expr::Id(_) | Expr::NewTarget => true,
        // funções e classes internas: cada uma decide por si (rodar na árvore não impede a de fora)
        Expr::Function(_) | Expr::Class(_) => true,
        Expr::Template(_, v) | Expr::Seq(v) => v.iter().all(expr_ok),
        Expr::Tagged(t, _, v) => expr_ok(t) && v.iter().all(expr_ok),
        Expr::Array(v) => v.iter().flatten().all(expr_ok),
        Expr::Spread(x) | Expr::Unary(_, x) | Expr::Update(_, _, x) | Expr::Await(x) | Expr::Member(x, _, _) => expr_ok(x),
        Expr::Object(ps) => ps.iter().all(|p| match p { Prop::KV(k, v) => key_ok(k) && expr_ok(v), Prop::Get(k, _) | Prop::Set(k, _) => key_ok(k), Prop::Spread(e) => expr_ok(e) }),
        Expr::Binary(_, a, b) | Expr::Logical(_, a, b) | Expr::Index(a, b, _) => expr_ok(a) && expr_ok(b),
        Expr::Assign(_, p, v) => pat_ok(p) && expr_ok(v),
        Expr::Cond(a, b, c) => expr_ok(a) && expr_ok(b) && expr_ok(c),
        Expr::Call(f, a, _) | Expr::New(f, a) => expr_ok(f) && a.iter().all(expr_ok),
    }
}
fn key_ok(k: &PropName) -> bool { match k { PropName::Id(_) => true, PropName::Computed(e) => expr_ok(e) } }

/// O que pede que tudo fique no heap (código que roda na árvore e procura nomes): classes e funções internas recusadas.
fn needs_all_heap(body: &[Stmt], extra: &[&Expr]) -> bool {
    let mut found = false;
    let mut found_s = false;
    let mut ev = |e: &Expr| match e {
        Expr::Class(_) => found = true,
        Expr::Function(f) => if !supported(f) { found = true },
        Expr::Object(ps) => for p in ps { if let Prop::Get(_, f) | Prop::Set(_, f) = p { if !supported(f) { found = true; } } },
        _ => {}
    };
    for s in body { visit_stmt(s, &mut ev, &mut |s| { match s { Stmt::Class(_) => found_s = true, Stmt::Func(f) => if !supported(f) { found_s = true }, _ => {} } false }); }
    for e in extra { visit_expr(e, &mut ev); }
    found || found_s
}

/// Visita as expressões (sem entrar em funções internas). `sv` recebe os comandos.
fn visit_stmt(s: &Stmt, ev: &mut dyn FnMut(&Expr), sv: &mut dyn FnMut(&Stmt) -> bool) {
    let _ = sv(s);
    let b = |b: &[Stmt], ev: &mut dyn FnMut(&Expr), sv: &mut dyn FnMut(&Stmt) -> bool| for s in b { visit_stmt(s, ev, sv); };
    match s {
        Stmt::Expr(e) | Stmt::Throw(e) => visit_expr(e, ev),
        Stmt::Import(..) | Stmt::Export(crate::ast::ExportDecl::Named(..) | crate::ast::ExportDecl::All(..)) => {}
        Stmt::Export(crate::ast::ExportDecl::Decl(x) | crate::ast::ExportDecl::DefaultDecl(x)) => visit_stmt(x, ev, sv),
        Stmt::Export(crate::ast::ExportDecl::Default(e)) => visit_expr(e, ev),
        Stmt::Var(_, d) => for (p, e) in d { visit_pat(p, ev); if let Some(e) = e { visit_expr(e, ev); } },
        Stmt::Return(e) => if let Some(e) = e { visit_expr(e, ev); },
        Stmt::If(c, t, e) => { visit_expr(c, ev); visit_stmt(t, ev, sv); if let Some(e) = e { visit_stmt(e, ev, sv); } }
        Stmt::Block(x) => b(x, ev, sv),
        Stmt::For(i, t, u, x) => {
            match i { Some(ForInit::Var(_, d)) => for (p, e) in d { visit_pat(p, ev); if let Some(e) = e { visit_expr(e, ev); } }, Some(ForInit::Expr(e)) => visit_expr(e, ev), None => {} }
            if let Some(t) = t { visit_expr(t, ev); }
            if let Some(u) = u { visit_expr(u, ev); }
            visit_stmt(x, ev, sv);
        }
        Stmt::ForIn(_, p, _, o, x) => { visit_pat(p, ev); visit_expr(o, ev); visit_stmt(x, ev, sv); }
        Stmt::While(c, x) | Stmt::DoWhile(x, c) => { visit_expr(c, ev); visit_stmt(x, ev, sv); }
        Stmt::Try(x, c, f) => { b(x, ev, sv); if let Some((p, c)) = c { if let Some(p) = p { visit_pat(p, ev); } b(c, ev, sv); } if let Some(f) = f { b(f, ev, sv); } }
        Stmt::Switch(d, cases) => { visit_expr(d, ev); for (t, x) in cases { if let Some(t) = t { visit_expr(t, ev); } b(x, ev, sv); } }
        Stmt::Labeled(_, x) | Stmt::With(_, x) => { if let Stmt::With(e, _) = s { visit_expr(e, ev); } visit_stmt(x, ev, sv); }
        Stmt::Func(_) | Stmt::Class(_) | Stmt::Empty | Stmt::Break(_) | Stmt::Continue(_) => {}
    }
}
fn visit_pat(p: &Pat, ev: &mut dyn FnMut(&Expr)) {
    match p {
        Pat::Id(_) => {}
        Pat::Expr(e) => visit_expr(e, ev),
        Pat::Obj(v, r) => { for (k, p, d) in v { if let PropName::Computed(e) = k { visit_expr(e, ev); } visit_pat(p, ev); if let Some(d) = d { visit_expr(d, ev); } } if let Some(r) = r { visit_pat(r, ev); } }
        Pat::Arr(v, r) => { for (p, d) in v.iter().flatten() { visit_pat(p, ev); if let Some(d) = d { visit_expr(d, ev); } } if let Some(r) = r { visit_pat(r, ev); } }
    }
}
fn visit_expr(e: &Expr, ev: &mut dyn FnMut(&Expr)) {
    ev(e);
    match e {
        Expr::Template(_, v) | Expr::Seq(v) => for x in v { visit_expr(x, ev); },
        Expr::Tagged(t, _, v) => { visit_expr(t, ev); for x in v { visit_expr(x, ev); } }
        Expr::Array(v) => for x in v.iter().flatten() { visit_expr(x, ev); },
        Expr::Spread(x) | Expr::Unary(_, x) | Expr::Update(_, _, x) | Expr::Await(x) | Expr::Member(x, _, _) | Expr::ImportCall(x) => visit_expr(x, ev),
        Expr::Yield(x, _) => if let Some(x) = x { visit_expr(x, ev); },
        Expr::Object(ps) => for p in ps { match p { Prop::KV(k, v) => { if let PropName::Computed(k) = k { visit_expr(k, ev); } visit_expr(v, ev); } Prop::Get(k, _) | Prop::Set(k, _) => if let PropName::Computed(k) = k { visit_expr(k, ev); }, Prop::Spread(x) => visit_expr(x, ev) } },
        Expr::Binary(_, a, b) | Expr::Logical(_, a, b) | Expr::Index(a, b, _) => { visit_expr(a, ev); visit_expr(b, ev); }
        Expr::Assign(_, p, v) => { visit_pat(p, ev); visit_expr(v, ev); }
        Expr::Cond(a, b, c) => { visit_expr(a, ev); visit_expr(b, ev); visit_expr(c, ev); }
        Expr::Call(f, a, _) | Expr::New(f, a) => { visit_expr(f, ev); for x in a { visit_expr(x, ev); } }
        // dentro de classe: só o que roda na hora (extends, chaves calculadas); métodos são funções
        Expr::Class(c) => { if let Some(x) = &c.extends { visit_expr(x, ev); } for (_, k, _, _) in &c.members { if let PropName::Computed(k) = k { visit_expr(k, ev); } } }
        _ => {}
    }
}
fn pat_names(p: &Pat, out: &mut Vec<Name>) {
    match p {
        Pat::Id(n) => out.push(n.clone()),
        Pat::Obj(v, r) => { for (_, p, _) in v { pat_names(p, out); } if let Some(r) = r { pat_names(r, out); } }
        Pat::Arr(v, r) => { for (p, _) in v.iter().flatten() { pat_names(p, out); } if let Some(r) = r { pat_names(r, out); } }
        Pat::Expr(_) => {}
    }
}

/// Nomes de `var` (fundos, sem entrar em funções).
fn var_names(body: &[Stmt], out: &mut Vec<Name>) {
    for s in body {
        visit_stmt(s, &mut |_| {}, &mut |s| {
            match s {
                Stmt::Var(VarKind::Var, d) => for (p, _) in d { pat_names(p, out); },
                Stmt::For(Some(ForInit::Var(VarKind::Var, d)), ..) => for (p, _) in d { pat_names(p, out); },
                Stmt::ForIn(Some(VarKind::Var), p, ..) => pat_names(p, out),
                _ => {}
            }
            false
        });
    }
}

/// Nomes que `f` usa e não declara (as funções internas dela entram também).
fn free_vars(f: &Func, out: &mut BTreeSet<Name>) {
    // cada função calcula uma vez (a de fora pede de novo para cada nível de aninhamento)
    let fv = f.fv.get_or_init(|| { let mut o = BTreeSet::new(); free_vars_calc(f, &mut o); Rc::new(o) });
    out.extend(fv.iter().cloned());
}
fn free_vars_calc(f: &Func, out: &mut BTreeSet<Name>) {
    let mut refs: BTreeSet<Name> = BTreeSet::new();
    let mut ns = Vec::new();
    for (p, _) in &f.params { pat_names(p, &mut ns); }
    if let Some(r) = &f.rest { pat_names(r, &mut ns); }
    var_names(&f.body, &mut ns);
    for s in &f.body { visit_stmt(s, &mut |_| {}, &mut |s| { decl_stmt(s, &mut ns); false }); }
    let mut decl: BTreeSet<Name> = ns.into_iter().collect();
    if !f.arrow { decl.insert(Rc::from("arguments")); }
    for (p, d) in &f.params {
        visit_pat(p, &mut |e| collect_refs(e, &mut refs));
        pat_refs(p, &mut refs);
        if let Some(d) = d { visit_expr(d, &mut |e| collect_refs(e, &mut refs)); }
    }
    if let Some(r) = &f.rest { pat_refs(r, &mut refs); }
    if let Some(e) = &f.expr_body { visit_expr(e, &mut |e| collect_refs(e, &mut refs)); }
    for s in &f.body { stmt_refs(s, &mut refs); }
    for r in refs { if !decl.contains(&r) { out.insert(r); } }
}
fn decl_stmt(s: &Stmt, out: &mut Vec<Name>) {
    match s {
        Stmt::Var(_, d) => for (p, _) in d { pat_names(p, out); },
        Stmt::For(Some(ForInit::Var(_, d)), ..) => for (p, _) in d { pat_names(p, out); },
        Stmt::ForIn(Some(_), p, ..) => pat_names(p, out),
        Stmt::Func(f) => if let Some(n) = &f.name { out.push(n.clone()) },
        Stmt::Class(c) => if let Some(n) = &c.name { out.push(n.clone()) },
        Stmt::Try(_, Some((Some(p), _)), _) => pat_names(p, out),
        _ => {}
    }
}
fn stmt_refs(s: &Stmt, refs: &mut BTreeSet<Name>) {
    let mut fs: Vec<Rc<Func>> = Vec::new();
    let mut cs: Vec<Rc<Class>> = Vec::new();
    let mut names: Vec<Name> = Vec::new();
    let mut er: BTreeSet<Name> = BTreeSet::new();
    visit_stmt(s, &mut |e| collect_refs(e, &mut er), &mut |s| {
        match s {
            Stmt::Func(f) => fs.push(f.clone()),
            Stmt::Class(c) => cs.push(c.clone()),
            Stmt::Var(_, d) => for (p, _) in d { pat_names(p, &mut names); },
            Stmt::ForIn(_, p, ..) => pat_names(p, &mut names),
            _ => {}
        }
        false
    });
    refs.extend(er);
    refs.extend(names);
    for f in fs { free_vars(&f, refs); }
    for c in cs { class_refs(&c, refs); }
}
fn class_refs(c: &Class, refs: &mut BTreeSet<Name>) {
    if let Some(x) = &c.extends { visit_expr(x, &mut |e| collect_refs(e, refs)); }
    if let Some(f) = &c.ctor { free_vars(f, refs); }
    for (_, k, _, v) in &c.members {
        if let PropName::Computed(k) = k { visit_expr(k, &mut |e| collect_refs(e, refs)); }
        visit_expr(v, &mut |e| collect_refs(e, refs));
    }
}
fn pat_refs(p: &Pat, refs: &mut BTreeSet<Name>) { let mut v = Vec::new(); pat_names(p, &mut v); refs.extend(v); }
fn collect_refs(e: &Expr, refs: &mut BTreeSet<Name>) {
    match e {
        Expr::Id(n) => { refs.insert(n.clone()); }
        Expr::Assign(_, p, _) => pat_refs(p, refs),
        Expr::Function(f) => free_vars(f, refs),
        Expr::Object(ps) => for p in ps { if let Prop::Get(_, f) | Prop::Set(_, f) = p { free_vars(f, refs); } },
        Expr::Class(c) => class_refs(c, refs),
        _ => {}
    }
}

/// Nomes livres de todas as funções (e classes) dentro deste corpo: os que ficam no heap.
fn captured_in(body: &[Stmt], extra: &[&Expr], params: &[(Pat, Option<Expr>)]) -> BTreeSet<Name> {
    let mut out = BTreeSet::new();
    let mut ev = |e: &Expr| match e {
        Expr::Function(f) => free_vars(f, &mut out),
        Expr::Object(ps) => for p in ps { if let Prop::Get(_, f) | Prop::Set(_, f) = p { free_vars(f, &mut out); } },
        Expr::Class(c) => class_refs(c, &mut out),
        _ => {}
    };
    for (p, d) in params { visit_pat(p, &mut ev); if let Some(d) = d { visit_expr(d, &mut ev); } }
    for e in extra { visit_expr(e, &mut ev); }
    let mut fs: Vec<Rc<Func>> = Vec::new();
    let mut cs: Vec<Rc<Class>> = Vec::new();
    for s in body { visit_stmt(s, &mut ev, &mut |s| { if let Stmt::Func(f) = s { fs.push(f.clone()); } if let Stmt::Class(c) = s { cs.push(c.clone()); } false }); }
    for f in fs { free_vars(&f, &mut out); }
    for c in cs { class_refs(&c, &mut out); }
    out
}

/// A função precisa do escopo de função no heap: alguma seta interna (ou ela mesma, por `super`) procura `this`,
/// `super` ou `new.target` subindo os escopos.
fn uses_dyn(body: &[Stmt], extra: &[&Expr]) -> bool {
    let mut found = false;
    let mut ev = |e: &Expr| match e {
        Expr::Super | Expr::NewTarget => found = true,
        Expr::Function(f) if f.arrow => if arrow_uses_this(f) { found = true },
        _ => {}
    };
    for s in body { visit_stmt(s, &mut ev, &mut |_| false); }
    for e in extra { visit_expr(e, &mut ev); }
    found
}
fn arrow_uses_this(f: &Func) -> bool {
    let mut found = false;
    let mut ev = |e: &Expr| match e {
        Expr::This | Expr::Super | Expr::NewTarget => found = true,
        Expr::Function(g) if g.arrow => if arrow_uses_this(g) { found = true },
        _ => {}
    };
    for (_, d) in &f.params { if let Some(d) = d { visit_expr(d, &mut ev); } }
    if let Some(e) = &f.expr_body { visit_expr(e, &mut ev); }
    for s in &f.body { visit_stmt(s, &mut ev, &mut |_| false); }
    found
}
fn uses_super(body: &[Stmt], extra: &[&Expr]) -> bool {
    let mut found = false;
    let mut ev = |e: &Expr| if matches!(e, Expr::Super) { found = true };
    for s in body { visit_stmt(s, &mut ev, &mut |_| false); }
    for e in extra { visit_expr(e, &mut ev); }
    found
}

/// Tem alguma atribuição (o valor de um registrador lido antes pode mudar enquanto isto roda).
fn assigns(e: &Expr) -> bool {
    let mut hit = false;
    visit_expr(e, &mut |e| if matches!(e, Expr::Assign(..) | Expr::Update(..)) { hit = true });
    hit
}

// ───────────────────────── entradas ─────────────────────────

/// Traduz uma função. `chain` = escopos do heap de fora, do mais interno para o mais externo (vazio = a função de fora
/// roda na árvore ou é o programa: nomes de fora são procurados pelo nome).
pub fn function(f: &Rc<Func>, chain: &[Outer], callee: bool) -> Result<Rc<Code>, Unsupported> {
    let (code, pending) = function_inner(f, chain, callee)?;
    commit(pending);
    Ok(code)
}

/// As funções internas guardam a cadeia de escopos deste ponto, para a tradução delas (na primeira chamada).
pub fn commit(p: Pending) {
    // a que a árvore já criou fica sem a cadeia (closures dela vivem em escopos da árvore); a recusada roda na árvore
    for (g, chain, callee) in p { if g.bc.get().is_none() && !g.tree_made.get() && supported(&g) { *g.lazy.borrow_mut() = Some((chain, callee)); } }
}

fn function_inner(f: &Rc<Func>, chain: &[Outer], callee: bool) -> Result<(Rc<Code>, Pending), Unsupported> {
    if !supported(f) { return Err(Unsupported); }
    let extra: Vec<&Expr> = f.expr_body.as_deref().into_iter().collect();
    let all_heap = needs_all_heap(&f.body, &extra) || f.params.iter().any(|(_, d)| d.as_ref().is_some_and(|d| { let mut h = false; visit_expr(d, &mut |e| if matches!(e, Expr::Class(_)) { h = true }); h }));
    let captured = captured_in(&f.body, &extra, &f.params);
    let sup = uses_super(&f.body, &extra);
    let dyn_this = f.arrow || f.derived || sup;
    // classes e funções que rodam na árvore enxergam as variáveis pelos nomes livres delas (já em `captured`, no heap);
    // o que ainda precisam é do escopo de função (para `this`/`super` subindo os escopos)
    let mut x = Fx::new(chain.to_vec(), captured, false, dyn_this, false);
    if callee && !f.arrow { x.callee = f.name.clone(); }
    x.gen = f.generator;
    x.asy = f.is_async;
    // escopo da função: parâmetros, `arguments`, `var`, funções e `let`/`const`/`class` do nível de cima
    let mut decls: Vec<(Name, u8)> = Vec::new();
    let mut pn = Vec::new();
    for (p, _) in &f.params { pat_names(p, &mut pn); }
    if let Some(r) = &f.rest { pat_names(r, &mut pn); }
    for n in &pn { push_decl(&mut decls, n, 0); }
    if f.uses_args && !f.arrow { push_decl(&mut decls, &Rc::from("arguments"), 0); }
    let mut vn = Vec::new();
    var_names(&f.body, &mut vn);
    for n in &vn { push_decl(&mut decls, n, 0); }
    lexical_decls(&f.body, &mut decls);
    let need_fn_scope = all_heap || sup || f.derived || uses_dyn(&f.body, &extra) || decls.iter().any(|(n, _)| x.heap(n));
    // parâmetros: argumentos nos registradores 0..n (o parâmetro simples fica no próprio); padrão, desestruturação, `...resto`
    let nparams = f.params.len() as u16;
    let arg_regs: Vec<R> = (0..f.params.len()).map(|_| x.reg()).collect();
    let mut pre: Vec<(Name, R)> = Vec::new();
    for (i, (p, _)) in f.params.iter().enumerate() { if let Pat::Id(n) = p { if !pre.iter().any(|q| q.0 == *n) && !f.params[i + 1..].iter().any(|(q, _)| matches!(q, Pat::Id(m) if m == n)) { pre.push((n.clone(), arg_regs[i])); } } }
    x.open_pre(&decls, need_fn_scope, true, &pre);
    if f.uses_args && !f.arrow { let t = x.reg(); x.emit(Op::Args(t)); x.store_decl(&Rc::from("arguments"), t, false); }
    for (i, (p, d)) in f.params.iter().enumerate() {
        let a = arg_regs[i];
        if let Some(d) = d {
            let j = x.emit(Op::JmpNotUndef(a, 0));
            x.ex_named(d, a, p);
            x.patch_here(j);
        }
        x.bind(p, a, Bind::Decl(VarKind::Let));
    }
    if let Some(r) = &f.rest { let t = x.reg(); x.emit(Op::Rest(t, nparams)); x.bind(r, t, Bind::Decl(VarKind::Let)); }
    x.hoist_funcs(&f.body);
    // C29: o gerador para aqui na chamada (parâmetros já ligados); o corpo roda no 1º next()
    if f.generator { x.emit(Op::GenStart); }
    if let Some(e) = &f.expr_body {
        let t = x.reg();
        x.ex(e, t);
        x.emit(Op::Ret(t));
    } else {
        for s in &f.body { x.stmt(s); }
        let t = x.reg();
        x.emit(Op::Undef(t));
        x.emit(Op::Ret(t));
    }
    Ok(x.finish(nparams, need_fn_scope))
}

/// Traduz um programa (o nível de cima de um script).
pub fn program(prog: &[Stmt]) -> Result<(Rc<Code>, Pending), Unsupported> {
    if !body_ok(prog) { return Err(Unsupported); }
    // no nível de cima tudo é procurado pelo nome; só blocos com `let`/`const` precisam saber o que é capturado
    let captured = if prog.iter().any(block_decls) { captured_in(prog, &[], &[]) } else { BTreeSet::new() };
    let mut x = Fx::new(Vec::new(), captured, false, true, true);
    x.scopes.push(CScope { vars: Vec::new(), ix: Default::default(), layout: None, program: true });
    x.completion = x.reg();
    x.emit(Op::Undef(x.completion));
    // `var` e funções: propriedades do objeto global; `let`/`const`/`class`: escopo global (zona morta até a declaração)
    let mut vn = Vec::new();
    var_names(prog, &mut vn);
    let mut seen: BTreeSet<Name> = BTreeSet::new();
    for n in vn { if seen.insert(n.clone()) { let k = x.str(&n); x.emit(Op::DeclGlobalVar(k)); } }
    for s in prog {
        match s {
            Stmt::Func(f) => if let Some(n) = &f.name { let t = x.reg(); x.closure(f, t, None, false); let k = x.str(n); x.emit(Op::SetGlobalVar(t, k)); x.free_to(t); },
            Stmt::Var(VarKind::Let | VarKind::Const, d) => for (p, _) in d { let mut ns = Vec::new(); pat_names(p, &mut ns); for n in ns { let k = x.str(&n); x.emit(Op::DeclLex(k, F_TDZ)); } },
            Stmt::Class(c) => if let Some(n) = &c.name { let k = x.str(n); x.emit(Op::DeclLex(k, F_TDZ)); },
            _ => {}
        }
    }
    for s in prog {
        if let Stmt::Expr(e) = s { let c = x.completion; let m = x.next; x.ex(e, c); x.free_to(m as R); } else { x.stmt(s); }
    }
    let c = x.completion;
    x.emit(Op::Ret(c));
    let (code, pending) = x.finish(0, false);
    Ok((code, pending))
}

/// Algum bloco (fora de funções) declara `let`/`const`/`class`/função.
fn block_decls(s: &Stmt) -> bool {
    let lex = |b: &[Stmt]| b.iter().any(|s| matches!(s, Stmt::Var(VarKind::Let | VarKind::Const, _) | Stmt::Class(_) | Stmt::Func(_)));
    match s {
        Stmt::Block(b) => lex(b) || b.iter().any(block_decls),
        Stmt::If(_, t, e) => block_decls(t) || e.as_deref().is_some_and(block_decls),
        Stmt::For(i, _, _, b) => matches!(i, Some(ForInit::Var(VarKind::Let | VarKind::Const, _))) || block_decls(b),
        Stmt::ForIn(k, _, _, _, b) => matches!(k, Some(VarKind::Let | VarKind::Const)) || block_decls(b),
        Stmt::While(_, b) | Stmt::DoWhile(b, _) | Stmt::Labeled(_, b) | Stmt::With(_, b) => block_decls(b),
        Stmt::Try(b, c, f) => lex(b) || b.iter().any(block_decls) || c.is_some() || f.as_deref().is_some_and(|f| lex(f) || f.iter().any(block_decls)),
        Stmt::Switch(_, cases) => cases.iter().any(|(_, b)| lex(b) || b.iter().any(block_decls)),
        _ => false,
    }
}

/// Repetidos são tirados em `open` (o primeiro vale).
fn push_decl(v: &mut Vec<(Name, u8)>, n: &Name, flags: u8) { v.push((n.clone(), flags)); }

/// `let`/`const`/`class` e funções declaradas direto neste corpo (escopo de bloco).
fn lexical_decls(body: &[Stmt], out: &mut Vec<(Name, u8)>) {
    for s in body {
        match s {
            Stmt::Var(VarKind::Let | VarKind::Const, d) => for (p, _) in d { let mut ns = Vec::new(); pat_names(p, &mut ns); for n in ns { push_decl(out, &n, F_TDZ); } },
            Stmt::Class(c) => if let Some(n) = &c.name { push_decl(out, n, F_TDZ) },
            Stmt::Func(f) => if let Some(n) = &f.name { push_decl(out, n, 0) },
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind { Decl(VarKind), Assign }

impl Fx {
    fn new(chain: Vec<Outer>, captured: BTreeSet<Name>, all_heap: bool, dyn_this: bool, program: bool) -> Fx {
        Fx { ops: Vec::new(), strs: Vec::new(), funcs: Vec::new(), classes: Vec::new(), tmpl: Vec::new(), handlers: Vec::new(), tables: Vec::new(), layouts: Vec::new(),
            nics: 0, nname_ics: 0, scopes: Vec::new(), next: 0, max: 0, chain, captured, all_heap, dyn_this, program, callee: None, jts: Vec::new(), fins: Vec::new(),
            pending: Vec::new(), completion: 0, errnames: Vec::new(), str_ix: Default::default(), funcs_expr: Vec::new(), gen: false, asy: false }
    }
    fn finish(mut self, nparams: u16, fn_scope: bool) -> (Rc<Code>, Pending) {
        if self.max > u16::MAX as u32 - 2 { self.max = u16::MAX as u32 - 2; }
        let uses_args = self.ops.iter().any(|o| matches!(o, Op::Args(_) | Op::Rest(..)));
        let callee = self.callee.is_some();
        let code = Code {
            uses_args, callee, funcs_expr: core::mem::take(&mut self.funcs_expr),
            ops: self.ops, strs: self.strs, funcs: self.funcs, classes: self.classes, tmpl: self.tmpl, handlers: self.handlers, tables: self.tables, layouts: self.layouts,
            ics: (0..self.nics).map(|_| Cell::new(Ic::NADA)).collect(), name_ics: (0..self.nname_ics).map(|_| Cell::new((u32::MAX, u32::MAX, u32::MAX))).collect(),
            nregs: self.max as u16, nparams, fn_scope, errnames: core::mem::take(&mut self.errnames),
        };
        (Rc::new(code), core::mem::take(&mut self.pending))
    }

    // ── utilidades ──
    fn emit(&mut self, op: Op) -> usize { self.ops.push(op); self.ops.len() - 1 }
    fn here(&self) -> u32 { self.ops.len() as u32 }
    fn patch(&mut self, at: usize, to: u32) {
        match &mut self.ops[at] {
            Op::Jmp(t) | Op::JmpT(_, t) | Op::JmpF(_, t) | Op::JmpNullish(_, t) | Op::JmpNotUndef(_, t) | Op::Loop(t) | Op::ArrNext(_, _, _, t) | Op::IterNext(_, _, _, _, t) => *t = to,
            _ => {}
        }
    }
    fn patch_here(&mut self, at: usize) { let h = self.here(); self.patch(at, h); }
    fn reg(&mut self) -> R { let r = self.next; self.next += 1; if self.next > self.max { self.max = self.next; } r as R }
    fn regs(&mut self, n: usize) -> R { let r = self.next; self.next += n as u32; if self.next > self.max { self.max = self.next; } r as R }
    fn free_to(&mut self, r: R) { self.next = r as u32; }
    fn str(&mut self, s: &str) -> u32 {
        if let Some(i) = self.str_ix.get(s) { return *i; }
        let r: Rc<str> = Rc::from(s);
        self.strs.push(r.clone());
        let i = (self.strs.len() - 1) as u32;
        self.str_ix.insert(r, i);
        i
    }
    fn ic(&mut self) -> u32 { self.nics += 1; self.nics - 1 }
    fn heap(&self, n: &Name) -> bool { self.all_heap || self.captured.contains(n) }
    fn depth(&self) -> u16 { self.scopes.iter().filter(|s| s.layout.is_some()).count() as u16 }

    /// Abre um escopo com estes nomes. Os que ficam no heap ganham um layout (e `PushScope`/`PushFnScope`).
    fn open(&mut self, decls: &[(Name, u8)], force_heap: bool, func: bool) { self.open_pre(decls, force_heap, func, &[]) }
    fn open_pre(&mut self, decls: &[(Name, u8)], force_heap: bool, func: bool, pre: &[(Name, R)]) {
        let mut vars = Vec::new();
        let mut lay: Vec<(Name, u8)> = Vec::new();
        let mut ix: alloc::collections::BTreeMap<Name, usize> = alloc::collections::BTreeMap::new();
        for (n, fl) in decls {
            if ix.contains_key(n) { continue; }
            ix.insert(n.clone(), vars.len());
            if self.heap(n) { vars.push((n.clone(), Loc::Env(lay.len() as u16), false)); lay.push((n.clone(), *fl)); }
            else if let Some((_, r)) = pre.iter().find(|q| q.0 == *n) { vars.push((n.clone(), Loc::Reg(*r), false)); }
            else { let r = self.reg(); vars.push((n.clone(), Loc::Reg(r), false)); }
        }
        let layout = if !lay.is_empty() || force_heap {
            self.layouts.push(lay);
            let l = (self.layouts.len() - 1) as u16;
            self.emit(if func { Op::PushFnScope(l) } else { Op::PushScope(l) });
            Some(l)
        } else { None };
        // registradores de `let` começam `undefined` a cada entrada no bloco
        for (_, loc, _) in &vars { if let Loc::Reg(r) = loc { if !func { self.ops.push(Op::Undef(*r)); } } }
        self.scopes.push(CScope { vars, ix, layout, program: false });
    }
    fn close(&mut self, mark: R) {
        let s = self.scopes.pop().unwrap();
        if s.layout.is_some() { self.emit(Op::PopScope); }
        self.free_to(mark);
    }

    /// Onde está o nome agora.
    fn find(&self, n: &str) -> Where {
        let mut hops = 0u16;
        for s in self.scopes.iter().rev() {
            if s.program { return Where::Name; }
            if let Some((_, loc, c)) = s.ix.get(n).map(|&i| &s.vars[i]) {
                return match *loc { Loc::Reg(r) => Where::Reg(r, *c), Loc::Env(i) => Where::Env(hops, i) };
            }
            if s.layout.is_some() { hops += 1; }
        }
        if self.callee.as_deref() == Some(n) { return Where::Callee; }
        for o in &self.chain {
            if let Some(i) = o.iter().position(|x| &**x == n) { return Where::Env(hops, i as u16); }
            hops += 1;
        }
        Where::Name
    }
    fn get_var(&mut self, n: &Name, dst: R) {
        match self.find(n) {
            Where::Reg(r, _) => { if r != dst { self.emit(Op::Mov(dst, r)); } }
            Where::Env(h, i) => { self.emit(Op::GetEnv(dst, h, i)); }
            Where::Callee => { self.emit(Op::Callee(dst)); }
            Where::Name => { let k = self.str(n); let c = self.nname_ics; self.nname_ics += 1; self.emit(Op::GetName(dst, k, c)); }
        }
    }
    fn set_var(&mut self, n: &Name, src: R) {
        match self.find(n) {
            Where::Reg(r, c) => { if c { let k = self.str(&alloc::format!("'{n}' é constante")); self.emit(Op::TypeErr(k)); } else if r != src { self.emit(Op::Mov(r, src)); } }
            Where::Env(h, i) => { self.emit(Op::SetEnv(src, h, i)); }
            // a função de si mesma (expressão com nome): gravar não tem efeito
            Where::Callee => {}
            Where::Name => { let k = self.str(n); let c = self.nname_ics; self.nname_ics += 1; self.emit(Op::SetName(src, k, c)); }
        }
    }
    /// Declaração (`let`, `const`, `var` com valor, parâmetro, função): o nome está neste escopo ou no da função.
    fn store_decl(&mut self, n: &Name, src: R, is_const: bool) {
        // programa: nível de cima
        if self.program && self.scopes.len() == 1 { let k = self.str(n); self.emit(Op::InitLex(src, k, if is_const { F_CONST } else { 0 })); return; }
        let mut hops = 0u16;
        for si in (0..self.scopes.len()).rev() {
            let s = &self.scopes[si];
            if s.program { break; }
            if let Some(&vi) = s.ix.get(&**n) {
                let loc = s.vars[vi].1;
                match loc {
                    Loc::Reg(r) => { if r != src { self.emit(Op::Mov(r, src)); } if is_const { self.scopes[si].vars[vi].2 = true; } }
                    Loc::Env(i) => { self.emit(Op::InitEnv(src, hops, i, if is_const { F_CONST } else { 0 })); }
                }
                return;
            }
            if s.layout.is_some() { hops += 1; }
        }
        let k = self.str(n);
        self.emit(Op::InitLex(src, k, if is_const { F_CONST } else { 0 }));
    }
    /// `var x = v`: no programa vira propriedade do global; numa função, a variável da função.
    fn store_var(&mut self, n: &Name, src: R) {
        match self.find(n) {
            Where::Name if self.program => { let k = self.str(n); self.emit(Op::SetGlobalVar(src, k)); }
            Where::Reg(r, _) => { if r != src { self.emit(Op::Mov(r, src)); } }
            Where::Env(h, i) => { self.emit(Op::InitEnv(src, h, i, 0)); }
            _ => self.set_var(n, src),
        }
    }

    /// Funções declaradas no corpo: criadas na entrada do escopo.
    fn hoist_funcs(&mut self, body: &[Stmt]) {
        for s in body {
            if let Stmt::Func(f) = s {
                if let Some(n) = &f.name { let t = self.reg(); self.closure(f, t, None, false); self.store_decl(n, t, false); self.free_to(t); }
            }
        }
    }

    /// Cria uma closure; a função interna é traduzida agora, com a cadeia de escopos deste ponto.
    fn closure(&mut self, f: &Rc<Func>, dst: R, home: Option<R>, expr: bool) {
        // a cadeia: os escopos do heap abertos aqui (do mais interno) e depois os de fora
        let mut chain: Vec<Outer> = Vec::new();
        let mut stop = false;
        for s in self.scopes.iter().rev() {
            if s.program { stop = true; break; }
            if let Some(l) = s.layout { chain.push(self.layouts[l as usize].iter().map(|x| x.0.clone()).collect()); }
        }
        if !stop { chain.extend(self.chain.iter().cloned()); }
        if f.bc.get().is_none() { self.pending.push((f.clone(), chain, expr)); }
        self.funcs.push(f.clone());
        self.funcs_expr.push(expr);
        let i = (self.funcs.len() - 1) as u32;
        match home { Some(h) => self.emit(Op::Method(dst, i, h)), None => self.emit(Op::Closure(dst, i)) };
    }

    // ───────────── comandos ─────────────

    fn block(&mut self, body: &[Stmt]) {
        let mut decls = Vec::new();
        lexical_decls(body, &mut decls);
        let mark = self.next as R;
        if decls.is_empty() { for s in body { self.stmt(s); } self.free_to(mark); return; }
        self.open(&decls, false, false);
        self.hoist_funcs(body);
        for s in body { self.stmt(s); }
        self.close(mark);
    }

    fn stmt(&mut self, s: &Stmt) {
        let mark = self.next as R;
        match s {
            // C31: nunca chega aqui (stmt_ok recusa): módulos rodam na árvore
            Stmt::Import(..) | Stmt::Export(_) => {}
            Stmt::Expr(e) => self.ex_void(e),
            Stmt::Var(k, d) => {
                for (p, init) in d {
                    match init {
                        Some(e) => { let t = self.reg(); self.ex_named(e, t, p); self.bind(p, t, Bind::Decl(*k)); }
                        None => if *k != VarKind::Var { let t = self.reg(); self.emit(Op::Undef(t)); self.bind(p, t, Bind::Decl(*k)); },
                    }
                    self.free_to(mark);
                }
            }
            Stmt::Func(_) | Stmt::Empty => {}
            Stmt::Class(c) => { let t = self.reg(); self.class(c, t); if let Some(n) = &c.name { self.store_decl(n, t, false); } }
            Stmt::Return(e) => { let t = self.reg(); match e { Some(e) => self.ex(e, t), None => { self.emit(Op::Undef(t)); } } self.ret(t); }
            Stmt::If(c, t, e) => {
                let j = self.cond_jump(c, false);
                self.stmt(t);
                match e {
                    Some(e) => { let k = self.emit(Op::Jmp(0)); self.patch_here(j); self.stmt(e); self.patch_here(k); }
                    None => self.patch_here(j),
                }
            }
            Stmt::Block(b) => self.block(b),
            Stmt::Throw(e) => { let t = self.reg(); self.ex(e, t); self.emit(Op::Throw(t)); }
            Stmt::While(c, b) => self.while_(c, b, Vec::new()),
            Stmt::DoWhile(b, c) => self.do_while(b, c, Vec::new()),
            Stmt::For(i, t, u, b) => self.for_(i, t, u, b, Vec::new()),
            Stmt::ForIn(k, p, of, o, b) => self.for_in(*k, p, *of, o, b, Vec::new()),
            Stmt::Labeled(l, body) => {
                let mut labels = vec![l.clone()];
                let mut inner = &**body;
                while let Stmt::Labeled(l2, b2) = inner { labels.push(l2.clone()); inner = b2; }
                match inner {
                    Stmt::While(c, b) => self.while_(c, b, labels),
                    Stmt::DoWhile(b, c) => self.do_while(b, c, labels),
                    Stmt::For(i, t, u, b) => self.for_(i, t, u, b, labels),
                    Stmt::ForIn(k, p, of, o, b) => self.for_in(*k, p, *of, o, b, labels),
                    other => {
                        let d = self.depth();
                        self.jts.push(Jt { labels, is_loop: false, breaks: Vec::new(), conts: Vec::new(), break_depth: d, cont_depth: d, fins: self.fins.len(), cfins: self.fins.len() });
                        self.stmt(other);
                        let jt = self.jts.pop().unwrap();
                        for b in jt.breaks { self.patch_here(b); }
                    }
                }
            }
            Stmt::Break(l) => self.jump_out(l.as_ref(), false),
            Stmt::Continue(l) => self.jump_out(l.as_ref(), true),
            Stmt::Try(b, c, f) => self.try_(b, c.as_ref(), f.as_deref()),
            Stmt::Switch(d, cases) => self.switch(d, cases),
            Stmt::With(..) => unreachable!("with não é traduzido"),
        }
        self.free_to(mark);
    }

    /// Avalia a condição e pula se ela for `when` (verdadeira/falsa). Devolve o índice do salto.
    fn cond_jump(&mut self, c: &Expr, when: bool) -> usize {
        let t = self.reg();
        self.ex(c, t);
        let j = self.emit(if when { Op::JmpT(t, 0) } else { Op::JmpF(t, 0) });
        self.free_to(t);
        j
    }

    fn loop_jt(&mut self, labels: Vec<Name>, break_depth: u16, cont_depth: u16) { self.jts.push(Jt { labels, is_loop: true, breaks: Vec::new(), conts: Vec::new(), break_depth, cont_depth, fins: self.fins.len(), cfins: self.fins.len() }); }
    fn end_loop(&mut self, cont_at: u32, break_at: u32) {
        let jt = self.jts.pop().unwrap();
        for c in jt.conts { self.patch(c, cont_at); }
        for b in jt.breaks { self.patch(b, break_at); }
    }

    fn while_(&mut self, c: &Expr, b: &Stmt, labels: Vec<Name>) {
        let d = self.depth();
        let top = self.here();
        let j = self.cond_jump(c, false);
        self.loop_jt(labels, d, d);
        self.stmt(b);
        self.emit(Op::Loop(top));
        let end = self.here();
        self.patch(j, end);
        self.end_loop(top, end);
    }
    fn do_while(&mut self, b: &Stmt, c: &Expr, labels: Vec<Name>) {
        let d = self.depth();
        let top = self.here();
        self.loop_jt(labels, d, d);
        self.stmt(b);
        let cont = self.here();
        let t = self.reg();
        self.ex(c, t);
        let j = self.emit(Op::JmpF(t, 0));
        self.free_to(t);
        self.emit(Op::Loop(top));
        let end = self.here();
        self.patch(j, end);
        self.end_loop(cont, end);
    }
    fn for_(&mut self, init: &Option<ForInit>, test: &Option<Expr>, upd: &Option<Expr>, b: &Stmt, labels: Vec<Name>) {
        let mark = self.next as R;
        let outer = self.depth();
        let mut scoped = false;
        let mut per_iter = false;
        match init {
            Some(ForInit::Var(k, d)) if *k != VarKind::Var => {
                let mut decls = Vec::new();
                for (p, _) in d { let mut ns = Vec::new(); pat_names(p, &mut ns); for n in ns { push_decl(&mut decls, &n, F_TDZ); } }
                self.open(&decls, false, false);
                scoped = true;
                per_iter = self.scopes.last().unwrap().layout.is_some();
                for (p, e) in d { let t = self.reg(); match e { Some(e) => self.ex_named(e, t, p), None => { self.emit(Op::Undef(t)); } } self.bind(p, t, Bind::Decl(*k)); self.free_to(t); }
            }
            Some(ForInit::Var(k, d)) => for (p, e) in d { if let Some(e) = e { let t = self.reg(); self.ex_named(e, t, p); self.bind(p, t, Bind::Decl(*k)); self.free_to(t); } },
            Some(ForInit::Expr(e)) => { let t = self.reg(); self.ex(e, t); self.free_to(t); }
            None => {}
        }
        // `let` no heap: cada volta tem a sua cópia (closures do corpo veem o valor daquela volta)
        if per_iter { self.emit(Op::CloneScope); }
        let inner = self.depth();
        let top = self.here();
        let j = test.as_ref().map(|t| self.cond_jump(t, false));
        self.loop_jt(labels, inner, inner);
        self.stmt(b);
        let cont = self.here();
        if per_iter { self.emit(Op::CloneScope); }
        if let Some(u) = upd { self.ex_void(u); }
        self.emit(Op::Loop(top));
        let end = self.here();
        if let Some(j) = j { self.patch(j, end); }
        self.end_loop(cont, end);
        if scoped { self.close(mark); }
        let _ = outer;
    }
    #[allow(clippy::too_many_arguments)]
    fn for_in(&mut self, kind: Option<VarKind>, pat: &Pat, of: bool, obj: &Expr, b: &Stmt, labels: Vec<Name>) {
        if of { return self.for_of(kind, pat, obj, b, labels); }
        let mark = self.next as R;
        let d = self.depth();
        let arr = self.reg();
        let idx = self.reg();
        let item = self.reg();
        self.ex(obj, arr);
        self.emit(Op::ForInKeys(arr, arr));
        self.emit(Op::Num(idx, 0.0));
        let top = self.here();
        let next = self.emit(Op::ArrNext(item, arr, idx, 0));
        let lexical = kind.is_some_and(|k| k != VarKind::Var);
        let imark = self.next as R;
        if lexical {
            let mut decls = Vec::new();
            let mut ns = Vec::new();
            pat_names(pat, &mut ns);
            for n in ns { push_decl(&mut decls, &n, F_TDZ); }
            self.open(&decls, false, false);
        }
        let inner = self.depth();
        self.bind(pat, item, match kind { Some(k) => Bind::Decl(k), None => Bind::Assign });
        self.loop_jt(labels, d, inner);
        self.stmt(b);
        let cont = self.here();
        if lexical { self.close(imark); }
        self.emit(Op::Loop(top));
        let end = self.here();
        self.patch(next, end);
        self.end_loop(cont, end);
        self.free_to(mark);
    }

    /// C29: for…of preguiçoso (um gerador sem fim pode ser percorrido até um `break`) e `for await`. Sair antes do
    /// fim (break, return, exceção) passa por um `finally` invisível que chama `return()` do iterador; `continue` não.
    #[allow(clippy::too_many_arguments)]
    fn for_of(&mut self, kind: Option<VarKind>, pat: &Pat, obj: &Expr, b: &Stmt, labels: Vec<Name>) {
        let (obj, asy) = match obj { Expr::Unary("@await", x) => (&**x, true), _ => (obj, false) };
        let mark = self.next as R;
        let d = self.depth();
        let it = self.reg();
        let nx = self.reg();
        let idx = self.reg();
        let item = self.reg();
        let (c, v) = (self.reg(), self.reg());
        self.ex(obj, item);
        if asy { self.emit(Op::GetIter(it, nx, item, true)); } else { self.emit(Op::IterInit(it, nx, item)); }
        self.emit(Op::Num(idx, 0.0));
        let top = self.here();
        let next = if asy {
            let en = self.str("next");
            self.emit(Op::Call(item, nx, it, item, 0, en));
            self.emit(Op::Await(item, item));
            self.emit(Op::ResDone(idx, item));
            let j = self.emit(Op::JmpT(idx, 0));
            let k = self.str("value");
            let ic = self.ic();
            self.emit(Op::GetProp(item, item, k, ic));
            j
        } else { self.emit(Op::IterNext(item, it, nx, idx, 0)) };
        // o `break` deste laço passa pelo fechamento; o `continue`, não
        let bfins = self.fins.len();
        self.fins.push(Fin { comp: c, val: v, entry: Vec::new(), exits: Vec::new(), depth: d });
        self.loop_jt(labels, d, d);
        let li = self.jts.len() - 1;
        self.jts[li].fins = bfins;
        let start = self.here();
        let lexical = kind.is_some_and(|k| k != VarKind::Var);
        let imark = self.next as R;
        if lexical {
            let mut decls = Vec::new();
            let mut ns = Vec::new();
            pat_names(pat, &mut ns);
            for n in ns { push_decl(&mut decls, &n, F_TDZ); }
            self.open(&decls, false, false);
        }
        let inner = self.depth();
        self.jts[li].cont_depth = inner;
        self.bind(pat, item, match kind { Some(k) => Bind::Decl(k), None => Bind::Assign });
        self.stmt(b);
        let cont = self.here();
        if lexical { self.close(imark); }
        self.emit(Op::Loop(top));
        let protected_end = self.here();
        let f = self.fins.pop().unwrap();
        // saída antes do fim: fecha o iterador e segue o caminho (como um finally)
        let fin_at = self.here();
        self.handlers.push(Handler { start, end: protected_end, target: fin_at, reg: v, depth: d, comp: Some(c) });
        for j in &f.entry { self.patch(*j, fin_at); }
        if asy {
            let r = self.reg();
            self.emit(Op::AsyncIterClose(r, it, c));
            self.emit(Op::Await(r, r));
            self.free_to(r);
        } else { self.emit(Op::IterClose(it, nx, c)); }
        let table = self.tables.len() as u32;
        self.tables.push(Vec::new());
        self.emit(Op::EndFin(c, v, table));
        let after = self.emit(Op::Jmp(0));
        let mut tbl = vec![u32::MAX];
        let ret_at = self.here();
        if self.fins.is_empty() { tbl[0] = u32::MAX; } else { tbl[0] = ret_at; self.ret(v); }
        for e in f.exits { tbl.push(self.here()); self.route(e); }
        self.tables[table as usize] = tbl;
        let end = self.here();
        self.patch(after, end);
        self.patch(next, end);
        self.end_loop(cont, end);
        self.free_to(mark);
    }

    /// C29: `yield* x`, o algoritmo da especificação em instruções: repassa next/throw/return ao iterador de dentro.
    fn yield_star(&mut self, x: &Expr, dst: R) {
        let mark = self.next as R;
        let src = self.reg();
        let (it, nx, recv, m, r, t, val) = (self.reg(), self.reg(), self.reg(), self.reg(), self.reg(), self.reg(), self.reg());
        self.ex(x, src);
        self.emit(Op::GetIter(it, nx, src, self.asy));
        self.emit(Op::Undef(recv));
        self.emit(Op::Num(m, 0.0));
        let top = self.here();
        self.emit(Op::DelStep(r, it, nx, recv, m));
        // `return()` e o de dentro não tem `return`: o de fora retorna o valor recebido
        self.emit(Op::Num(t, 3.0));
        self.emit(Op::Bin(Bin::SEq, t, m, t));
        let j3 = self.emit(Op::JmpF(t, 0));
        self.ret(recv);
        self.patch_here(j3);
        if self.asy { self.emit(Op::Await(r, r)); }
        self.emit(Op::ResDone(t, r));
        let jnd = self.emit(Op::JmpF(t, 0));
        let k = self.str("value");
        let ic = self.ic();
        self.emit(Op::GetProp(val, r, k, ic));
        self.emit(Op::Num(t, 2.0));
        self.emit(Op::Bin(Bin::SEq, t, m, t));
        let j2 = self.emit(Op::JmpF(t, 0));
        self.ret(val);
        self.patch_here(j2);
        self.emit(Op::Mov(dst, val));
        let jend = self.emit(Op::Jmp(0));
        self.patch_here(jnd);
        if self.asy {
            let ic = self.ic();
            self.emit(Op::GetProp(val, r, k, ic));
            self.emit(Op::YieldDel(recv, val, m));
        } else { self.emit(Op::YieldDel(recv, r, m)); }
        self.emit(Op::Loop(top));
        self.patch_here(jend);
        self.free_to(mark);
    }

    fn switch(&mut self, d: &Expr, cases: &[(Option<Expr>, Vec<Stmt>)]) {
        let mark = self.next as R;
        let v = self.reg();
        self.ex(d, v);
        let mut decls = Vec::new();
        for (_, b) in cases { lexical_decls(b, &mut decls); }
        self.open(&decls, false, false);
        for (_, b) in cases { self.hoist_funcs(b); }
        let dd = self.depth();
        self.jts.push(Jt { labels: Vec::new(), is_loop: false, breaks: Vec::new(), conts: Vec::new(), break_depth: dd, cont_depth: dd, fins: self.fins.len(), cfins: self.fins.len() });
        let mut to_body: Vec<(usize, usize)> = Vec::new();
        let t = self.reg();
        let c = self.reg();
        for (i, (test, _)) in cases.iter().enumerate() {
            if let Some(test) = test { self.ex(test, t); self.emit(Op::Bin(Bin::SEq, c, v, t)); let j = self.emit(Op::JmpT(c, 0)); to_body.push((j, i)); }
        }
        let default = cases.iter().position(|x| x.0.is_none());
        let j_def = self.emit(Op::Jmp(0));
        let mut starts = Vec::new();
        for (_, b) in cases { starts.push(self.here()); for s in b { self.stmt(s); } }
        let end = self.here();
        for (j, i) in to_body { self.patch(j, starts[i]); }
        self.patch(j_def, default.map_or(end, |i| starts[i]));
        let jt = self.jts.pop().unwrap();
        for b in jt.breaks { self.patch(b, end); }
        self.close(mark);
    }

    /// `break`/`continue`: sai dos escopos do heap e passa pelos `finally` no caminho.
    fn jump_out(&mut self, label: Option<&Name>, cont: bool) {
        let Some(ji) = (0..self.jts.len()).rev().find(|&i| {
            let j = &self.jts[i];
            match label { Some(l) => j.labels.iter().any(|x| x == l) && (!cont || j.is_loop), None => j.is_loop || (!cont && j.labels.is_empty()) }
        }) else {
            // rótulo inexistente: o parser já recusaria; aqui vira erro de sintaxe em tempo de execução
            let k = self.str("break/continue fora de um laço"); self.emit(Op::TypeErr(k)); return;
        };
        self.route(Exit::Jump { jt: ji, cont });
    }

    /// Sai do ponto atual para `exit`: se há `finally` aberto entre aqui e o destino, vai para o mais interno (que
    /// depois continua o caminho); senão, fecha os escopos e pula.
    fn route(&mut self, exit: Exit) {
        let target_fins = match exit { Exit::Return => 0, Exit::Jump { jt, cont } => if cont { self.jts[jt].cfins } else { self.jts[jt].fins } };
        if self.fins.len() > target_fins {
            let fi = self.fins.len() - 1;
            let fdepth = self.fins[fi].depth;
            let cur = self.depth();
            for _ in fdepth..cur { self.emit(Op::PopScope); }
            let n = self.fins[fi].exits.len();
            self.fins[fi].exits.push(exit);
            let comp = self.fins[fi].comp;
            self.emit(Op::Num(comp, (3 + n) as f64));
            let j = self.emit(Op::Jmp(0));
            self.fins[fi].entry.push(j);
            return;
        }
        match exit {
            Exit::Return => unreachable!(),
            Exit::Jump { jt, cont } => {
                let want = if cont { self.jts[jt].cont_depth } else { self.jts[jt].break_depth };
                let cur = self.depth();
                for _ in want..cur { self.emit(Op::PopScope); }
                let j = self.emit(Op::Jmp(0));
                if cont { self.jts[jt].conts.push(j); } else { self.jts[jt].breaks.push(j); }
            }
        }
    }

    fn ret(&mut self, v: R) {
        if let Some(fi) = self.fins.len().checked_sub(1) {
            let val = self.fins[fi].val;
            if val != v { self.emit(Op::Mov(val, v)); }
            let fdepth = self.fins[fi].depth;
            let cur = self.depth();
            for _ in fdepth..cur { self.emit(Op::PopScope); }
            let comp = self.fins[fi].comp;
            self.emit(Op::Num(comp, 2.0));
            let j = self.emit(Op::Jmp(0));
            self.fins[fi].entry.push(j);
            return;
        }
        self.emit(Op::Ret(v));
    }

    fn try_(&mut self, body: &[Stmt], catch: Option<&(Option<Pat>, Vec<Stmt>)>, fin: Option<&[Stmt]>) {
        let d = self.depth();
        // registradores fixos do finally (fora da pilha de temporários do corpo)
        let fregs = fin.map(|_| { let c = self.reg(); let v = self.reg(); (c, v) });
        if let Some((c, v)) = fregs { self.fins.push(Fin { comp: c, val: v, entry: Vec::new(), exits: Vec::new(), depth: d }); }
        let start = self.here();
        self.block(body);
        let body_end = self.here();
        let mut to_fin = Vec::new();
        if let Some((c, _)) = fregs { self.emit(Op::Num(c, 0.0)); }
        to_fin.push(self.emit(Op::Jmp(0)));
        if let Some((param, cbody)) = catch {
            let ex = self.reg();
            let catch_at = self.here();
            self.handlers.push(Handler { start, end: body_end, target: catch_at, reg: ex, depth: d, comp: None });
            let mark = self.next as R;
            let mut decls = Vec::new();
            if let Some(p) = param { let mut ns = Vec::new(); pat_names(p, &mut ns); for n in ns { push_decl(&mut decls, &n, 0); } }
            lexical_decls(cbody, &mut decls);
            self.open(&decls, false, false);
            if let Some(p) = param { self.bind(p, ex, Bind::Decl(VarKind::Let)); }
            self.hoist_funcs(cbody);
            for s in cbody { self.stmt(s); }
            self.close(mark);
            if let Some((c, _)) = fregs { self.emit(Op::Num(c, 0.0)); }
            to_fin.push(self.emit(Op::Jmp(0)));
        }
        let protected_end = self.here();
        match fregs {
            None => { for j in to_fin { self.patch_here(j); } }
            Some((c, v)) => {
                let f = self.fins.pop().unwrap();
                // quem lança no corpo ou no catch: código 1, valor = a exceção
                let thrown_at = self.here();
                self.handlers.push(Handler { start, end: protected_end, target: thrown_at, reg: v, depth: d, comp: Some(c) });
                let fin_at = self.here();
                for j in to_fin { self.patch(j, fin_at); }
                for j in &f.entry { self.patch(*j, fin_at); }
                self.block(fin.unwrap());
                let table = self.tables.len() as u32;
                self.tables.push(Vec::new());
                self.emit(Op::EndFin(c, v, table));
                let after = self.emit(Op::Jmp(0));
                // saídas: `return` (2) e cada break/continue (3…), continuando o caminho daqui
                let mut tbl = vec![u32::MAX];
                let ret_at = self.here();
                if self.fins.is_empty() { tbl[0] = u32::MAX; } else { tbl[0] = ret_at; self.ret(v); }
                for e in f.exits { tbl.push(self.here()); self.route(e); }
                self.tables[table as usize] = tbl;
                self.patch_here(after);
            }
        }
        if let Some((c, _)) = fregs { self.free_to(c); }
    }

    // ───────────── padrões ─────────────

    fn bind(&mut self, p: &Pat, v: R, mode: Bind) {
        match p {
            Pat::Id(n) => match mode {
                Bind::Decl(VarKind::Var) => self.store_var(n, v),
                Bind::Decl(k) => self.store_decl(n, v, k == VarKind::Const),
                Bind::Assign => self.set_var(n, v),
            },
            Pat::Expr(e) => self.assign_to(e, v),
            Pat::Obj(props, rest) => {
                let mark = self.next as R;
                self.emit(Op::CheckCoercible(v));
                let used = rest.as_ref().map(|_| { let a = self.reg(); self.emit(Op::NewArr(a)); a });
                for (k, pat, d) in props {
                    let x = self.reg();
                    let key = self.reg();
                    match k {
                        PropName::Id(n) => { let s = self.str(n); self.emit(Op::Str(key, s)); }
                        PropName::Computed(e) => { self.ex(e, key); self.emit(Op::ToKey(key, key)); }
                    }
                    self.emit(Op::GetIdx(x, v, key));
                    if let Some(a) = used { self.emit(Op::ArrPush(a, key)); }
                    if let Some(d) = d { let j = self.emit(Op::JmpNotUndef(x, 0)); self.ex_named(d, x, pat); self.patch_here(j); }
                    self.bind(pat, x, mode);
                    self.free_to(x);
                }
                if let (Some(r), Some(a)) = (rest, used) { let o = self.reg(); self.emit(Op::ObjRest(o, v, a)); self.bind(r, o, mode); }
                self.free_to(mark);
            }
            Pat::Arr(items, rest) => {
                let mark = self.next as R;
                let a = self.reg();
                // C29: só os itens usados (um gerador sem fim desestrutura), e o iterador é fechado
                self.emit(Op::IterTake(a, v, items.len() as u16, rest.is_some()));
                for (i, it) in items.iter().enumerate() {
                    let Some((pat, d)) = it else { continue };
                    let x = self.reg();
                    self.emit(Op::GetI(x, a, i as u32));
                    if let Some(d) = d { let j = self.emit(Op::JmpNotUndef(x, 0)); self.ex_named(d, x, pat); self.patch_here(j); }
                    self.bind(pat, x, mode);
                    self.free_to(x);
                }
                if let Some(r) = rest { let x = self.reg(); self.emit(Op::ArrRest(x, a, items.len() as u16)); self.bind(r, x, mode); }
                self.free_to(mark);
            }
        }
    }

    /// Grava `v` num alvo de atribuição (`x`, `a.b`, `a[i]`).
    fn assign_to(&mut self, target: &Expr, v: R) {
        let mark = self.next as R;
        match target {
            Expr::Id(n) => self.set_var(n, v),
            Expr::Member(o, n, _) => { let b = self.reg(); self.ex(o, b); let k = self.str(n); let ic = self.ic(); self.emit(Op::SetProp(b, k, v, ic)); }
            Expr::Index(o, i, _) => { let b = self.reg(); self.ex(o, b); let k = self.reg(); self.ex(i, k); self.emit(Op::SetIdx(b, k, v)); }
            _ => { let k = self.str("alvo de atribuição inválido"); self.emit(Op::TypeErr(k)); }
        }
        self.free_to(mark);
    }

    // ───────────── expressões ─────────────

    /// Avalia dando nome a funções anônimas (`const f = () => …`).
    fn ex_named(&mut self, e: &Expr, dst: R, p: &Pat) {
        self.ex(e, dst);
        if let (Pat::Id(n), Expr::Function(f)) = (p, e) {
            if f.name.is_none() { let k = self.reg(); let s = self.str(n); self.emit(Op::Str(k, s)); self.emit(Op::SetFnName(dst, k)); self.free_to(k); }
        }
    }

    /// Avalia sem usar o valor: `i++`/`i += k` numa variável de registrador ficam numa ou duas instruções.
    fn ex_void(&mut self, e: &Expr) {
        let mark = self.next as R;
        match e {
            Expr::Update(_, d, x) => if let Expr::Id(n) = &**x { if let Where::Reg(r, false) = self.find(n) { self.emit(Op::ToNumeric(r, r)); self.emit(Op::Inc(r, r, *d)); return; } },
            Expr::Assign(op, p, v) if *op != "=" && Bin::of(&op[..op.len() - 1]).is_some() && matches!(**p, Pat::Id(_)) => {
                let Pat::Id(n) = &**p else { unreachable!() };
                if let Where::Reg(r, false) = self.find(n) {
                    let y = self.operand(v, &[]);
                    self.emit(Op::Bin(Bin::of(&op[..op.len() - 1]).unwrap(), r, r, y));
                    self.free_to(mark);
                    return;
                }
            }
            _ => {}
        }
        let t = self.reg();
        self.ex(e, t);
        self.free_to(mark);
    }

    /// Registrador com o valor de `e`: a própria variável, se é um registrador e nada depois (`later`) a muda.
    fn operand(&mut self, e: &Expr, later: &[&Expr]) -> R {
        if let Expr::Id(n) = e { if let Where::Reg(r, _) = self.find(n) { if !later.iter().any(|x| assigns(x)) { return r; } } }
        let t = self.reg();
        self.ex(e, t);
        t
    }

    fn ex(&mut self, e: &Expr, dst: R) {
        let mark = self.next as R;
        match e {
            Expr::Num(n) => { self.emit(Op::Num(dst, *n)); }
            Expr::BigInt(d) => { let k = self.str(d); self.emit(Op::Big(dst, k)); }
            Expr::ImportCall(_) | Expr::ImportMeta => { self.emit(Op::Undef(dst)); }
            Expr::Str(s) => { let k = self.str(s); self.emit(Op::Str(dst, k)); }
            Expr::Bool(b) => { self.emit(Op::Bool(dst, *b)); }
            Expr::Null => { self.emit(Op::Null(dst)); }
            Expr::Undefined => { self.emit(Op::Undef(dst)); }
            Expr::This => { self.emit(if self.dyn_this || self.program { Op::ThisDyn(dst) } else { Op::This(dst) }); }
            Expr::NewTarget => { self.emit(Op::NewTarget(dst)); }
            Expr::Id(n) => self.get_var(n, dst),
            Expr::Template(parts, exprs) => {
                let k = self.str(&parts[0]);
                self.emit(Op::Str(dst, k));
                let t = self.reg();
                for (i, x) in exprs.iter().enumerate() {
                    self.ex(x, t);
                    self.emit(Op::StrCat(dst, dst, t));
                    let p = parts.get(i + 1).map_or("", |p| p);
                    if !p.is_empty() { let k = self.str(p); self.emit(Op::Str(t, k)); self.emit(Op::StrCat(dst, dst, t)); }
                }
            }
            Expr::Tagged(tag, parts, exprs) => {
                let (f, this) = (self.reg(), self.reg());
                self.callee(tag, f, this);
                let base = self.regs(1 + exprs.len());
                self.tmpl.push(parts.clone());
                self.emit(Op::TagArr(base, (self.tmpl.len() - 1) as u32));
                for (i, x) in exprs.iter().enumerate() { self.ex(x, base + 1 + i as R); }
                let en = self.err_name(tag);
                self.emit(Op::Call(dst, f, this, base, (1 + exprs.len()) as u16, en));
            }
            Expr::Regex(b, f) => { let (bk, fk) = (self.str(b), self.str(f)); self.emit(Op::Regex(dst, bk, fk)); }
            Expr::Array(items) => {
                // os itens vão para temporários antes do array (o destino pode ser lido por um item: `a = [a]`)
                let a = self.reg();
                self.emit(Op::NewArr(a));
                let t = self.reg();
                for it in items {
                    match it {
                        None => { self.emit(Op::ArrHole(a)); }
                        Some(Expr::Spread(x)) => { self.ex(x, t); self.emit(Op::ArrSpread(a, t)); }
                        Some(x) => { self.ex(x, t); self.emit(Op::ArrPush(a, t)); }
                    }
                }
                self.emit(Op::Mov(dst, a));
            }
            Expr::Object(props) => self.object(props, dst),
            Expr::Function(f) => { self.closure(f, dst, None, f.name.is_some()); }
            Expr::Class(c) => self.class(c, dst),
            Expr::Unary(op, x) => self.unary(op, x, dst),
            Expr::Update(prefix, d, x) => {
                let old = self.reg();
                let n = self.reg();
                match &**x {
                    Expr::Member(o, name, _) => {
                        let b = self.reg(); self.ex(o, b);
                        let k = self.str(name); let ic = self.ic();
                        self.emit(Op::GetProp(old, b, k, ic));
                        self.emit(Op::ToNumeric(n, old));
                        self.emit(Op::Inc(old, n, *d));
                        let ic2 = self.ic();
                        self.emit(Op::SetProp(b, k, old, ic2));
                    }
                    Expr::Index(o, i, _) => {
                        let b = self.reg(); self.ex(o, b);
                        let k = self.reg(); self.ex(i, k); self.emit(Op::ToKey(k, k));
                        self.emit(Op::GetIdx(old, b, k));
                        self.emit(Op::ToNumeric(n, old));
                        self.emit(Op::Inc(old, n, *d));
                        self.emit(Op::SetIdx(b, k, old));
                    }
                    other => {
                        self.ex(other, old);
                        self.emit(Op::ToNumeric(n, old));
                        self.emit(Op::Inc(old, n, *d));
                        self.assign_to(other, old);
                    }
                }
                self.emit(Op::Mov(dst, if *prefix { old } else { n }));
            }
            Expr::Binary(..) => {
                // a espinha à esquerda sem recursão (`a + b + c + …` de milhares de termos)
                let mut spine: Vec<(&'static str, &Expr)> = Vec::new();
                let mut cur = e;
                while let Expr::Binary(op, l, r) = cur { spine.push((op, r)); cur = l; }
                spine.reverse();
                let rights: Vec<&Expr> = spine.iter().map(|x| x.1).collect();
                let acc = if spine.len() > 1 { self.reg() } else { dst };
                let mut left = self.operand(cur, &rights);
                let base = self.next as R;
                for (i, (op, r)) in spine.iter().enumerate() {
                    let y = self.operand(r, &rights[i + 1..]);
                    let out = if i + 1 == spine.len() { dst } else { acc };
                    match Bin::of(op) {
                        Some(b) => { self.emit(Op::Bin(b, out, left, y)); }
                        None => { let k = self.str("operador desconhecido"); self.emit(Op::TypeErr(k)); }
                    }
                    left = out;
                    self.free_to(base);
                }
            }
            Expr::Logical(op, a, b) => {
                self.ex(a, dst);
                match *op {
                    "&&" | "||" => { let j = self.emit(if *op == "&&" { Op::JmpF(dst, 0) } else { Op::JmpT(dst, 0) }); self.ex(b, dst); self.patch_here(j); }
                    _ => { let jn = self.emit(Op::JmpNullish(dst, 0)); let skip = self.emit(Op::Jmp(0)); self.patch_here(jn); self.ex(b, dst); self.patch_here(skip); }
                }
            }
            Expr::Cond(c, a, b) => {
                let j = self.cond_jump(c, false);
                self.ex(a, dst);
                let k = self.emit(Op::Jmp(0));
                self.patch_here(j);
                self.ex(b, dst);
                self.patch_here(k);
            }
            Expr::Assign(op, target, val) => self.assign(op, target, val, dst),
            Expr::Seq(v) => { for x in v { self.ex(x, dst); } if v.is_empty() { self.emit(Op::Undef(dst)); } }
            Expr::Member(..) | Expr::Index(..) | Expr::Call(..) => {
                let mut exits = Vec::new();
                self.chain(e, dst, None, &mut exits);
                if !exits.is_empty() {
                    let k = self.emit(Op::Jmp(0));
                    for j in exits { self.patch_here(j); }
                    self.emit(Op::Undef(dst));
                    self.patch_here(k);
                }
            }
            Expr::New(f, args) => {
                let fr = self.reg();
                self.ex(f, fr);
                let en = self.err_name(f);
                if args.iter().any(|a| matches!(a, Expr::Spread(_))) { let a = self.reg(); self.args_array(args, a); self.emit(Op::NewArr2(dst, fr, a, en)); }
                else { let base = self.regs(args.len()); for (i, a) in args.iter().enumerate() { self.ex(a, base + i as R); } self.emit(Op::New(dst, fr, base, args.len() as u16, en)); }
            }
            Expr::Spread(_) => { let k = self.str("'...' fora de lugar"); self.emit(Op::TypeErr(k)); }
            Expr::Super => { let k = self.str("'super' fora de lugar"); self.emit(Op::TypeErr(k)); }
            Expr::Await(x) => { self.ex(x, dst); self.emit(Op::Await(dst, dst)); }
            Expr::Yield(x, false) => {
                let t = self.reg();
                match x { Some(x) => self.ex(x, t), None => { self.emit(Op::Undef(t)); } }
                if self.asy { self.emit(Op::Await(t, t)); }
                self.emit(Op::Yield(dst, t));
                self.free_to(t);
            }
            Expr::Yield(Some(x), true) => self.yield_star(x, dst),
            Expr::Yield(None, true) => { self.emit(Op::Undef(dst)); }
        }
        self.free_to(mark);
    }

    fn err_name(&mut self, e: &Expr) -> u32 { let n = expr_name(e); self.str(&n) }

    fn unary(&mut self, op: &str, x: &Expr, dst: R) {
        match op {
            "typeof" => {
                if let Expr::Id(n) = x { if let Where::Name = self.find(n) { let k = self.str(n); self.emit(Op::TypeofName(dst, k)); return; } }
                self.ex(x, dst);
                self.emit(Op::Typeof(dst, dst));
            }
            "delete" => match x {
                Expr::Member(o, n, _) => { let b = self.reg(); self.ex(o, b); let k = self.reg(); let s = self.str(n); self.emit(Op::Str(k, s)); self.emit(Op::Delete(dst, b, k)); }
                Expr::Index(o, i, _) => { let b = self.reg(); self.ex(o, b); let k = self.reg(); self.ex(i, k); self.emit(Op::Delete(dst, b, k)); }
                _ => { self.ex(x, dst); self.emit(Op::Bool(dst, true)); }
            },
            "void" => { self.ex(x, dst); self.emit(Op::Undef(dst)); }
            "!" => { let r = self.operand(x, &[]); self.emit(Op::Not(dst, r)); }
            "-" => { let r = self.operand(x, &[]); self.emit(Op::Neg(dst, r)); }
            "+" => { let r = self.operand(x, &[]); self.emit(Op::ToNum(dst, r)); }
            "~" => { let r = self.operand(x, &[]); self.emit(Op::BitNot(dst, r)); }
            _ => { self.ex(x, dst); self.emit(Op::Undef(dst)); }
        }
    }

    fn assign(&mut self, op: &str, target: &Pat, val: &Expr, dst: R) {
        // `obj.p = v` / `obj[k] op= v`: o objeto (e a chave) antes do valor, uma vez só
        if let Pat::Expr(te) = target {
            match &**te {
                Expr::Member(o, n, _) if !matches!(**o, Expr::Super) => {
                    let b = self.reg(); self.ex(o, b);
                    self.emit(Op::CheckCoercible(b));
                    let k = self.str(n);
                    let mut skip = None;
                    if op == "=" { self.ex(val, dst); }
                    else {
                        let cur = self.reg(); let ic = self.ic();
                        self.emit(Op::GetProp(cur, b, k, ic));
                        skip = self.compound(op, cur, val, dst);
                    }
                    let ic = self.ic();
                    self.emit(Op::SetProp(b, k, dst, ic));
                    if let Some(j) = skip { self.patch_here(j); }
                    return;
                }
                Expr::Index(o, i, _) if !matches!(**o, Expr::Super) => {
                    let b = self.reg(); self.ex(o, b);
                    let key = self.reg(); self.ex(i, key); self.emit(Op::ToKey(key, key));
                    self.emit(Op::CheckCoercible(b));
                    let mut skip = None;
                    if op == "=" { self.ex(val, dst); }
                    else {
                        let cur = self.reg();
                        self.emit(Op::GetIdx(cur, b, key));
                        skip = self.compound(op, cur, val, dst);
                    }
                    self.emit(Op::SetIdx(b, key, dst));
                    if let Some(j) = skip { self.patch_here(j); }
                    return;
                }
                _ => {}
            }
        }
        if op == "=" {
            let t = self.reg();
            if let Pat::Id(n) = target { self.ex_named(val, t, &Pat::Id(n.clone())); } else { self.ex(val, t); }
            self.bind(target, t, Bind::Assign);
            self.emit(Op::Mov(dst, t));
            return;
        }
        let te = match target { Pat::Id(n) => Expr::Id(n.clone()), Pat::Expr(e) => (**e).clone(), _ => { let k = self.str("alvo inválido"); self.emit(Op::TypeErr(k)); return; } };
        let cur = self.reg();
        self.ex(&te, cur);
        let skip = self.compound(op, cur, val, dst);
        self.assign_to(&te, dst);
        if let Some(j) = skip { self.patch_here(j); }
    }

    /// `cur op= val` em `dst`. Nos lógicos (`&&=`…) devolve o salto que pula a gravação (o valor fica `cur`).
    fn compound(&mut self, op: &str, cur: R, val: &Expr, dst: R) -> Option<usize> {
        match op {
            "&&=" | "||=" | "??=" => {
                self.emit(Op::Mov(dst, cur));
                let j = match op {
                    "&&=" => self.emit(Op::JmpF(cur, 0)),
                    "||=" => self.emit(Op::JmpT(cur, 0)),
                    _ => { let jn = self.emit(Op::JmpNullish(cur, 0)); let skip = self.emit(Op::Jmp(0)); self.patch_here(jn); skip }
                };
                self.ex(val, dst);
                Some(j)
            }
            _ => {
                let r = self.reg();
                self.ex(val, r);
                match Bin::of(&op[..op.len() - 1]) { Some(b) => { self.emit(Op::Bin(b, dst, cur, r)); } None => { let k = self.str("operador desconhecido"); self.emit(Op::TypeErr(k)); } }
                None
            }
        }
    }

    fn object(&mut self, props: &[Prop], dst: R) {
        let o = self.reg();
        self.emit(Op::NewObj(o));
        let k = self.reg();
        let v = self.reg();
        for p in props {
            match p {
                Prop::KV(key, val) => {
                    let named = match key { PropName::Id(n) => { let s = self.str(n); self.emit(Op::Str(k, s)); Some(n.clone()) } PropName::Computed(e) => { self.ex(e, k); self.emit(Op::ToKey(k, k)); None } };
                    match val {
                        Expr::Function(f) if !f.arrow => { self.closure(f, v, Some(o), f.name.is_some()); }
                        _ => self.ex(val, v),
                    }
                    if let Expr::Function(f) = val { if f.name.is_none() { self.emit(Op::SetFnName(v, k)); } }
                    if named.as_deref() == Some("__proto__") { self.emit(Op::SetProtoLit(o, v)); } else { self.emit(Op::DefProp(o, k, v)); }
                }
                Prop::Get(key, f) | Prop::Set(key, f) => {
                    match key { PropName::Id(n) => { let s = self.str(n); self.emit(Op::Str(k, s)); } PropName::Computed(e) => { self.ex(e, k); self.emit(Op::ToKey(k, k)); } }
                    self.closure(f, v, Some(o), false);
                    self.emit(Op::DefAcc(o, k, v, matches!(p, Prop::Get(..))));
                }
                Prop::Spread(e) => { self.ex(e, v); self.emit(Op::ObjSpread(o, v)); }
            }
        }
        self.emit(Op::Mov(dst, o));
    }

    fn class(&mut self, c: &Rc<Class>, dst: R) {
        self.classes.push(c.clone());
        let i = (self.classes.len() - 1) as u32;
        self.emit(Op::Class(dst, i));
    }

    /// Argumentos com `...`: um array.
    fn args_array(&mut self, args: &[Expr], a: R) {
        self.emit(Op::NewArr(a));
        let t = self.reg();
        for x in args { match x { Expr::Spread(s) => { self.ex(s, t); self.emit(Op::ArrSpread(a, t)); } x => { self.ex(x, t); self.emit(Op::ArrPush(a, t)); } } }
        self.free_to(t);
    }

    /// Função e `this` de uma chamada (`o.m` → (o.m, o); `f` → (f, undefined)).
    fn callee(&mut self, f: &Expr, fr: R, this: R) {
        match f {
            Expr::Member(..) | Expr::Index(..) => { let mut exits = Vec::new(); self.chain(f, fr, Some(this), &mut exits); for j in exits { self.patch_here(j); } }
            _ => { self.ex(f, fr); self.emit(Op::Undef(this)); }
        }
    }

    /// Cadeia de membros/chamadas com `?.`: cada `?.` que acha null/undefined pula para o fim da cadeia inteira
    /// (`exits`). `this_out`: onde deixar o objeto (para chamar o resultado como método).
    fn chain(&mut self, e: &Expr, dst: R, this_out: Option<R>, exits: &mut Vec<usize>) {
        let mark = self.next as R;
        match e {
            Expr::Member(o, name, opt) => {
                if matches!(**o, Expr::Super) {
                    let k = self.reg(); let s = self.str(name); self.emit(Op::Str(k, s));
                    if let Some(t) = this_out { self.emit(Op::ThisDyn(t)); }
                    self.emit(Op::SuperGet(dst, k));
                    self.free_to(mark);
                    return;
                }
                let b = match this_out { Some(t) => t, None => self.reg() };
                self.chain_base(o, b, exits);
                if *opt { exits.push(self.emit(Op::JmpNullish(b, 0))); }
                let k = self.str(name);
                let ic = self.ic();
                self.errs_at(self.here(), o);
                self.emit(Op::GetProp(dst, b, k, ic));
            }
            Expr::Index(o, i, opt) => {
                let b = match this_out { Some(t) => t, None => self.reg() };
                self.chain_base(o, b, exits);
                if *opt { exits.push(self.emit(Op::JmpNullish(b, 0))); }
                let k = self.reg();
                self.ex(i, k);
                self.errs_at(self.here(), o);
                self.emit(Op::GetIdx(dst, b, k));
            }
            Expr::Call(f, args, opt) => {
                if matches!(**f, Expr::Super) {
                    let a = self.reg();
                    self.args_array(args, a);
                    self.emit(Op::SuperCall(dst, a));
                    if let Some(t) = this_out { self.emit(Op::Undef(t)); }
                    self.free_to(mark);
                    return;
                }
                let fr = self.reg();
                let this = self.reg();
                match &**f {
                    Expr::Member(..) | Expr::Index(..) | Expr::Call(..) => self.chain(f, fr, Some(this), exits),
                    other => { self.ex(other, fr); self.emit(Op::Undef(this)); }
                }
                if *opt { exits.push(self.emit(Op::JmpNullish(fr, 0))); }
                let en = self.err_name(f);
                if args.iter().any(|a| matches!(a, Expr::Spread(_))) {
                    let a = self.reg();
                    self.args_array(args, a);
                    self.emit(Op::CallArr(dst, fr, this, a, en));
                } else {
                    let base = self.regs(args.len());
                    for (i, a) in args.iter().enumerate() { self.ex(a, base + i as R); }
                    self.emit(Op::Call(dst, fr, this, base, args.len() as u16, en));
                }
                if let Some(t) = this_out { self.emit(Op::Undef(t)); }
            }
            other => { self.ex(other, dst); if let Some(t) = this_out { self.emit(Op::Undef(t)); } }
        }
        self.free_to(mark);
    }
    fn chain_base(&mut self, o: &Expr, b: R, exits: &mut Vec<usize>) {
        match o {
            Expr::Member(..) | Expr::Index(..) | Expr::Call(..) => self.chain(o, b, None, exits),
            other => self.ex(other, b),
        }
    }
    /// Nome da expressão para a mensagem "não dá para ler 'x' de undefined (nome)" da instrução em `pc`.
    fn errs_at(&mut self, pc: u32, o: &Expr) { let n = expr_name(o); let k = self.str(&n); self.errnames.push((pc, k)); }
}

/// Como o interpretador de árvore nomeia uma expressão nas mensagens.
pub fn expr_name(e: &Expr) -> String {
    match e { Expr::Id(n) => String::from(&**n), Expr::Member(o, n, _) => alloc::format!("{}.{}", expr_name(o), n), Expr::Call(f, ..) => alloc::format!("{}(...)", expr_name(f)), _ => "a expressão".into() }
}
