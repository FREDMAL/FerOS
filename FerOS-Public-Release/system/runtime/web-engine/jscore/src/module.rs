//! C31: módulos ES — `import`/`export`, `import()`, `import.meta` e `<script type="module">`.
//!
//! O carregamento (baixar o código e os módulos que ele pede, em paralelo) é escrito em JavaScript no prelúdio, sobre
//! o mesmo `fetch` da página; daqui vêm os passos que precisam do motor:
//! * `__fer_module_parse(url, código)`: lê o módulo, guarda o registro e devolve os endereços que ele importa;
//! * `__fer_module_eval(url)`: liga e roda o grafo (dependências primeiro, ciclos permitidos) e devolve o namespace.
//!
//! O escopo de um módulo é um `Scope` próprio marcado `global` (os nomes dele não vão para `window`) com o escopo
//! global de verdade por cima. Cada `import` vira uma entrada `F_IMPORT` nesse escopo cujo valor é o número de uma
//! célula: quem lê vai ao escopo do módulo que exporta e pega o valor de agora (ligação viva, como manda a
//! especificação: `export let n` que muda depois aparece mudado em quem importou).
use crate::ast::*;
use crate::rt::*;
use crate::value::*;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

const ST_LINKED: u8 = 1;
const ST_EVALUATING: u8 = 2;
const ST_DONE: u8 = 3;
const ST_ERROR: u8 = 4;

pub struct ModRec {
    pub url: Rc<str>,
    body: Rc<Vec<Stmt>>,
    /// (endereço do módulo, ligação)
    imports: Vec<(Rc<str>, ImportSpec)>,
    /// (nome exportado, nome local)
    local_exports: Vec<(Name, Name)>,
    /// (nome exportado, módulo, nome lá — `*` = o namespace inteiro)
    indirect: Vec<(Name, Rc<str>, Name)>,
    stars: Vec<Rc<str>>,
    pub requested: Vec<Rc<str>>,
    scope: Option<Rc<Scope>>,
    state: u8,
    error: Option<Value>,
    namespace: Option<Oid>,
    meta: Option<Oid>,
}

/// Célula de um `import`: (módulo, nome exportado) e, depois da primeira leitura, onde a ligação mora.
pub struct ImportCell { module: usize, name: Name, resolved: RefCell<Option<Bind>> }

#[derive(Clone)]
enum Bind { Local(usize, Name), Namespace(usize) }

fn find(rt: &Rt, url: &str) -> Option<usize> { rt.modules.iter().position(|m| &*m.url == url) }

/// Resolve um especificador contra o endereço de quem importa. Nome solto (`"react"`) não tem mapa: erro.
pub fn resolve_specifier(base: &str, spec: &str) -> Option<String> {
    let s = spec.trim();
    if s.starts_with("./") || s.starts_with("../") || s.starts_with('/') || s.starts_with("http://") || s.starts_with("https://") || s.starts_with("data:") {
        return Some(crate::page::resolve_url(base, s));
    }
    None
}

/// Lê um módulo e guarda o registro. Devolve os endereços que ele pede (na ordem do código).
pub fn parse_and_register(rt: &mut Rt, url: &str, src: &str) -> Result<Vec<Rc<str>>, String> {
    if let Some(i) = find(rt, url) { return Ok(rt.modules[i].requested.clone()); }
    let body = crate::parser::parse_module(src).map_err(|e| format!("erro de sintaxe no módulo {url}: {} (posição {})", e.msg, e.pos))?;
    let base = url.split('#').next().unwrap_or(url);
    let mut requested: Vec<Rc<str>> = Vec::new();
    let need = |spec: &str, requested: &mut Vec<Rc<str>>| -> Result<Rc<str>, String> {
        let u: Rc<str> = Rc::from(resolve_specifier(base, spec).ok_or_else(|| format!("o módulo {url} importa \"{spec}\": nomes sem caminho (./, ../ ou /) precisam de um mapa de importação, que o Fer ainda não tem"))?.as_str());
        if !requested.contains(&u) { requested.push(u.clone()); }
        Ok(u)
    };
    let (mut imports, mut local_exports, mut indirect, mut stars) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for s in &body {
        match s {
            Stmt::Import(specs, from) => { let u = need(from, &mut requested)?; for sp in specs { imports.push((u.clone(), sp.clone())); } }
            Stmt::Export(d) => match d {
                ExportDecl::Decl(s) => {
                    let mut names = Vec::new();
                    match &**s {
                        Stmt::Var(_, ds) => for (p, _) in ds { pat_names(p, &mut names); },
                        Stmt::Func(f) => if let Some(n) = &f.name { names.push(n.clone()); },
                        Stmt::Class(c) => if let Some(n) = &c.name { names.push(n.clone()); },
                        _ => {}
                    }
                    for n in names { local_exports.push((n.clone(), n)); }
                }
                ExportDecl::Default(_) => local_exports.push((Rc::from("default"), Rc::from("*default*"))),
                ExportDecl::DefaultDecl(s) => {
                    let n = match &**s { Stmt::Func(f) => f.name.clone(), Stmt::Class(c) => c.name.clone(), _ => None }.unwrap_or_else(|| Rc::from("default"));
                    local_exports.push((Rc::from("default"), n));
                }
                ExportDecl::Named(v, None) => for (l, e) in v { local_exports.push((e.clone(), l.clone())); },
                ExportDecl::Named(v, Some(from)) => { let u = need(from, &mut requested)?; for (l, e) in v { indirect.push((e.clone(), u.clone(), l.clone())); } }
                ExportDecl::All(Some(alias), from) => { let u = need(from, &mut requested)?; indirect.push((alias.clone(), u, Rc::from("*"))); }
                ExportDecl::All(None, from) => { let u = need(from, &mut requested)?; stars.push(u); }
            },
            _ => {}
        }
    }
    rt.modules.push(ModRec { url: Rc::from(url), body: Rc::new(body), imports, local_exports, indirect, stars, requested: requested.clone(), scope: None, state: 0, error: None, namespace: None, meta: None });
    Ok(requested)
}

fn pat_names(p: &Pat, out: &mut Vec<Name>) {
    match p {
        Pat::Id(n) => out.push(n.clone()),
        Pat::Obj(v, r) => { for (_, q, _) in v { pat_names(q, out); } if let Some(r) = r { pat_names(r, out); } }
        Pat::Arr(v, r) => { for (q, _) in v.iter().flatten() { pat_names(q, out); } if let Some(r) = r { pat_names(r, out); } }
        Pat::Expr(_) => {}
    }
}

/// ResolveExport: onde mora a ligação `name` exportada por `m` (seguindo reexportações e `export *`).
fn resolve_export(rt: &Rt, m: usize, name: &str, seen: &mut Vec<(usize, Name)>) -> Option<Bind> {
    if seen.iter().any(|(a, b)| *a == m && &**b == name) { return None; }
    seen.push((m, Rc::from(name)));
    let rec = &rt.modules[m];
    if let Some((_, l)) = rec.local_exports.iter().find(|(e, _)| &**e == name) {
        // `import { a } …; export { a }`: a ligação é a do outro módulo
        if let Some((u, sp)) = rec.imports.iter().find(|(_, sp)| match sp { ImportSpec::Named(_, loc) | ImportSpec::Default(loc) | ImportSpec::Namespace(loc) => loc == l }) {
            let t = find(rt, u)?;
            return match sp { ImportSpec::Namespace(_) => Some(Bind::Namespace(t)), ImportSpec::Default(_) => resolve_export(rt, t, "default", seen), ImportSpec::Named(i, _) => resolve_export(rt, t, i, seen) };
        }
        return Some(Bind::Local(m, l.clone()));
    }
    if let Some((_, u, i)) = rec.indirect.iter().find(|(e, _, _)| &**e == name) {
        let t = find(rt, u)?;
        return if &**i == "*" { Some(Bind::Namespace(t)) } else { resolve_export(rt, t, i, seen) };
    }
    if name == "default" { return None; }
    let mut found: Option<Bind> = None;
    for u in rec.stars.clone() {
        let Some(t) = find(rt, &u) else { continue };
        if let Some(b) = resolve_export(rt, t, name, seen) {
            match (&found, &b) {
                (None, _) => found = Some(b),
                // a mesma ligação por dois caminhos não é ambígua
                (Some(Bind::Local(a, x)), Bind::Local(c, y)) if a == c && x == y => {}
                (Some(Bind::Namespace(a)), Bind::Namespace(c)) if a == c => {}
                _ => return None,
            }
        }
    }
    found
}

fn export_names(rt: &Rt, m: usize, seen: &mut Vec<usize>) -> Vec<Name> {
    if seen.contains(&m) { return Vec::new(); }
    seen.push(m);
    let rec = &rt.modules[m];
    let mut v: Vec<Name> = rec.local_exports.iter().map(|(e, _)| e.clone()).chain(rec.indirect.iter().map(|(e, _, _)| e.clone())).collect();
    for u in rec.stars.clone() {
        if let Some(t) = find(rt, &u) { for n in export_names(rt, t, seen) { if &*n != "default" && !v.contains(&n) { v.push(n); } } }
    }
    v
}

fn read_bind(rt: &mut Rt, b: &Bind, label: &str) -> Res {
    match b {
        Bind::Namespace(t) => Ok(Value::Obj(namespace(rt, *t)?)),
        Bind::Local(t, local) => {
            let Some(sc) = rt.modules[*t].scope.clone() else { return rt.ref_err(&format!("'{label}' ainda não existe (o módulo não foi ligado)")) };
            let hit = sc.vars.borrow().iter().find(|x| x.0 == *local).map(|x| (x.1.clone(), x.2));
            match hit {
                Some((_, fl)) if fl & F_TDZ != 0 => rt.ref_err(&format!("'{label}' usada antes de ser inicializada (importação circular?)")),
                Some((v, fl)) if fl & F_IMPORT != 0 => read_import(rt, &v),
                Some((v, _)) => Ok(v),
                None => rt.ref_err(&format!("'{label}' não está definida no módulo")),
            }
        }
    }
}

/// Valor atual de uma ligação de `import` (a entrada guarda o número da célula).
pub fn read_import(rt: &mut Rt, cell: &Value) -> Res {
    let Value::Num(i) = cell else { return Ok(Value::Undef) };
    let i = *i as usize;
    let (m, name, cached) = match rt.import_cells.get(i) { Some(c) => (c.module, c.name.clone(), c.resolved.borrow().clone()), None => return Ok(Value::Undef) };
    let b = match cached {
        Some(b) => b,
        None => match resolve_export(rt, m, &name, &mut Vec::new()) {
            Some(b) => { *rt.import_cells[i].resolved.borrow_mut() = Some(b.clone()); b }
            None => { let u = rt.modules[m].url.clone(); let e = rt.protos.syntax_error; return rt.throw(e, &format!("o módulo {u} não exporta '{name}'")); }
        },
    };
    read_bind(rt, &b, &name)
}

/// Objeto namespace de um módulo (`import * as ns`, `import()`): nomes em ordem, só leitura, vivos.
pub fn namespace(rt: &mut Rt, m: usize) -> Res<Oid> {
    if let Some(o) = rt.modules[m].namespace { return Ok(o); }
    let mut names = export_names(rt, m, &mut Vec::new());
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let o = rt.new_obj_proto(None, Kind::Plain, "Module")?;
    rt.modules[m].namespace = Some(o);
    for n in names {
        let data = rt.new_array(vec![Value::Num(m as f64), Value::Str(n.clone())])?;
        let g = rt.native_data(&n, |rt, _, _, d| {
            let m = match rt.get(d, "0")? { Value::Num(x) => x as usize, _ => return Ok(Value::Undef) };
            let Value::Str(n) = rt.get(d, "1")? else { return Ok(Value::Undef) };
            match resolve_export(rt, m, &n, &mut Vec::new()) { Some(b) => read_bind(rt, &b, &n), None => rt.ref_err(&format!("'{n}' é ambígua neste módulo")) }
        }, data)?;
        if let Value::Obj(go) = g { rt.obj_mut(o).props.set(n.clone(), PVal::Acc(Some(go), None), true); }
    }
    let tag = rt.wk.to_string_tag.clone();
    rt.obj_mut(o).props.set(tag, PVal::Data(Value::str("Module")), false);
    rt.obj_mut(o).extensible = false;
    Ok(o)
}

/// Cria o escopo, as ligações de `import` e iça as declarações (funções já existem antes de qualquer módulo rodar).
fn link(rt: &mut Rt, m: usize) -> Res<()> {
    if rt.modules[m].scope.is_some() { return Ok(()); }
    let gs = rt.gscope.clone();
    let sc = Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: Some(gs), this: RefCell::new(Some(Value::Undef)), func: None, new_target: Value::Undef, global: true });
    let url = rt.modules[m].url.clone();
    sc.declare(&Rc::from("\0module"), Value::Str(url.clone()), F_CONST);
    rt.modules[m].scope = Some(sc.clone());
    rt.modules[m].state = ST_LINKED;
    for (u, sp) in rt.modules[m].imports.clone() {
        let Some(t) = find(rt, &u) else { let e = rt.protos.type_error; return rt.throw(e, &format!("o módulo {u} não foi carregado")); };
        match &sp {
            ImportSpec::Namespace(local) => { let ns = namespace(rt, t)?; sc.declare(local, Value::Obj(ns), F_CONST); }
            ImportSpec::Default(local) | ImportSpec::Named(_, local) => {
                let name: Name = match &sp { ImportSpec::Named(i, _) => i.clone(), _ => Rc::from("default") };
                if resolve_export(rt, t, &name, &mut Vec::new()).is_none() { let e = rt.protos.syntax_error; return rt.throw(e, &format!("o módulo {} não exporta '{name}' (pedido por {url})", rt.modules[t].url)); }
                rt.import_cells.push(ImportCell { module: t, name, resolved: RefCell::new(None) });
                sc.declare(local, Value::Num((rt.import_cells.len() - 1) as f64), F_IMPORT | F_CONST);
            }
        }
    }
    let body = rt.modules[m].body.clone();
    rt.hoist(&body, &sc, true);
    Ok(())
}

/// Liga e roda o módulo e o que ele importa (cada um uma vez; num ciclo, quem já está rodando não roda de novo).
pub fn evaluate(rt: &mut Rt, m: usize) -> Res<()> {
    match rt.modules[m].state {
        ST_DONE | ST_EVALUATING => return Ok(()),
        ST_ERROR => { let e = rt.modules[m].error.clone().unwrap_or(Value::Undef); return Err(Ctl::Throw(e)); }
        _ => {}
    }
    link(rt, m)?;
    rt.modules[m].state = ST_EVALUATING;
    let r = (|| -> Res<()> {
        for u in rt.modules[m].requested.clone() {
            let Some(t) = find(rt, &u) else { let e = rt.protos.type_error; return rt.throw(e, &format!("o módulo {u} não foi carregado")); };
            link(rt, t)?;
        }
        for u in rt.modules[m].requested.clone() { if let Some(t) = find(rt, &u) { evaluate(rt, t)?; } }
        let sc = rt.modules[m].scope.clone().unwrap();
        let body = rt.modules[m].body.clone();
        for s in body.iter() { rt.exec(s, &sc)?; }
        Ok(())
    })();
    match r {
        Ok(()) => { rt.modules[m].state = ST_DONE; Ok(()) }
        Err(Ctl::Throw(e)) => { rt.modules[m].state = ST_ERROR; rt.modules[m].error = Some(e.clone()); Err(Ctl::Throw(e)) }
        Err(e) => { rt.modules[m].state = ST_ERROR; Err(e) }
    }
}

/// Endereço do módulo em que este código está (ou o da página, num script clássico).
fn referrer(rt: &Rt, sc: &Rc<Scope>) -> String {
    let mut s = Some(sc.clone());
    while let Some(c) = s {
        if let Some(x) = c.vars.borrow().iter().find(|x| &*x.0 == "\0module") { if let Value::Str(u) = &x.1 { return String::from(&**u); } }
        s = c.parent.clone();
    }
    rt.host.url.clone()
}

/// `import(especificador)`: uma promessa do namespace.
pub fn dynamic_import(rt: &mut Rt, spec: &Value, sc: &Rc<Scope>) -> Res {
    let base = referrer(rt, sc);
    let spec = match rt.to_str(spec) { Ok(s) => s, Err(Ctl::Throw(e)) => return crate::builtins::promise_rejected(rt, e), Err(e) => return Err(e) };
    let base = String::from(base.split('#').next().unwrap_or(&base));
    let Some(url) = resolve_specifier(&base, &spec) else {
        let e = rt.error_obj(rt.protos.type_error, &format!("import(\"{spec}\"): nomes sem caminho (./, ../ ou /) precisam de um mapa de importação, que o Fer ainda não tem"));
        return crate::builtins::promise_rejected(rt, e);
    };
    let f = rt.get(&Value::Obj(rt.global), "__fer_import")?;
    if !rt.is_callable(&f) { let e = rt.error_obj(rt.protos.type_error, "módulos indisponíveis"); return crate::builtins::promise_rejected(rt, e); }
    rt.call(&f, Value::Undef, &[Value::str(&url)])
}

/// `import.meta`: `{ url, resolve(especificador) }` do módulo.
pub fn import_meta(rt: &mut Rt, sc: &Rc<Scope>) -> Res {
    let url = referrer(rt, sc);
    let Some(m) = find(rt, &url) else { return Ok(Value::Undef) };
    if let Some(o) = rt.modules[m].meta { return Ok(Value::Obj(o)); }
    let o = rt.new_obj_proto(None, Kind::Plain, "Object")?;
    let clean = String::from(url.split('#').next().unwrap_or(&url));
    rt.define(o, "url", Value::str(&clean), true);
    let r = rt.native_data("resolve", |rt, _, a, d| {
        let base = rt.to_str(d)?;
        let spec = rt.to_str(&a.first().cloned().unwrap_or(Value::Undef))?;
        match resolve_specifier(&base, &spec) { Some(u) => Ok(Value::str(&u)), None => rt.type_err(&format!("não sei resolver \"{spec}\" sem mapa de importação")) }
    }, Value::str(&clean))?;
    rt.define(o, "resolve", r, true);
    rt.modules[m].meta = Some(o);
    Ok(Value::Obj(o))
}

/// Os nativos que o carregador do prelúdio usa.
pub fn install(rt: &mut Rt) {
    let g = rt.global;
    rt.method(g, "__fer_module_parse", |rt, _, a, _| {
        let url = rt.to_str(&a.first().cloned().unwrap_or(Value::Undef))?;
        let src = rt.to_str(&a.get(1).cloned().unwrap_or(Value::Undef))?;
        match parse_and_register(rt, &url, &src) {
            Ok(deps) => { let v = deps.iter().map(|u| Value::Str(u.clone())).collect(); rt.new_array(v) }
            Err(m) => { let e = rt.protos.syntax_error; rt.throw(e, &m) }
        }
    }, 2);
    rt.method(g, "__fer_module_eval", |rt, _, a, _| {
        let url = rt.to_str(&a.first().cloned().unwrap_or(Value::Undef))?;
        let Some(m) = find(rt, &url) else { return rt.type_err(&format!("o módulo {url} não foi carregado")) };
        evaluate(rt, m)?;
        Ok(Value::Obj(namespace(rt, m)?))
    }, 1);
    rt.method(g, "__fer_module_deps", |rt, _, a, _| {
        let url = rt.to_str(&a.first().cloned().unwrap_or(Value::Undef))?;
        match find(rt, &url) { Some(m) => { let v = rt.modules[m].requested.iter().map(|u| Value::Str(u.clone())).collect(); rt.new_array(v) } None => Ok(Value::Null) }
    }, 1);
    rt.method(g, "__fer_modules_done", |rt, _, _, _| { rt.host.modules_done = true; Ok(Value::Undef) }, 0);
}
