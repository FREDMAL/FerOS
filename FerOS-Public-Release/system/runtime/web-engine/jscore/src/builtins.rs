//! Biblioteca padrão: Object, Function, Array, String, Number, Boolean, Symbol, Math, JSON, Error*, RegExp, Date,
//! Map/Set/WeakMap/WeakSet, Promise, os globais (parseInt, encodeURIComponent…), `console` e os timers.
use crate::regex::Regex;
use crate::rt::*;
use crate::value::*;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

#[path = "builtins_sym.rs"]
mod sym;
#[path = "builtins_big.rs"]
mod big;
#[path = "builtins_typed.rs"]
pub(crate) mod typed;
#[path = "builtins_weak.rs"]
mod weak;
#[path = "builtins_intl.rs"]
pub(crate) mod intl;

/// C31: separa os milhares de um inteiro (texto com sinal opcional) como o idioma escreve (`en`: `1,234`;
/// `pt`/`de`/`es`…: `1.234`).
pub fn intl_group_digits(int: &str, locale: &str) -> String {
    let (sign, d) = if let Some(r) = int.strip_prefix('-') { ("-", r) } else { ("", int) };
    let sep = intl_group_sep(locale);
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() { if i > 0 && (d.len() - i) % 3 == 0 { out.push(sep); } out.push(c); }
    format!("{sign}{out}")
}
/// Separador de milhares e decimal do idioma.
pub fn intl_group_sep(locale: &str) -> char { if intl_comma_decimal(locale) { '.' } else { ',' } }
pub fn intl_comma_decimal(locale: &str) -> bool {
    let l = locale.to_ascii_lowercase();
    ["pt", "de", "es", "it", "fr", "nl", "id", "tr", "ru", "pl", "da", "nb", "sv", "fi", "cs", "ro", "el", "hu"].iter().any(|p| l == *p || l.starts_with(&format!("{p}-")))
}

fn arg(a: &[Value], i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Undef) }
fn num(rt: &mut Rt, a: &[Value], i: usize) -> Res<f64> { let v = arg(a, i); rt.to_number(&v) }
fn s(rt: &mut Rt, v: &Value) -> Res<Rc<str>> { rt.to_str(v) }
fn ok_str(t: &str) -> Res { Ok(Value::str(t)) }

pub fn install(rt: &mut Rt) {
    // protótipos-base primeiro: os nativos criados depois já nascem com o protótipo certo
    let op = rt.alloc(Obj { proto: None, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" });
    rt.protos.object = Some(op);
    let fp = rt.alloc(Obj { proto: Some(op), props: Props::default(), kind: Kind::Native(|_, _, _, _| Ok(Value::Undef), Value::Undef), extensible: true, class: "Function" });
    rt.protos.function = Some(fp);
    let g = rt.global;
    rt.obj_mut(g).proto = Some(op);
    for n in ["globalThis", "window", "self", "top", "parent", "frames"] { rt.define(g, n, Value::Obj(g), false); }
    rt.sym_iterator = rt.new_symbol("Symbol.iterator");
    // C31: os bem conhecidos existem antes de qualquer built-in (vários os usam como chave)
    {
        let mut mk = |n: &str| match rt.new_symbol(&format!("Symbol.{n}")) { Value::Sym(k) => k, _ => Rc::from("") };
        let wk = crate::rt::WellKnown { to_primitive: mk("toPrimitive"), has_instance: mk("hasInstance"), to_string_tag: mk("toStringTag"),
            is_concat_spreadable: mk("isConcatSpreadable"), species: mk("species"), unscopables: mk("unscopables"), match_: mk("match"),
            match_all: mk("matchAll"), replace: mk("replace"), search: mk("search"), split: mk("split"), ordinary_has_instance: None };
        rt.wk = wk;
    }

    install_object(rt, op);
    install_function(rt, fp);
    install_array(rt);
    install_string(rt);
    install_number_bool(rt);
    install_symbol(rt);
    install_errors(rt);
    install_math(rt);
    install_json(rt);
    install_regexp(rt);
    install_date(rt);
    install_collections(rt);
    install_promise(rt);
    typed::install(rt);
    install_proxy_reflect(rt);
    crate::vm::coro::install(rt);
    install_globals(rt);
    big::install(rt);
    weak::install(rt);
    intl::install(rt);
    sym::install(rt);
    // Number.parseFloat/parseInt são as mesmas funções globais
    let g = rt.global;
    if let (Some(n), Some(pf), Some(pi)) = (rt.global_get_obj("Number"), rt.global_get_obj("parseFloat"), rt.global_get_obj("parseInt")) { rt.define(n, "parseFloat", Value::Obj(pf), false); rt.define(n, "parseInt", Value::Obj(pi), false); }
    let _ = g;
}

/// Construtor nativo `name` com protótipo `proto` (cria se `None`), registrado no global.
fn ctor(rt: &mut Rt, name: &str, f: NativeFn, len: u32, proto: Option<Oid>) -> (Oid, Oid) {
    let c = rt.native(name, f, len);
    let p = match proto { Some(p) => p, None => { let op = rt.protos.object; rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" }) } };
    rt.define(c, "prototype", Value::Obj(p), false);
    rt.define(p, "constructor", Value::Obj(c), false);
    let g = rt.global;
    rt.define(g, name, Value::Obj(c), false);
    (c, p)
}

// ───────────────────────── Object ─────────────────────────

fn install_object(rt: &mut Rt, op: Oid) {
    let (c, _) = ctor(rt, "Object", |rt, _, a, _| { match arg(a, 0) { v @ Value::Obj(_) => Ok(v), Value::Undef | Value::Null => Ok(Value::Obj(rt.new_object()?)), v => Ok(Value::Obj(rt.to_object(&v)?)) } }, 1, Some(op));
    rt.method(c, "keys", |rt, _, a, _| { let o = rt.to_object(&arg(a, 0))?; let k = rt.keys(o, true); rt.new_array(k.into_iter().map(Value::Str).collect()) }, 1);
    rt.method(c, "values", |rt, _, a, _| { let v = arg(a, 0); let o = rt.to_object(&v)?; let mut out = Vec::new(); for k in rt.keys(o, true) { out.push(rt.get(&Value::Obj(o), &k)?); } rt.new_array(out) }, 1);
    rt.method(c, "entries", |rt, _, a, _| { let o = rt.to_object(&arg(a, 0))?; let mut out = Vec::new(); for k in rt.keys(o, true) { let v = rt.get(&Value::Obj(o), &k)?; out.push(rt.new_array(vec![Value::Str(k), v])?); } rt.new_array(out) }, 1);
    rt.method(c, "fromEntries", |rt, _, a, _| { let o = rt.new_object()?; for e in rt.iterate(&arg(a, 0))? { let k = rt.get(&e, "0")?; let k = rt.key_of(&k)?; let v = rt.get(&e, "1")?; rt.define(o, &k, v, true); } Ok(Value::Obj(o)) }, 1);
    rt.method(c, "assign", |rt, _, a, _| {
        let t = arg(a, 0);
        let to = rt.to_object(&t)?;
        for src in a.iter().skip(1) { if let Value::Obj(so) = src { for k in rt.keys(*so, true) { let v = rt.get(src, &k)?; rt.put(&Value::Obj(to), &k, v)?; } } }
        Ok(Value::Obj(to))
    }, 2);
    rt.method(c, "create", |rt, _, a, _| {
        let proto = match arg(a, 0) { Value::Obj(p) => Some(p), Value::Null => None, _ => return rt.type_err("Object.create precisa de um objeto ou null") };
        let o = rt.new_obj_proto(proto, Kind::Plain, "Object")?;
        if let Value::Obj(props) = arg(a, 1) { define_props(rt, o, props)?; }
        Ok(Value::Obj(o))
    }, 2);
    rt.method(c, "getPrototypeOf", |rt, _, a, _| { let o = rt.to_object(&arg(a, 0))?; Ok(rt.proto_of(o)?.map(Value::Obj).unwrap_or(Value::Null)) }, 1);
    rt.method(c, "setPrototypeOf", |rt, _, a, _| {
        let p = match arg(a, 1) { Value::Obj(p) => Some(p), Value::Null => None, _ => return rt.type_err("o protótipo precisa ser objeto ou null") };
        if let Value::Obj(o) = arg(a, 0) { if !rt.set_proto(o, p)? { return rt.type_err("não dá para trocar o protótipo deste objeto"); } }
        Ok(arg(a, 0))
    }, 2);
    rt.method(c, "defineProperty", |rt, _, a, _| {
        let Value::Obj(o) = arg(a, 0) else { return rt.type_err("Object.defineProperty precisa de um objeto") };
        if !define_own(rt, o, &arg(a, 1), &arg(a, 2))? { return rt.type_err("não dá para definir a propriedade"); }
        Ok(arg(a, 0))
    }, 3);
    rt.method(c, "defineProperties", |rt, _, a, _| { let Value::Obj(o) = arg(a, 0) else { return rt.type_err("precisa de um objeto") }; if let Value::Obj(p) = arg(a, 1) { define_props(rt, o, p)?; } Ok(arg(a, 0)) }, 2);
    rt.method(c, "getOwnPropertyNames", |rt, _, a, _| { let o = rt.to_object(&arg(a, 0))?; let k = rt.keys(o, false); rt.new_array(k.into_iter().map(Value::Str).collect()) }, 1);
    rt.method(c, "getOwnPropertyDescriptors", |rt, _, a, _| {
        let o = rt.to_object(&arg(a, 0))?;
        let gopd = rt.get(&Value::Obj(rt.global_get_obj("Object").unwrap()), "getOwnPropertyDescriptor")?;
        let out = rt.new_object()?;
        let mut keys: Vec<Value> = rt.keys(o, false).iter().map(|k| Rt::key_value(k)).collect();
        keys.extend(own_symbols(rt, o));
        for k in keys { let d = rt.call(&gopd, Value::Undef, &[Value::Obj(o), k.clone()])?; let ks = rt.key_of(&k)?; rt.define(out, &ks, d, true); }
        Ok(Value::Obj(out))
    }, 1);
    rt.method(c, "getOwnPropertySymbols", |rt, _, a, _| { let o = rt.to_object(&arg(a, 0))?; let v = own_symbols(rt, o); rt.new_array(v) }, 1);
    rt.method(c, "getOwnPropertyDescriptor", |rt, _, a, _| {
        let o = rt.to_object(&arg(a, 0))?;
        if let Kind::Proxy(t, h) = rt.obj(o).kind.clone() {
            if let Some(f) = rt.trap(&h, "getOwnPropertyDescriptor")? { return rt.call(&f, h, &[t, arg(a, 1)]); }
            let gopd = rt.get(&Value::Obj(rt.global_get_obj("Object").unwrap()), "getOwnPropertyDescriptor")?;
            return rt.call(&gopd, Value::Undef, &[t, arg(a, 1)]);
        }
        let k = rt.key_of(&arg(a, 1))?;
        let Some(slot) = rt.obj(o).props.get(&k).cloned() else {
            if rt.has_property(o, &k) && rt.obj(o).props.get(&k).is_none() { let v = rt.get(&Value::Obj(o), &k)?; let d = rt.new_object()?; rt.define(d, "value", v, true); rt.define(d, "writable", Value::Bool(true), true); rt.define(d, "enumerable", Value::Bool(true), true); rt.define(d, "configurable", Value::Bool(true), true); return Ok(Value::Obj(d)); }
            return Ok(Value::Undef);
        };
        let d = rt.new_object()?;
        match slot.val { PVal::Data(v) => { rt.define(d, "value", v, true); rt.define(d, "writable", Value::Bool(slot.writable), true); } PVal::Acc(g, s) => { rt.define(d, "get", g.map(Value::Obj).unwrap_or(Value::Undef), true); rt.define(d, "set", s.map(Value::Obj).unwrap_or(Value::Undef), true); } }
        rt.define(d, "enumerable", Value::Bool(slot.enumerable), true);
        rt.define(d, "configurable", Value::Bool(slot.configurable), true);
        Ok(Value::Obj(d))
    }, 2);
    rt.method(c, "freeze", |rt, _, a, _| { if let Value::Obj(o) = arg(a, 0) { let ob = rt.obj_mut(o); ob.extensible = false; for s in &mut ob.props.slots { s.writable = false; s.configurable = false; } } Ok(arg(a, 0)) }, 1);
    rt.method(c, "seal", |rt, _, a, _| { if let Value::Obj(o) = arg(a, 0) { rt.obj_mut(o).extensible = false; } Ok(arg(a, 0)) }, 1);
    rt.method(c, "preventExtensions", |rt, _, a, _| { if let Value::Obj(o) = arg(a, 0) { if !rt.prevent_extensions(o)? { return rt.type_err("o Proxy recusou preventExtensions"); } } Ok(arg(a, 0)) }, 1);
    rt.method(c, "isFrozen", |rt, _, a, _| Ok(Value::Bool(match arg(a, 0) { Value::Obj(o) => !rt.obj(o).extensible && rt.obj(o).props.slots.iter().all(|s| !s.writable), _ => true })), 1);
    rt.method(c, "isExtensible", |rt, _, a, _| Ok(Value::Bool(match arg(a, 0) { Value::Obj(o) => rt.is_extensible(o)?, _ => false })), 1);
    rt.method(c, "is", |_, _, a, _| { let (x, y) = (arg(a, 0), arg(a, 1)); Ok(Value::Bool(match (&x, &y) { (Value::Num(p), Value::Num(q)) => (p.is_nan() && q.is_nan()) || (p == q && p.is_sign_negative() == q.is_sign_negative()), _ => x == y })) }, 2);

    rt.method(op, "hasOwnProperty", |rt, this, a, _| { let o = rt.to_object(&this)?; let k = rt.key_of(&arg(a, 0))?;
        // Proxy sem armadilha própria: pergunta ao alvo (Vue: `hasOwn(data, chave)` com `data` reativo)
        if let Kind::Proxy(t, _) = rt.obj(o).kind.clone() { let hop = rt.get(&Value::Obj(rt.protos.object.unwrap()), "hasOwnProperty")?; return rt.call(&hop, t, &[arg(a, 0)]); } Ok(Value::Bool(rt.obj(o).props.get(&k).is_some() || match &rt.obj(o).kind { Kind::Array(v) => k.as_ref() == "length" || array_index(&k).is_some_and(|i| i < v.len() && !v[i].is_hole()), Kind::Node(_) => rt.has_property(o, &k), _ => false })) }, 1);
    rt.method(op, "isPrototypeOf", |rt, this, a, _| { let Value::Obj(mut o) = arg(a, 0) else { return Ok(Value::Bool(false)) }; let Value::Obj(p) = this else { return Ok(Value::Bool(false)) }; while let Some(q) = rt.obj(o).proto { if q == p { return Ok(Value::Bool(true)); } o = q; } Ok(Value::Bool(false)) }, 1);
    rt.method(op, "propertyIsEnumerable", |rt, this, a, _| { let o = rt.to_object(&this)?; let k = rt.key_of(&arg(a, 0))?; Ok(Value::Bool(rt.obj(o).props.get(&k).is_some_and(|s| s.enumerable) || matches!(&rt.obj(o).kind, Kind::Array(v) if array_index(&k).is_some_and(|i| i < v.len() && !v[i].is_hole())))) }, 1);
    rt.method(op, "toString", |rt, this, _, _| {
        if let Value::Obj(_) = &this { if let Some(t) = sym::tag_of(rt, &this)? { return Ok(Value::str(&format!("[object {t}]"))); } }
        Ok(Value::Str(Rc::from(match &this { Value::Undef => "[object Undefined]".into(), Value::Null => "[object Null]".into(), Value::Obj(o) => {
            let cls = match &rt.obj(*o).kind { Kind::Array(_) => "Array", Kind::Closure(..) | Kind::Native(..) | Kind::Bound(..) => "Function", Kind::Error => "Error", Kind::Date(_) => "Date", Kind::RegExp(_) => "RegExp", Kind::Args => "Arguments", _ => rt.obj(*o).class };
            format!("[object {}]", cls)
        } Value::Str(_) => "[object String]".into(), Value::Num(_) => "[object Number]".into(), Value::Bool(_) => "[object Boolean]".into(), Value::Sym(_) => "[object Symbol]".into(), Value::Big(_) => "[object BigInt]".into() }.as_str())))
    }, 0);
    rt.method(op, "toLocaleString", |rt, this, _, _| { let f = rt.get(&this, "toString")?; rt.call(&f, this, &[]) }, 0);
    rt.method(op, "valueOf", |_, this, _, _| Ok(this), 0);
    rt.accessor(op, "__proto__", |rt, this, _, _| { let o = rt.to_object(&this)?; Ok(rt.obj(o).proto.map(Value::Obj).unwrap_or(Value::Null)) }, |rt, this, a, _| { if let Value::Obj(o) = this { match arg(a, 0) { Value::Obj(p) => rt.obj_mut(o).proto = Some(p), Value::Null => rt.obj_mut(o).proto = None, _ => {} } } Ok(Value::Undef) });
}

/// C29: `[[DefineOwnProperty]]`: armadilha `defineProperty` de um Proxy, ou a definição normal. Devolve se conseguiu.
fn define_own(rt: &mut Rt, o: Oid, key: &Value, d: &Value) -> Res<bool> {
    if let Kind::Proxy(t, h) = rt.obj(o).kind.clone() {
        let k = rt.key_of(key)?;
        return match rt.trap(&h, "defineProperty")? {
            Some(f) => Ok(rt.call(&f, h, &[t, Rt::key_value(&k), d.clone()])?.truthy()),
            None => match t { Value::Obj(to) => define_own(rt, to, key, d), _ => Ok(false) },
        };
    }
    if !matches!(d, Value::Obj(_)) { return rt.type_err("o descritor de propriedade precisa ser um objeto"); }
    let k = rt.key_of(key)?;
    // propriedade nova num objeto não extensível, ou não configurável: falha
    let existing = rt.obj(o).props.get(&k).map(|s| s.configurable);
    if existing.is_none() && !rt.obj(o).extensible { return Ok(false); }
    if existing == Some(false) {
        let conf = rt.get(d, "configurable")?;
        if conf.truthy() { return Ok(false); }
    }
    define_prop(rt, o, k, d)?;
    Ok(true)
}

fn define_prop(rt: &mut Rt, o: Oid, k: Rc<str>, d: &Value) -> Res<()> {
    let get = rt.get(d, "get")?;
    let set = rt.get(d, "set")?;
    let en = rt.get(d, "enumerable")?.truthy();
    if rt.is_callable(&get) || rt.is_callable(&set) {
        rt.obj_mut(o).props.set(k.clone(), PVal::Acc(get.as_obj(), set.as_obj()), en);
    } else {
        let has_value = match d { Value::Obj(dd) => rt.has_property(*dd, "value"), _ => false };
        let v = rt.get(d, "value")?;
        if let Kind::Array(a) = &mut rt.obj_mut(o).kind { if let Some(i) = array_index(&k) { if i < a.len() { a[i] = v; return Ok(()); } } }
        if has_value || rt.obj(o).props.get(&k).is_none() { rt.obj_mut(o).props.set(k.clone(), PVal::Data(v), en); }
        let w = rt.get(d, "writable")?.truthy();
        let ob = rt.obj_mut(o);
        if let Some(i) = ob.props.find(&k) { ob.props.slots[i].writable = w; }
    }
    let c = rt.get(d, "configurable")?.truthy();
    let ob = rt.obj_mut(o);
    if let Some(i) = ob.props.find(&k) { ob.props.slots[i].enumerable = en; ob.props.slots[i].configurable = c; }
    Ok(())
}
fn define_props(rt: &mut Rt, o: Oid, props: Oid) -> Res<()> {
    for k in rt.keys(props, true) { let d = rt.get(&Value::Obj(props), &k)?; define_prop(rt, o, k, &d)?; }
    Ok(())
}

// ───────────────────────── Function ─────────────────────────

fn install_function(rt: &mut Rt, fp: Oid) {
    let (c, _) = ctor(rt, "Function", |rt, _, a, _| {
        // new Function("a", "b", "return a + b")
        let mut params = Vec::new();
        for v in a.iter().take(a.len().saturating_sub(1)) { params.push(rt.to_str(v)?.to_string()); }
        let body = match a.last() { Some(v) => rt.to_str(v)?.to_string(), None => String::new() };
        let src = format!("(function anonymous({}\n) {{\n{}\n}})", params.join(","), body);
        let prog = crate::parser::parse(&src).map_err(|e| { let m = format!("erro de sintaxe em new Function: {}", e.msg); Ctl::Throw(Value::str(&m)) })?;
        let sc = rt.gscope.clone();
        match prog.first() { Some(crate::ast::Stmt::Expr(e)) => rt.eval(e, &sc), _ => Ok(Value::Undef) }
    }, 1, Some(fp));
    let _ = c;
    // AsyncFunction: `Object.getPrototypeOf(async function () {}).constructor` (o Alpine monta expressões assim)
    let afp = rt.alloc(Obj { proto: Some(fp), props: Props::default(), kind: Kind::Plain, extensible: true, class: "AsyncFunction" });
    rt.protos.async_function = Some(afp);
    let ac = rt.native("AsyncFunction", |rt, _, a, _| {
        let mut params = Vec::new();
        for v in a.iter().take(a.len().saturating_sub(1)) { params.push(rt.to_str(v)?.to_string()); }
        let body = match a.last() { Some(v) => rt.to_str(v)?.to_string(), None => String::new() };
        let src = format!("(async function anonymous({}\n) {{\n{}\n}})", params.join(","), body);
        let prog = crate::parser::parse(&src).map_err(|e| { let m = format!("erro de sintaxe em new AsyncFunction: {}", e.msg); Ctl::Throw(Value::str(&m)) })?;
        let sc = rt.gscope.clone();
        match prog.first() { Some(crate::ast::Stmt::Expr(e)) => rt.eval(e, &sc), _ => Ok(Value::Undef) }
    }, 1);
    rt.define(ac, "prototype", Value::Obj(afp), false);
    rt.define(afp, "constructor", Value::Obj(ac), false);
    rt.define(fp, "name", Value::str(""), false);
    rt.method(fp, "call", |rt, this, a, _| rt.call(&this, arg(a, 0), a.get(1..).unwrap_or(&[])), 1);
    rt.method(fp, "apply", |rt, this, a, _| { let args = match arg(a, 1) { Value::Undef | Value::Null => Vec::new(), v => rt.iterate(&v)? }; rt.call(&this, arg(a, 0), &args) }, 2);
    rt.method(fp, "bind", |rt, this, a, _| {
        if !rt.is_callable(&this) { return rt.type_err("bind em algo que não é função"); }
        let p = rt.protos.function;
        let o = rt.new_obj_proto(p, Kind::Bound(this.clone(), arg(a, 0), a.get(1..).unwrap_or(&[]).to_vec()), "Function")?;
        let n = rt.get(&this, "name")?;
        let n = rt.to_string_lossy(&n);
        rt.define(o, "name", Value::str(&format!("bound {n}")), false);
        Ok(Value::Obj(o))
    }, 1);
    rt.method(fp, "toString", |rt, this, _, _| { let n = rt.get(&this, "name")?; let n = rt.to_string_lossy(&n); ok_str(&format!("function {n}() {{ [código] }}")) }, 0);
}

// ───────────────────────── Array ─────────────────────────

/// C31: os itens como estão (buracos incluídos): para os métodos que pulam buracos e para os que os preservam.
fn this_vec_raw(rt: &mut Rt, this: &Value) -> Res<Vec<Value>> {
    if let Value::Obj(o) = this { if let Kind::Array(a) = &rt.obj(*o).kind { return Ok(a.clone()); } }
    // objeto "parecido com array": índice que não existe é buraco
    if let Value::Obj(o) = this {
        if matches!(rt.obj(*o).kind, Kind::Plain | Kind::Args) {
            let n = rt.get(this, "length")?; let n = to_integer(rt.to_number(&n)?).max(0.0) as usize;
            let mut v = Vec::with_capacity(n.min(1 << 20));
            for i in 0..n.min(50_000_000) { let k = format!("{i}"); v.push(if rt.has_property(*o, &k) { rt.get(this, &k)? } else { Value::hole() }); }
            return Ok(v);
        }
    }
    this_vec(rt, this)
}
fn this_vec(rt: &mut Rt, this: &Value) -> Res<Vec<Value>> {
    match this {
        Value::Obj(o) => match &rt.obj(*o).kind { Kind::Array(a) => Ok(a.iter().map(|x| x.clone().unhole()).collect()), Kind::Typed(tv) => Ok((0..tv.len).filter_map(|i| tv.get(i)).collect()), _ => { let n = rt.get(this, "length")?; let n = to_integer(rt.to_number(&n)?).max(0.0) as usize; let mut v = Vec::with_capacity(n.min(1 << 20)); for i in 0..n.min(10_000_000) { v.push(rt.get(this, &format!("{i}"))?); } Ok(v) } },
        Value::Str(s) => Ok(s.chars().map(|c| Value::Str(Rc::from(c.to_string().as_str()))).collect()),
        _ => rt.type_err("método de array chamado em algo que não é array"),
    }
}
fn with_vec<T>(rt: &mut Rt, this: &Value, f: impl FnOnce(&mut Vec<Value>) -> T) -> Res<T> {
    if let Value::Obj(o) = this { if let Kind::Array(a) = &mut rt.obj_mut(*o).kind { return Ok(f(a)); } }
    // C31: array tipado: lê, muda e grava de volta (convertendo; o tamanho não muda)
    if let Some(tv) = typed::view_of(rt, this) {
        let mut v: Vec<Value> = (0..tv.len).filter_map(|i| tv.get(i)).collect();
        let r = f(&mut v);
        for (i, x) in v.iter().enumerate().take(tv.len) { rt.typed_store(&tv, Some(i), x)?; }
        return Ok(r);
    }
    // genérico (objetos "parecidos com array", como um objeto jQuery): lê por índice, muda e grava de volta
    let Value::Obj(o) = this else { return rt.type_err("método de array chamado em algo que não é array") };
    let o = *o;
    let mut v = this_vec(rt, this)?;
    let old = v.len();
    let r = f(&mut v);
    for (i, x) in v.iter().enumerate() { rt.put(this, &format!("{i}"), x.clone())?; }
    for i in v.len()..old { rt.obj_mut(o).props.remove(&format!("{i}")); }
    rt.put(this, "length", Value::Num(v.len() as f64))?;
    Ok(r)
}
fn rel_index(v: f64, len: usize) -> usize {
    let v = to_integer(v);
    if v < 0.0 { (len as f64 + v).max(0.0) as usize } else { (v as usize).min(len) }
}
fn callback(rt: &mut Rt, a: &[Value]) -> Res<(Value, Value)> {
    let f = arg(a, 0);
    if !rt.is_callable(&f) { let n = rt.to_string_lossy(&f); return rt.type_err(&format!("{n} não é uma função")); }
    Ok((f, arg(a, 1)))
}

fn sort_values(rt: &mut Rt, v: &mut Vec<Value>, cmp: &Value) -> Res<()> {
    // ordenação estável por intercalação (o comparador pode lançar exceção)
    let n = v.len();
    if n < 2 { return Ok(()); }
    let mut buf = v.clone();
    let mut width = 1;
    while width < n {
        let mut i = 0;
        while i < n {
            let (mid, hi) = ((i + width).min(n), (i + 2 * width).min(n));
            let (mut l, mut r, mut k) = (i, mid, i);
            while l < mid && r < hi {
                let take_right = sort_less(rt, &v[r], &v[l], cmp)?;
                if take_right { buf[k] = v[r].clone(); r += 1; } else { buf[k] = v[l].clone(); l += 1; }
                k += 1;
            }
            while l < mid { buf[k] = v[l].clone(); l += 1; k += 1; }
            while r < hi { buf[k] = v[r].clone(); r += 1; k += 1; }
            i += 2 * width;
        }
        core::mem::swap(v, &mut buf);
        width *= 2;
    }
    Ok(())
}
fn sort_less(rt: &mut Rt, a: &Value, b: &Value, cmp: &Value) -> Res<bool> {
    if matches!(a, Value::Undef) { return Ok(false); }
    if matches!(b, Value::Undef) { return Ok(true); }
    if rt.is_callable(cmp) { let r = rt.call(cmp, Value::Undef, &[a.clone(), b.clone()])?; return Ok(rt.to_number(&r)? < 0.0); }
    let (x, y) = (rt.to_str(a)?, rt.to_str(b)?);
    Ok(x.encode_utf16().cmp(y.encode_utf16()).is_lt())
}

fn install_array(rt: &mut Rt) {
    let op = rt.protos.object;
    let ap = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Array(Vec::new()), extensible: true, class: "Array" });
    rt.protos.array = Some(ap);
    let (c, _) = ctor(rt, "Array", |rt, _, a, _| {
        if a.len() == 1 { if let Value::Num(n) = a[0] { if n < 0.0 || n.fract() != 0.0 || n > 1e8 { return rt.range_err("tamanho de array inválido"); } return rt.new_array(vec![Value::hole(); n as usize]); } }
        rt.new_array(a.to_vec())
    }, 1, Some(ap));
    rt.method(c, "isArray", |rt, _, a, _| Ok(Value::Bool(rt.is_array(&arg(a, 0)))), 1);
    rt.method(c, "of", |rt, _, a, _| rt.new_array(a.to_vec()), 0);
    rt.method(c, "from", |rt, _, a, _| {
        let src = arg(a, 0);
        let items = if src.is_nullish() { return rt.type_err("Array.from(null)") } else if let Value::Obj(_) | Value::Str(_) = src {
            match rt.iterate(&src) { Ok(v) => v, Err(_) => this_vec(rt, &src)? }
        } else { Vec::new() };
        let f = arg(a, 1);
        if rt.is_callable(&f) { let mut out = Vec::with_capacity(items.len()); for (i, x) in items.into_iter().enumerate() { out.push(rt.call(&f, arg(a, 2), &[x, Value::Num(i as f64)])?); } return rt.new_array(out); }
        rt.new_array(items)
    }, 1);
    let it = rt.sym_iterator.clone();
    let values = rt.native("values", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 0), "Array Iterator")?)) }, 0);
    rt.define(ap, "values", Value::Obj(values), false);
    if let Value::Sym(k) = &it { rt.obj_mut(ap).props.set(k.clone(), PVal::Data(Value::Obj(values)), false); }
    rt.method(ap, "keys", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 1), "Array Iterator")?)) }, 0);
    rt.method(ap, "entries", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 2), "Array Iterator")?)) }, 0);
    rt.method(ap, "push", |rt, this, a, _| { let n = with_vec(rt, &this, |v| { v.extend_from_slice(a); v.len() })?; Ok(Value::Num(n as f64)) }, 1);
    rt.method(ap, "pop", |rt, this, _, _| with_vec(rt, &this, |v| v.pop().unwrap_or(Value::Undef)), 0);
    rt.method(ap, "shift", |rt, this, _, _| with_vec(rt, &this, |v| if v.is_empty() { Value::Undef } else { v.remove(0) }), 0);
    rt.method(ap, "unshift", |rt, this, a, _| { let n = with_vec(rt, &this, |v| { for (i, x) in a.iter().enumerate() { v.insert(i, x.clone()); } v.len() })?; Ok(Value::Num(n as f64)) }, 1);
    rt.method(ap, "slice", |rt, this, a, _| {
        let v = this_vec_raw(rt, &this)?;
        let st = if a.is_empty() { 0 } else { rel_index(num(rt, a, 0)?, v.len()) };
        let en = if matches!(arg(a, 1), Value::Undef) { v.len() } else { rel_index(num(rt, a, 1)?, v.len()) };
        rt.new_array(if st < en { v[st..en].to_vec() } else { Vec::new() })
    }, 2);
    rt.method(ap, "splice", |rt, this, a, _| {
        let len = this_vec(rt, &this)?.len();
        let st = rel_index(num(rt, a, 0)?, len);
        let del = if a.len() < 2 { len - st } else { (to_integer(num(rt, a, 1)?).max(0.0) as usize).min(len - st) };
        let ins: Vec<Value> = a.get(2..).map(|x| x.to_vec()).unwrap_or_default();
        let removed = with_vec(rt, &this, |v| v.splice(st..st + del, ins).collect::<Vec<_>>())?;
        rt.new_array(removed)
    }, 2);
    rt.method(ap, "concat", |rt, this, a, _| {
        let mut v = if sym::spreadable(rt, &this)? { this_vec_raw(rt, &this)? } else { let o = rt.to_object(&this)?; vec![Value::Obj(o)] };
        for x in a { if sym::spreadable(rt, x)? { v.extend(this_vec_raw(rt, x)?); } else { v.push(x.clone()); } }
        rt.new_array(v)
    }, 1);
    rt.method(ap, "join", |rt, this, a, _| {
        let v = this_vec(rt, &this)?;
        let sep = match arg(a, 0) { Value::Undef => Rc::from(","), x => rt.to_str(&x)? };
        let mut out = String::new();
        for (i, x) in v.iter().enumerate() { if i > 0 { out.push_str(&sep); } if !x.is_nullish() { out.push_str(&rt.to_str(x)?); } if out.len() > 64 << 20 { return Err(Ctl::Abort("texto grande demais".into())); } }
        Ok(Value::Str(Rc::from(out.as_str())))
    }, 1);
    rt.method(ap, "toString", |rt, this, _, _| { let j = rt.get(&this, "join")?; rt.call(&j, this, &[]) }, 0);
    rt.method(ap, "reverse", |rt, this, _, _| { with_vec(rt, &this, |v| v.reverse())?; Ok(this) }, 0);
    rt.method(ap, "indexOf", |rt, this, a, _| { let v = this_vec_raw(rt, &this)?; let from = if a.len() > 1 { rel_index(num(rt, a, 1)?, v.len()) } else { 0 }; let t = arg(a, 0); Ok(Value::Num(v.iter().skip(from).position(|x| *x == t).map_or(-1.0, |i| (i + from) as f64))) }, 1);
    rt.method(ap, "lastIndexOf", |rt, this, a, _| { let v = this_vec_raw(rt, &this)?; let t = arg(a, 0); Ok(Value::Num(v.iter().rposition(|x| *x == t).map_or(-1.0, |i| i as f64))) }, 1);
    rt.method(ap, "includes", |rt, this, a, _| { let v = this_vec(rt, &this)?; let t = arg(a, 0); Ok(Value::Bool(v.iter().any(|x| *x == t || matches!((x, &t), (Value::Num(p), Value::Num(q)) if p.is_nan() && q.is_nan())))) }, 1);
    rt.method(ap, "forEach", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec_raw(rt, &this)?; for (i, x) in v.into_iter().enumerate() { if x.is_hole() { continue; } rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?; } Ok(Value::Undef) }, 1);
    rt.method(ap, "map", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec_raw(rt, &this)?; let mut out = Vec::with_capacity(v.len()); for (i, x) in v.into_iter().enumerate() { if x.is_hole() { out.push(x); continue; } out.push(rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?); } rt.new_array(out) }, 1);
    rt.method(ap, "filter", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec_raw(rt, &this)?; let mut out = Vec::new(); for (i, x) in v.into_iter().enumerate() { if x.is_hole() { continue; } if rt.call(&f, t.clone(), &[x.clone(), Value::Num(i as f64), this.clone()])?.truthy() { out.push(x); } } rt.new_array(out) }, 1);
    rt.method(ap, "find", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec(rt, &this)?; for (i, x) in v.into_iter().enumerate() { if rt.call(&f, t.clone(), &[x.clone(), Value::Num(i as f64), this.clone()])?.truthy() { return Ok(x); } } Ok(Value::Undef) }, 1);
    rt.method(ap, "findLast", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec(rt, &this)?; for (i, x) in v.into_iter().enumerate().rev() { if rt.call(&f, t.clone(), &[x.clone(), Value::Num(i as f64), this.clone()])?.truthy() { return Ok(x); } } Ok(Value::Undef) }, 1);
    rt.method(ap, "findIndex", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec(rt, &this)?; for (i, x) in v.into_iter().enumerate() { if rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?.truthy() { return Ok(Value::Num(i as f64)); } } Ok(Value::Num(-1.0)) }, 1);
    rt.method(ap, "findLastIndex", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec(rt, &this)?; for (i, x) in v.into_iter().enumerate().rev() { if rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?.truthy() { return Ok(Value::Num(i as f64)); } } Ok(Value::Num(-1.0)) }, 1);
    rt.method(ap, "some", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec_raw(rt, &this)?; for (i, x) in v.into_iter().enumerate() { if x.is_hole() { continue; } if rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?.truthy() { return Ok(Value::Bool(true)); } } Ok(Value::Bool(false)) }, 1);
    rt.method(ap, "every", |rt, this, a, _| { let (f, t) = callback(rt, a)?; let v = this_vec_raw(rt, &this)?; for (i, x) in v.into_iter().enumerate() { if x.is_hole() { continue; } if !rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?.truthy() { return Ok(Value::Bool(false)); } } Ok(Value::Bool(true)) }, 1);
    rt.method(ap, "reduce", |rt, this, a, _| {
        let f = arg(a, 0);
        if !rt.is_callable(&f) { return rt.type_err("reduce precisa de uma função"); }
        let v = this_vec_raw(rt, &this)?;
        let mut it = v.into_iter().enumerate().filter(|(_, x)| !x.is_hole());
        let mut acc = if a.len() > 1 { arg(a, 1) } else { match it.next() { Some((_, x)) => x, None => return rt.type_err("reduce de array vazio sem valor inicial") } };
        for (i, x) in it { acc = rt.call(&f, Value::Undef, &[acc, x, Value::Num(i as f64), this.clone()])?; }
        Ok(acc)
    }, 1);
    rt.method(ap, "reduceRight", |rt, this, a, _| {
        let f = arg(a, 0);
        let v = this_vec_raw(rt, &this)?;
        let mut it = v.into_iter().enumerate().rev().filter(|(_, x)| !x.is_hole());
        let mut acc = if a.len() > 1 { arg(a, 1) } else { match it.next() { Some((_, x)) => x, None => return rt.type_err("reduceRight de array vazio") } };
        for (i, x) in it { acc = rt.call(&f, Value::Undef, &[acc, x, Value::Num(i as f64), this.clone()])?; }
        Ok(acc)
    }, 1);
    rt.method(ap, "sort", |rt, this, a, _| { let mut v = this_vec(rt, &this)?; sort_values(rt, &mut v, &arg(a, 0))?; with_vec(rt, &this, |x| *x = v)?; Ok(this) }, 1);
    rt.method(ap, "toSorted", |rt, this, a, _| { let mut v = this_vec(rt, &this)?; sort_values(rt, &mut v, &arg(a, 0))?; rt.new_array(v) }, 1);
    rt.method(ap, "toReversed", |rt, this, _, _| { let mut v = this_vec(rt, &this)?; v.reverse(); rt.new_array(v) }, 0);
    rt.method(ap, "fill", |rt, this, a, _| {
        let len = this_vec(rt, &this)?.len();
        let st = if a.len() > 1 { rel_index(num(rt, a, 1)?, len) } else { 0 };
        let en = if a.len() > 2 { rel_index(num(rt, a, 2)?, len) } else { len };
        let x = arg(a, 0);
        with_vec(rt, &this, |v| for e in v.iter_mut().take(en).skip(st) { *e = x.clone(); })?;
        Ok(this)
    }, 1);
    rt.method(ap, "flat", |rt, this, a, _| {
        fn fl(rt: &mut Rt, v: Vec<Value>, d: f64, out: &mut Vec<Value>) -> Res<()> { for x in v { if x.is_hole() { continue; } if d >= 1.0 && rt.is_array(&x) { let inner = this_vec_raw(rt, &x)?; fl(rt, inner, d - 1.0, out)?; } else { out.push(x); } } Ok(()) }
        let d = if matches!(arg(a, 0), Value::Undef) { 1.0 } else { num(rt, a, 0)? };
        let v = this_vec_raw(rt, &this)?;
        let mut out = Vec::new();
        fl(rt, v, d, &mut out)?;
        rt.new_array(out)
    }, 0);
    rt.method(ap, "flatMap", |rt, this, a, _| {
        let (f, t) = callback(rt, a)?;
        let v = this_vec_raw(rt, &this)?;
        let mut out = Vec::new();
        for (i, x) in v.into_iter().enumerate() { if x.is_hole() { continue; } let r = rt.call(&f, t.clone(), &[x, Value::Num(i as f64), this.clone()])?; if rt.is_array(&r) { out.extend(this_vec(rt, &r)?); } else { out.push(r); } }
        rt.new_array(out)
    }, 1);
    rt.method(ap, "at", |rt, this, a, _| { let v = this_vec(rt, &this)?; let i = to_integer(num(rt, a, 0)?); let i = if i < 0.0 { v.len() as f64 + i } else { i }; Ok(if i >= 0.0 { v.get(i as usize).cloned().unwrap_or(Value::Undef) } else { Value::Undef }) }, 1);

    // iteradores nativos (arrays, strings, Map, Set)
    let ip = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Iterator" });
    rt.protos.iterator = Some(ip);
    rt.method(ip, "next", |rt, this, _, _| {
        let Value::Obj(o) = this else { return rt.type_err("next fora de um iterador") };
        let Kind::Iter(target, pos, kind) = rt.obj(o).kind.clone() else { return rt.type_err("next fora de um iterador") };
        // C31: array e array tipado: só o item da vez (antes copiava o array inteiro a cada passo)
        if let Value::Obj(t) = &target {
            let item = match &rt.obj(*t).kind { Kind::Array(a) => Some((a.len(), a.get(pos).cloned().map(Value::unhole))), Kind::Typed(tv) => Some((if tv.alive() { tv.len } else { 0 }, tv.get(pos))), _ => None };
            if let Some((len, x)) = item {
                let res = rt.new_object()?;
                if pos >= len { rt.define(res, "value", Value::Undef, true); rt.define(res, "done", Value::Bool(true), true); return Ok(Value::Obj(res)); }
                let x = x.unwrap_or(Value::Undef);
                let v = match kind { 1 => Value::Num(pos as f64), 2 => rt.new_array(vec![Value::Num(pos as f64), x])?, _ => x };
                if let Kind::Iter(_, p, _) = &mut rt.obj_mut(o).kind { *p += 1; }
                rt.define(res, "value", v, true);
                rt.define(res, "done", Value::Bool(false), true);
                return Ok(Value::Obj(res));
            }
        }
        let items: Vec<Value> = match &target { Value::Obj(t) => match &rt.obj(*t).kind { Kind::Map(m) => m.iter().map(|(k, v)| if kind == 1 { k.clone() } else if kind == 0 { v.clone() } else { Value::Undef }).collect(), Kind::Set(s) => s.clone(), _ => this_vec(rt, &target)? }, _ => this_vec(rt, &target)? };
        let res = rt.new_object()?;
        if pos >= items.len() { rt.define(res, "value", Value::Undef, true); rt.define(res, "done", Value::Bool(true), true); return Ok(Value::Obj(res)); }
        let is_map = matches!(&target, Value::Obj(t) if matches!(rt.obj(*t).kind, Kind::Map(_)));
        let v = match kind {
            1 if !is_map => Value::Num(pos as f64),
            2 => { let k = if is_map { match &target { Value::Obj(t) => if let Kind::Map(m) = &rt.obj(*t).kind { m[pos].0.clone() } else { Value::Undef }, _ => Value::Undef } } else { Value::Num(pos as f64) }; let val = if is_map { match &target { Value::Obj(t) => if let Kind::Map(m) = &rt.obj(*t).kind { m[pos].1.clone() } else { Value::Undef }, _ => Value::Undef } } else { items[pos].clone() }; rt.new_array(vec![k, val])? }
            _ => items[pos].clone(),
        };
        if let Kind::Iter(_, p, _) = &mut rt.obj_mut(o).kind { *p += 1; }
        rt.define(res, "value", v, true);
        rt.define(res, "done", Value::Bool(false), true);
        Ok(Value::Obj(res))
    }, 0);
    let self_it = rt.native("[Symbol.iterator]", |_, this, _, _| Ok(this), 0);
    if let Value::Sym(k) = &it { rt.obj_mut(ip).props.set(k.clone(), PVal::Data(Value::Obj(self_it)), false); }
}

// ───────────────────────── String ─────────────────────────

fn this_str(rt: &mut Rt, this: &Value) -> Res<Rc<str>> {
    match this { Value::Str(s) => Ok(s.clone()), Value::Obj(o) => if let Kind::Prim(Value::Str(s)) = &rt.obj(*o).kind { Ok(s.clone()) } else { rt.to_str(this) }, Value::Undef | Value::Null => rt.type_err("método de string em null/undefined"), v => rt.to_str(v) }
}
fn chars_of(s: &str) -> Vec<char> { s.chars().collect() }
fn sub(cs: &[char], a: usize, b: usize) -> Value { Value::Str(Rc::from(cs[a.min(cs.len())..b.min(cs.len()).max(a.min(cs.len()))].iter().collect::<String>().as_str())) }

/// `replace`/`replaceAll` com texto de substituição (`$&`, `$1`, `$<nome>`, `$$`) ou função.
fn expand_replacement(rt: &mut Rt, rep: &Value, cs: &[char], m: &[Option<(usize, usize)>], names: &[(String, usize)]) -> Res<String> {
    let (st, en) = m[0].unwrap_or((0, 0));
    if rt.is_callable(rep) {
        let mut args: Vec<Value> = m.iter().map(|g| g.map(|(a, b)| sub(cs, a, b)).unwrap_or(Value::Undef)).collect();
        args.push(Value::Num(st as f64));
        args.push(Value::Str(Rc::from(cs.iter().collect::<String>().as_str())));
        let r = rt.call(rep, Value::Undef, &args)?;
        return Ok(rt.to_str(&r)?.to_string());
    }
    let t = rt.to_str(rep)?;
    let tc: Vec<char> = t.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < tc.len() {
        if tc[i] == '$' && i + 1 < tc.len() {
            let n = tc[i + 1];
            match n {
                '$' => { out.push('$'); i += 2; continue; }
                '&' => { out.extend(&cs[st..en]); i += 2; continue; }
                '`' => { out.extend(&cs[..st]); i += 2; continue; }
                '\'' => { out.extend(&cs[en..]); i += 2; continue; }
                '<' => { if let Some(close) = tc[i..].iter().position(|c| *c == '>') { let name: String = tc[i + 2..i + close].iter().collect(); if let Some((_, g)) = names.iter().find(|x| x.0 == name) { if let Some(Some((a, b))) = m.get(*g) { out.extend(&cs[*a..*b]); } } i += close + 1; continue; } }
                d if d.is_ascii_digit() => {
                    let mut g = d.to_digit(10).unwrap() as usize;
                    let mut len = 2;
                    if let Some(d2) = tc.get(i + 2).and_then(|c| c.to_digit(10)) { let g2 = g * 10 + d2 as usize; if g2 < m.len() { g = g2; len = 3; } }
                    if g > 0 && g < m.len() { if let Some((a, b)) = m[g] { out.extend(&cs[a..b]); } i += len; continue; }
                }
                _ => {}
            }
        }
        out.push(tc[i]);
        i += 1;
    }
    Ok(out)
}

fn regex_of(rt: &Rt, v: &Value) -> Option<(Oid, Rc<Regex>)> {
    if let Value::Obj(o) = v { if let Kind::RegExp(r) = &rt.obj(*o).kind { return Some((*o, r.clone())); } }
    None
}

fn install_string(rt: &mut Rt) {
    let op = rt.protos.object;
    let sp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Prim(Value::str("")), extensible: true, class: "String" });
    rt.protos.string = Some(sp);
    let (c, _) = ctor(rt, "String", |rt, this, a, data| {
        let v = if a.is_empty() { Value::str("") } else { match &a[0] { Value::Sym(s) => Value::str(&sym_text(s)), x => Value::Str(rt.to_str(x)?) } };
        let _ = data;
        if let Value::Obj(o) = &this { if !matches!(rt.obj(*o).kind, Kind::Plain) || rt.obj(*o).class != "Object" { return Ok(v); } if rt.obj(*o).proto == rt.protos.string { rt.obj_mut(*o).kind = Kind::Prim(v); return Ok(this); } }
        Ok(v)
    }, 1, Some(sp));
    rt.method(c, "fromCharCode", |rt, _, a, _| { let mut u = Vec::new(); for i in 0..a.len() { u.push(to_uint32(num(rt, a, i)?) as u16); } Ok(Value::Str(Rc::from(String::from_utf16_lossy(&u).as_str()))) }, 1);
    rt.method(c, "fromCodePoint", |rt, _, a, _| { let mut s = String::new(); for i in 0..a.len() { s.push(char::from_u32(num(rt, a, i)? as u32).unwrap_or('\u{fffd}')); } Ok(Value::Str(Rc::from(s.as_str()))) }, 1);
    rt.method(c, "raw", |rt, _, a, _| { let strs = rt.get(&arg(a, 0), "raw")?; let parts = rt.iterate(&strs)?; let mut out = String::new(); for (i, p) in parts.iter().enumerate() { out.push_str(&rt.to_str(p)?); if i + 1 < parts.len() { if let Some(v) = a.get(i + 1) { out.push_str(&rt.to_str(v)?); } } } Ok(Value::Str(Rc::from(out.as_str()))) }, 1);
    rt.method(sp, "toString", |rt, this, _, _| Ok(Value::Str(this_str(rt, &this)?)), 0);
    rt.method(sp, "valueOf", |rt, this, _, _| Ok(Value::Str(this_str(rt, &this)?)), 0);
    rt.method(sp, "charAt", |rt, this, a, _| { let s = this_str(rt, &this)?; let i = to_integer(num(rt, a, 0)?); Ok(Value::Str(Rc::from(if i >= 0.0 { utf16_at(&s, i as usize).unwrap_or_default() } else { String::new() }.as_str()))) }, 1);
    rt.method(sp, "charCodeAt", |rt, this, a, _| { let s = this_str(rt, &this)?; let i = to_integer(num(rt, a, 0)?); Ok(Value::Num(if i >= 0.0 { s.encode_utf16().nth(i as usize).map_or(f64::NAN, |u| u as f64) } else { f64::NAN })) }, 1);
    rt.method(sp, "codePointAt", |rt, this, a, _| { let s = this_str(rt, &this)?; let i = to_integer(num(rt, a, 0)?) as usize; Ok(s.chars().nth(i).map_or(Value::Undef, |c| Value::Num(c as u32 as f64))) }, 1);
    rt.method(sp, "indexOf", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let t = chars_of(&s_arg(rt, a, 0)?); let from = if a.len() > 1 { rel_index(num(rt, a, 1)?.max(0.0), s.len()) } else { 0 }; Ok(Value::Num(find_chars(&s, &t, from).map_or(-1.0, |i| i as f64))) }, 1);
    rt.method(sp, "lastIndexOf", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let t = chars_of(&s_arg(rt, a, 0)?); Ok(Value::Num((0..=s.len().saturating_sub(t.len())).rev().find(|&i| s.len() >= t.len() && s[i..i + t.len()] == t[..]).map_or(-1.0, |i| i as f64))) }, 1);
    rt.method(sp, "includes", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let t = chars_of(&s_arg(rt, a, 0)?); Ok(Value::Bool(find_chars(&s, &t, 0).is_some())) }, 1);
    rt.method(sp, "startsWith", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let t = chars_of(&s_arg(rt, a, 0)?); let p = if a.len() > 1 { to_integer(num(rt, a, 1)?).max(0.0) as usize } else { 0 }; Ok(Value::Bool(s.get(p..).is_some_and(|r| r.starts_with(&t)))) }, 1);
    rt.method(sp, "endsWith", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let t = chars_of(&s_arg(rt, a, 0)?); let e = if a.len() > 1 && !matches!(a[1], Value::Undef) { (to_integer(num(rt, a, 1)?).max(0.0) as usize).min(s.len()) } else { s.len() }; Ok(Value::Bool(s[..e].ends_with(&t))) }, 1);
    rt.method(sp, "slice", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let st = if a.is_empty() { 0 } else { rel_index(num(rt, a, 0)?, s.len()) }; let en = if matches!(arg(a, 1), Value::Undef) { s.len() } else { rel_index(num(rt, a, 1)?, s.len()) }; Ok(sub(&s, st, en)) }, 2);
    rt.method(sp, "substring", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let clamp = |x: f64| to_integer(x).max(0.0).min(s.len() as f64) as usize; let st = clamp(num(rt, a, 0)?); let en = if matches!(arg(a, 1), Value::Undef) { s.len() } else { clamp(num(rt, a, 1)?) }; Ok(sub(&s, st.min(en), st.max(en))) }, 2);
    rt.method(sp, "substr", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let st = rel_index(num(rt, a, 0)?, s.len()); let n = if matches!(arg(a, 1), Value::Undef) { s.len() } else { to_integer(num(rt, a, 1)?).max(0.0) as usize }; Ok(sub(&s, st, st.saturating_add(n))) }, 2);
    rt.method(sp, "toUpperCase", |rt, this, _, _| Ok(Value::Str(Rc::from(this_str(rt, &this)?.to_uppercase().as_str()))), 0);
    rt.method(sp, "toLowerCase", |rt, this, _, _| Ok(Value::Str(Rc::from(this_str(rt, &this)?.to_lowercase().as_str()))), 0);
    rt.method(sp, "toLocaleUpperCase", |rt, this, _, _| Ok(Value::Str(Rc::from(this_str(rt, &this)?.to_uppercase().as_str()))), 0);
    rt.method(sp, "toLocaleLowerCase", |rt, this, _, _| Ok(Value::Str(Rc::from(this_str(rt, &this)?.to_lowercase().as_str()))), 0);
    rt.method(sp, "trim", |rt, this, _, _| Ok(Value::str(this_str(rt, &this)?.trim())), 0);
    rt.method(sp, "trimStart", |rt, this, _, _| Ok(Value::str(this_str(rt, &this)?.trim_start())), 0);
    rt.method(sp, "trimEnd", |rt, this, _, _| Ok(Value::str(this_str(rt, &this)?.trim_end())), 0);
    rt.method(sp, "padStart", |rt, this, a, _| pad(rt, this, a, true), 2);
    rt.method(sp, "padEnd", |rt, this, a, _| pad(rt, this, a, false), 2);
    rt.method(sp, "repeat", |rt, this, a, _| { let s = this_str(rt, &this)?; let n = num(rt, a, 0)?; if n < 0.0 || n.is_infinite() || s.len() as f64 * n > 32e6 { return rt.range_err("repeat inválido"); } Ok(Value::Str(Rc::from(s.repeat(n as usize).as_str()))) }, 1);
    rt.method(sp, "concat", |rt, this, a, _| { let mut s = this_str(rt, &this)?.to_string(); for x in a { s.push_str(&rt.to_str(x)?); } Ok(Value::Str(Rc::from(s.as_str()))) }, 1);
    rt.method(sp, "at", |rt, this, a, _| { let s = chars_of(&this_str(rt, &this)?); let i = to_integer(num(rt, a, 0)?); let i = if i < 0.0 { s.len() as f64 + i } else { i }; Ok(if i >= 0.0 && (i as usize) < s.len() { sub(&s, i as usize, i as usize + 1) } else { Value::Undef }) }, 1);
    rt.method(sp, "localeCompare", |rt, this, a, _| { let x = this_str(rt, &this)?; let y = s_arg(rt, a, 0)?; Ok(Value::Num(match x.to_lowercase().cmp(&y.to_lowercase()).then(x.cmp(&y)) { core::cmp::Ordering::Less => -1.0, core::cmp::Ordering::Equal => 0.0, _ => 1.0 })) }, 1);
    rt.method(sp, "normalize", |rt, this, _, _| Ok(Value::Str(this_str(rt, &this)?)), 0);
    rt.method(sp, "split", |rt, this, a, _| {
        if let Some(r) = sym::delegate(rt, &this, a, |w| &w.split)? { return Ok(r); }
        let s = this_str(rt, &this)?;
        let limit = if matches!(arg(a, 1), Value::Undef) { usize::MAX } else { to_uint32(num(rt, a, 1)?) as usize };
        let sep = arg(a, 0);
        let mut out: Vec<Value> = Vec::new();
        if let Some((_, re)) = regex_of(rt, &sep) {
            let cs = chars_of(&s);
            if cs.is_empty() { return rt.new_array(if re.exec(&cs, 0).is_some() { vec![] } else { vec![Value::str("")] }); }
            let (mut p, mut q) = (0usize, 0usize);
            while q < cs.len() {
                match re.exec(&cs, q) {
                    Some(m) => { let (ms, me) = m[0].unwrap(); if me == ms && ms >= cs.len() { break; } if me == p || (me == ms && ms == p) { q = ms + 1; if ms > p && me == ms { out.push(sub(&cs, p, ms)); p = ms; } continue; } out.push(sub(&cs, p, ms)); for g in m.iter().skip(1) { out.push(g.map(|(x, y)| sub(&cs, x, y)).unwrap_or(Value::Undef)); } p = me; q = if me == ms { me + 1 } else { me }; }
                    None => break,
                }
            }
            out.push(sub(&cs, p, cs.len()));
        } else if matches!(sep, Value::Undef) { out.push(Value::Str(s.clone())); }
        else {
            let sep = rt.to_str(&sep)?;
            if sep.is_empty() { out = s.chars().map(|c| Value::Str(Rc::from(c.to_string().as_str()))).collect(); } else { out = s.split(&*sep).map(Value::str).collect(); }
        }
        out.truncate(limit);
        rt.new_array(out)
    }, 2);
    rt.method(sp, "replace", |rt, this, a, _| replace(rt, this, a, false), 2);
    rt.method(sp, "replaceAll", |rt, this, a, _| replace(rt, this, a, true), 2);
    rt.method(sp, "match", |rt, this, a, _| {
        if let Some(r) = sym::delegate(rt, &this, a, |w| &w.match_)? { return Ok(r); }
        let s = this_str(rt, &this)?;
        let rv = match regex_of(rt, &arg(a, 0)) { Some(_) => arg(a, 0), None => { let src = match arg(a, 0) { Value::Undef => Rc::from(""), v => rt.to_str(&v)? }; new_regexp(rt, &src, "")? } };
        let (ro, re) = regex_of(rt, &rv).unwrap();
        if re.global {
            let cs = chars_of(&s);
            let mut out = Vec::new();
            let mut i = 0;
            while i <= cs.len() { match re.exec(&cs, i) { Some(m) => { let (x, y) = m[0].unwrap(); out.push(sub(&cs, x, y)); i = if y == x { y + 1 } else { y }; } None => break } }
            rt.define(ro, "lastIndex", Value::Num(0.0), false);
            return if out.is_empty() { Ok(Value::Null) } else { rt.new_array(out) };
        }
        regexp_exec(rt, rv, &[Value::Str(s)], &Value::Undef)
    }, 1);
    rt.method(sp, "matchAll", |rt, this, a, _| {
        if let Some(r) = sym::delegate(rt, &this, a, |w| &w.match_all)? { return Ok(r); }
        let s = this_str(rt, &this)?;
        let rv = arg(a, 0);
        let Some((_, re)) = regex_of(rt, &rv) else { return rt.type_err("matchAll precisa de regex") };
        let cs = chars_of(&s);
        let mut out = Vec::new();
        let mut i = 0;
        while i <= cs.len() { match re.exec(&cs, i) { Some(m) => { let (x, y) = m[0].unwrap(); out.push(match_array(rt, &cs, &m, &re)?); i = if y == x { y + 1 } else { y }; } None => break } }
        let arr = rt.new_array(out)?;
        let p = rt.protos.iterator;
        Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(arr, 0, 0), "RegExp String Iterator")?))
    }, 1);
    rt.method(sp, "search", |rt, this, a, _| { if let Some(r) = sym::delegate(rt, &this, a, |w| &w.search)? { return Ok(r); } let s = this_str(rt, &this)?; let rv = match regex_of(rt, &arg(a, 0)) { Some(_) => arg(a, 0), None => { let src = rt.to_str(&arg(a, 0))?; new_regexp(rt, &src, "")? } }; let (_, re) = regex_of(rt, &rv).unwrap(); Ok(Value::Num(re.exec(&chars_of(&s), 0).and_then(|m| m[0]).map_or(-1.0, |(x, _)| x as f64))) }, 1);
    let it = rt.sym_iterator.clone();
    let f = rt.native("[Symbol.iterator]", |rt, this, _, _| { let s = this_str(rt, &this)?; let p = rt.protos.iterator; let arr = rt.new_array(s.chars().map(|c| Value::Str(Rc::from(c.to_string().as_str()))).collect())?; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(arr, 0, 0), "String Iterator")?)) }, 0);
    if let Value::Sym(k) = &it { rt.obj_mut(sp).props.set(k.clone(), PVal::Data(Value::Obj(f)), false); }
    // HTML legado
    for (name, tag) in [("bold", "b"), ("italics", "i"), ("big", "big"), ("small", "small")] {
        let _ = (name, tag);
    }
}
fn s_arg(rt: &mut Rt, a: &[Value], i: usize) -> Res<Rc<str>> { let v = arg(a, i); s(rt, &v) }
fn find_chars(s: &[char], t: &[char], from: usize) -> Option<usize> {
    if t.is_empty() { return Some(from.min(s.len())); }
    if t.len() > s.len() { return None; }
    (from..=s.len() - t.len()).find(|&i| s[i..i + t.len()] == t[..])
}
fn pad(rt: &mut Rt, this: Value, a: &[Value], start: bool) -> Res {
    let s = this_str(rt, &this)?;
    let n = to_integer(num(rt, a, 0)?) as usize;
    let fill = if matches!(arg(a, 1), Value::Undef) { Rc::from(" ") } else { s_arg(rt, a, 1)? };
    let len = s.chars().count();
    if n <= len || fill.is_empty() || n > 32_000_000 { return Ok(Value::Str(s)); }
    let padding: String = fill.chars().cycle().take(n - len).collect();
    Ok(Value::Str(Rc::from(if start { format!("{padding}{s}") } else { format!("{s}{padding}") }.as_str())))
}
fn replace(rt: &mut Rt, this: Value, a: &[Value], all: bool) -> Res {
    if let Some(r) = sym::delegate(rt, &this, a, |w| &w.replace)? { return Ok(r); }
    let s = this_str(rt, &this)?;
    let cs = chars_of(&s);
    let rep = arg(a, 1);
    let mut out = String::new();
    if let Some((ro, re)) = regex_of(rt, &arg(a, 0)) {
        if all && !re.global { return rt.type_err("replaceAll com regex precisa da flag g"); }
        let mut i = 0;
        let mut last = 0;
        loop {
            if i > cs.len() { break; }
            let Some(m) = re.exec(&cs, i) else { break };
            let (x, y) = m[0].unwrap();
            out.extend(&cs[last..x]);
            out.push_str(&expand_replacement(rt, &rep, &cs, &m, &re.names)?);
            last = y;
            i = if y == x { y + 1 } else { y };
            if !re.global { break; }
            if y == x && x < cs.len() { out.push(cs[x]); last = x + 1; }
        }
        out.extend(&cs[last.min(cs.len())..]);
        if re.global { rt.define(ro, "lastIndex", Value::Num(0.0), false); }
    } else {
        let t = chars_of(&s_arg(rt, a, 0)?);
        let mut i = 0;
        let mut last = 0;
        while let Some(x) = find_chars(&cs, &t, i) {
            out.extend(&cs[last..x]);
            let m = [Some((x, x + t.len()))];
            out.push_str(&expand_replacement(rt, &rep, &cs, &m, &[])?);
            last = x + t.len();
            i = if t.is_empty() { x + 1 } else { last };
            if !all || i > cs.len() { break; }
            if t.is_empty() && x < cs.len() { out.push(cs[x]); last = x + 1; }
        }
        out.extend(&cs[last.min(cs.len())..]);
    }
    Ok(Value::Str(Rc::from(out.as_str())))
}

// ───────────────────────── Number, Boolean, Symbol ─────────────────────────

fn this_num(rt: &mut Rt, this: &Value) -> Res<f64> {
    match this { Value::Num(n) => Ok(*n), Value::Obj(o) => if let Kind::Prim(Value::Num(n)) = rt.obj(*o).kind { Ok(n) } else { rt.type_err("não é um número") }, _ => rt.type_err("não é um número") }
}

/// `n.toFixed(d)`: arredonda "metade para cima" na casa pedida.
pub fn to_fixed(n: f64, d: usize) -> String {
    if !n.is_finite() || n.abs() >= 1e21 { return num_to_string(n); }
    let scaled = libm::round(n.abs() * libm::pow(10.0, d as f64));
    let mut digits = format!("{}", scaled as u128);
    if d > 0 { while digits.len() <= d { digits.insert(0, '0'); } digits.insert(digits.len() - d, '.'); }
    if n < 0.0 && scaled != 0.0 { digits.insert(0, '-'); }
    digits
}

fn install_number_bool(rt: &mut Rt) {
    let op = rt.protos.object;
    let np = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Prim(Value::Num(0.0)), extensible: true, class: "Number" });
    rt.protos.number = Some(np);
    let (c, _) = ctor(rt, "Number", |rt, this, a, _| {
        let v = Value::Num(if a.is_empty() { 0.0 } else { num(rt, a, 0)? });
        if let Value::Obj(o) = &this { if rt.obj(*o).proto == rt.protos.number && matches!(rt.obj(*o).kind, Kind::Plain) { rt.obj_mut(*o).kind = Kind::Prim(v); return Ok(this); } }
        Ok(v)
    }, 1, Some(np));
    for (k, v) in [("MAX_SAFE_INTEGER", 9007199254740991.0), ("MIN_SAFE_INTEGER", -9007199254740991.0), ("MAX_VALUE", f64::MAX), ("MIN_VALUE", 5e-324), ("EPSILON", f64::EPSILON), ("POSITIVE_INFINITY", f64::INFINITY), ("NEGATIVE_INFINITY", f64::NEG_INFINITY), ("NaN", f64::NAN)] { rt.define(c, k, Value::Num(v), false); }
    rt.method(c, "isInteger", |_, _, a, _| Ok(Value::Bool(matches!(arg(a, 0), Value::Num(n) if n.is_finite() && n.fract() == 0.0))), 1);
    rt.method(c, "isSafeInteger", |_, _, a, _| Ok(Value::Bool(matches!(arg(a, 0), Value::Num(n) if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9007199254740991.0))), 1);
    rt.method(c, "isFinite", |_, _, a, _| Ok(Value::Bool(matches!(arg(a, 0), Value::Num(n) if n.is_finite()))), 1);
    rt.method(c, "isNaN", |_, _, a, _| Ok(Value::Bool(matches!(arg(a, 0), Value::Num(n) if n.is_nan()))), 1);
    rt.method(np, "toString", |rt, this, a, _| { let n = this_num(rt, &this)?; let r = if matches!(arg(a, 0), Value::Undef) { 10 } else { num(rt, a, 0)? as u32 }; if !(2..=36).contains(&r) { return rt.range_err("base inválida"); } Ok(Value::Str(Rc::from(num_to_radix(n, r).as_str()))) }, 1);
    rt.method(np, "toLocaleString", |rt, this, _, _| { let n = this_num(rt, &this)?; Ok(Value::Str(Rc::from(locale_num(n).as_str()))) }, 0);
    rt.method(np, "valueOf", |rt, this, _, _| Ok(Value::Num(this_num(rt, &this)?)), 0);
    rt.method(np, "toFixed", |rt, this, a, _| { let n = this_num(rt, &this)?; let d = to_integer(num(rt, a, 0)?); if !(0.0..=100.0).contains(&d) { return rt.range_err("toFixed: casas entre 0 e 100"); } Ok(Value::Str(Rc::from(to_fixed(n, d as usize).as_str()))) }, 1);
    rt.method(np, "toPrecision", |rt, this, a, _| {
        let n = this_num(rt, &this)?;
        if matches!(arg(a, 0), Value::Undef) || !n.is_finite() || n == 0.0 { return Ok(Value::Str(Rc::from(num_to_string(n).as_str()))); }
        let p = to_integer(num(rt, a, 0)?) as i32;
        if !(1..=100).contains(&p) { return rt.range_err("toPrecision fora da faixa"); }
        let e = libm::floor(libm::log10(n.abs())) as i32;
        if e < -6 || e >= p { return Ok(Value::Str(Rc::from(format!("{:.*e}", (p - 1) as usize, n).replace('e', "e+").replace("e+-", "e-").as_str()))); }
        Ok(Value::Str(Rc::from(to_fixed(n, (p - 1 - e).max(0) as usize).as_str())))
    }, 1);
    rt.method(np, "toExponential", |rt, this, a, _| { let n = this_num(rt, &this)?; let d = if matches!(arg(a, 0), Value::Undef) { 6 } else { to_integer(num(rt, a, 0)?) as usize }; Ok(Value::Str(Rc::from(format!("{:.*e}", d, n).replace('e', "e+").replace("e+-", "e-").as_str()))) }, 1);

    let bp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Prim(Value::Bool(false)), extensible: true, class: "Boolean" });
    rt.protos.boolean = Some(bp);
    ctor(rt, "Boolean", |rt, this, a, _| {
        let v = Value::Bool(arg(a, 0).truthy());
        if let Value::Obj(o) = &this { if rt.obj(*o).proto == rt.protos.boolean && matches!(rt.obj(*o).kind, Kind::Plain) { rt.obj_mut(*o).kind = Kind::Prim(v); return Ok(this); } }
        Ok(v)
    }, 1, Some(bp));
    rt.method(bp, "toString", |rt, this, _, _| { let b = match &this { Value::Bool(b) => *b, Value::Obj(o) => matches!(rt.obj(*o).kind, Kind::Prim(Value::Bool(true))), _ => false }; ok_str(if b { "true" } else { "false" }) }, 0);
    rt.method(bp, "valueOf", |rt, this, _, _| Ok(match &this { Value::Obj(o) => if let Kind::Prim(v) = &rt.obj(*o).kind { v.clone() } else { this.clone() }, _ => this.clone() }), 0);
}

/// Número com separador de milhar (formato pt-BR: 1.234.567,89).
pub fn locale_num(n: f64) -> String {
    if !n.is_finite() { return num_to_string(n); }
    let r = libm::round(n.abs() * 1000.0) / 1000.0;
    let int = libm::trunc(r) as u128;
    let frac = r - libm::trunc(r);
    let digits = format!("{int}");
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() { if i > 0 && (digits.len() - i) % 3 == 0 { out.push('.'); } out.push(c); }
    if frac > 0.0 { let f = format!("{}", libm::round(frac * 1000.0) as u32); let f = format!("{:0>3}", f); out.push(','); out.push_str(f.trim_end_matches('0')); }
    if n < 0.0 { out.insert(0, '-'); }
    out
}

fn install_symbol(rt: &mut Rt) {
    let op = rt.protos.object;
    let syp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Symbol" });
    rt.protos.symbol = Some(syp);
    let (c, _) = ctor(rt, "Symbol", |rt, this, a, _| { if matches!(&this, Value::Obj(o) if rt.obj(*o).proto == rt.protos.symbol && matches!(rt.obj(*o).kind, Kind::Plain)) { return rt.type_err("Symbol não é um construtor"); } let d = match arg(a, 0) { Value::Undef => String::from(sym::NO_DESC), v => rt.to_str(&v)?.to_string() }; Ok(rt.new_symbol(&d)) }, 0, Some(syp));
    let it = rt.sym_iterator.clone();
    rt.define(c, "iterator", it, false);
    { let s = rt.new_symbol("Symbol.asyncIterator"); rt.sym_async_iterator = s.clone(); rt.define(c, "asyncIterator", s, false); }
    rt.method(c, "for", |rt, _, a, _| { let k = s_arg(rt, a, 0)?; Ok(Value::Sym(Rc::from(format!("\0{k}\0for").as_str()))) }, 1);
    rt.method(syp, "toString", |_, this, _, _| Ok(match this { Value::Sym(s) => Value::str(&format!("Symbol({})", s.split('\0').nth(1).unwrap_or(""))), _ => Value::str("Symbol()") }), 0);
}

// ───────────────────────── Error ─────────────────────────

fn install_errors(rt: &mut Rt) {
    let (_, ep) = ctor(rt, "Error", error_ctor, 1, None);
    rt.protos.error = Some(ep);
    rt.define(ep, "name", Value::str("Error"), false);
    rt.define(ep, "message", Value::str(""), false);
    rt.method(ep, "toString", |rt, this, _, _| {
        let n = rt.get(&this, "name")?; let n = rt.to_string_lossy(&n);
        let m = rt.get(&this, "message")?; let m = rt.to_string_lossy(&m);
        ok_str(&if m.is_empty() { n } else if n.is_empty() { m } else { format!("{n}: {m}") })
    }, 0);
    for name in ["TypeError", "RangeError", "SyntaxError", "ReferenceError", "EvalError", "URIError", "AggregateError"] {
        let p = rt.alloc(Obj { proto: Some(ep), props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" });
        let (c, _) = ctor(rt, name, error_ctor, 1, Some(p));
        if let Some(e) = rt.global_get_obj("Error") { rt.obj_mut(c).proto = Some(e); }
        rt.define(p, "name", Value::str(name), false);
        match name { "TypeError" => rt.protos.type_error = Some(p), "RangeError" => rt.protos.range_error = Some(p), "SyntaxError" => rt.protos.syntax_error = Some(p), "ReferenceError" => rt.protos.reference_error = Some(p), _ => {} }
    }
}
fn error_ctor(rt: &mut Rt, this: Value, a: &[Value], _: &Value) -> Res {
    // chamado com `new` (this = objeto novo) ou como função (cria um)
    let o = match &this { Value::Obj(o) if matches!(rt.obj(*o).kind, Kind::Plain | Kind::Error) && *o != rt.global => *o, _ => { let p = rt.protos.error; rt.new_obj_proto(p, Kind::Error, "Error")? } };
    rt.obj_mut(o).kind = Kind::Error;
    if !matches!(arg(a, 0), Value::Undef) { let m = s_arg(rt, a, 0)?; rt.define(o, "message", Value::Str(m), false); }
    if let Value::Obj(opts) = arg(a, 1) { let c = rt.get(&Value::Obj(opts), "cause")?; if !matches!(c, Value::Undef) { rt.define(o, "cause", c, false); } }
    rt.define(o, "stack", Value::str(""), false);
    Ok(Value::Obj(o))
}

impl Rt {
    fn global_get_obj(&self, n: &str) -> Option<Oid> { match self.obj(self.global).props.get(n) { Some(Slot { val: PVal::Data(Value::Obj(o)), .. }) => Some(*o), _ => None } }
}

// ───────────────────────── Math ─────────────────────────

fn install_math(rt: &mut Rt) {
    let m = rt.new_object().unwrap();
    let g = rt.global;
    rt.define(g, "Math", Value::Obj(m), false);
    for (k, v) in [("PI", core::f64::consts::PI), ("E", core::f64::consts::E), ("LN2", core::f64::consts::LN_2), ("LN10", core::f64::consts::LN_10), ("LOG2E", core::f64::consts::LOG2_E), ("LOG10E", core::f64::consts::LOG10_E), ("SQRT2", core::f64::consts::SQRT_2), ("SQRT1_2", core::f64::consts::FRAC_1_SQRT_2)] { rt.define(m, k, Value::Num(v), false); }
    macro_rules! f1 { ($name:expr, $f:expr) => { rt.method(m, $name, |rt, _, a, _| { let x = num(rt, a, 0)?; let f: fn(f64) -> f64 = $f; Ok(Value::Num(f(x))) }, 1); } }
    f1!("abs", libm::fabs); f1!("floor", libm::floor); f1!("ceil", libm::ceil); f1!("sqrt", libm::sqrt); f1!("cbrt", libm::cbrt);
    f1!("sin", libm::sin); f1!("cos", libm::cos); f1!("tan", libm::tan); f1!("asin", libm::asin); f1!("acos", libm::acos); f1!("atan", libm::atan);
    f1!("sinh", libm::sinh); f1!("cosh", libm::cosh); f1!("tanh", libm::tanh); f1!("asinh", libm::asinh); f1!("acosh", libm::acosh); f1!("atanh", libm::atanh);
    f1!("exp", libm::exp); f1!("expm1", libm::expm1); f1!("log", libm::log); f1!("log2", libm::log2); f1!("log10", libm::log10); f1!("log1p", libm::log1p);
    f1!("trunc", libm::trunc); f1!("fround", |x| x as f32 as f64);
    f1!("sign", |x| if x.is_nan() { f64::NAN } else if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { x });
    f1!("round", |x| libm::floor(x + 0.5));
    f1!("clz32", |x| to_uint32(x).leading_zeros() as f64);
    rt.method(m, "atan2", |rt, _, a, _| { let y = num(rt, a, 0)?; let x = num(rt, a, 1)?; Ok(Value::Num(libm::atan2(y, x))) }, 2);
    rt.method(m, "pow", |rt, _, a, _| { let x = num(rt, a, 0)?; let y = num(rt, a, 1)?; Ok(Value::Num(pow(x, y))) }, 2);
    rt.method(m, "imul", |rt, _, a, _| { let x = to_int32(num(rt, a, 0)?); let y = to_int32(num(rt, a, 1)?); Ok(Value::Num(x.wrapping_mul(y) as f64)) }, 2);
    rt.method(m, "hypot", |rt, _, a, _| { let mut s = 0.0; for i in 0..a.len() { let x = num(rt, a, i)?; s += x * x; } Ok(Value::Num(libm::sqrt(s))) }, 2);
    rt.method(m, "max", |rt, _, a, _| { let mut r = f64::NEG_INFINITY; for i in 0..a.len() { let x = num(rt, a, i)?; if x.is_nan() { return Ok(Value::Num(f64::NAN)); } if x > r || (x == 0.0 && r == 0.0 && !x.is_sign_negative()) { r = x; } } Ok(Value::Num(r)) }, 2);
    rt.method(m, "min", |rt, _, a, _| { let mut r = f64::INFINITY; for i in 0..a.len() { let x = num(rt, a, i)?; if x.is_nan() { return Ok(Value::Num(f64::NAN)); } if x < r || (x == 0.0 && r == 0.0 && x.is_sign_negative()) { r = x; } } Ok(Value::Num(r)) }, 2);
    rt.method(m, "random", |rt, _, _, _| Ok(Value::Num(rt.random())), 0);
}

// ───────────────────────── JSON ─────────────────────────

fn install_json(rt: &mut Rt) {
    let j = rt.new_object().unwrap();
    let g = rt.global;
    rt.define(g, "JSON", Value::Obj(j), false);
    rt.method(j, "parse", |rt, _, a, _| {
        let t = s_arg(rt, a, 0)?;
        let mut p = JsonP { s: t.as_bytes(), i: 0, depth: 0 };
        let v = match p.value(rt) { Ok(v) => v, Err(e) => { let p2 = rt.protos.syntax_error; return rt.throw(p2, &format!("JSON inválido: {e}")); } };
        p.ws();
        if p.i < p.s.len() { let p2 = rt.protos.syntax_error; return rt.throw(p2, "JSON inválido: texto sobrando"); }
        let rev = arg(a, 1);
        if rt.is_callable(&rev) { let holder = rt.new_object()?; rt.define(holder, "", v, true); return json_revive(rt, &rev, Value::Obj(holder), Rc::from("")); }
        Ok(v)
    }, 2);
    rt.method(j, "stringify", |rt, _, a, _| {
        let ind = match arg(a, 2) { Value::Num(n) => " ".repeat((n as usize).min(10)), Value::Str(s) => s.chars().take(10).collect(), _ => String::new() };
        let rep = arg(a, 1);
        let mut out = String::new();
        let mut stack = Vec::new();
        let holder = Value::Undef;
        let _ = holder;
        if json_str(rt, &arg(a, 0), &rep, &ind, "", &mut out, &mut stack, Rc::from(""))? { Ok(Value::Str(Rc::from(out.as_str()))) } else { Ok(Value::Undef) }
    }, 3);
}

fn json_revive(rt: &mut Rt, rev: &Value, holder: Value, key: Rc<str>) -> Res {
    let v = rt.get(&holder, &key)?;
    if let Value::Obj(o) = &v {
        for k in rt.keys(*o, true) {
            let nv = json_revive(rt, rev, v.clone(), k.clone())?;
            if matches!(nv, Value::Undef) { rt.delete(*o, &k); } else { rt.put(&v, &k, nv)?; }
        }
    }
    rt.call(rev, holder, &[Value::Str(key), v])
}

struct JsonP<'a> { s: &'a [u8], i: usize, depth: usize }
impl JsonP<'_> {
    fn ws(&mut self) { while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') { self.i += 1; } }
    fn value(&mut self, rt: &mut Rt) -> Result<Value, &'static str> {
        self.depth += 1;
        if self.depth > 400 { return Err("aninhado demais"); }
        let r = self.value_inner(rt);
        self.depth -= 1;
        r
    }
    fn value_inner(&mut self, rt: &mut Rt) -> Result<Value, &'static str> {
        self.ws();
        let c = *self.s.get(self.i).ok_or("fim inesperado")?;
        match c {
            b'{' => {
                self.i += 1;
                let o = rt.new_object().map_err(|_| "memória")?;
                self.ws();
                if self.s.get(self.i) == Some(&b'}') { self.i += 1; return Ok(Value::Obj(o)); }
                loop {
                    self.ws();
                    if self.s.get(self.i) != Some(&b'"') { return Err("esperava uma chave"); }
                    let k = self.string()?;
                    self.ws();
                    if self.s.get(self.i) != Some(&b':') { return Err("esperava ':'"); }
                    self.i += 1;
                    let v = self.value(rt)?;
                    rt.define(o, &k, v, true);
                    self.ws();
                    match self.s.get(self.i) { Some(b',') => self.i += 1, Some(b'}') => { self.i += 1; return Ok(Value::Obj(o)); } _ => return Err("esperava ',' ou '}'") }
                }
            }
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') { self.i += 1; return rt.new_array(v).map_err(|_| "memória"); }
                loop {
                    v.push(self.value(rt)?);
                    self.ws();
                    match self.s.get(self.i) { Some(b',') => self.i += 1, Some(b']') => { self.i += 1; return rt.new_array(v).map_err(|_| "memória"); } _ => return Err("esperava ',' ou ']'") }
                }
            }
            b'"' => Ok(Value::Str(Rc::from(self.string()?.as_str()))),
            b't' if self.s[self.i..].starts_with(b"true") => { self.i += 4; Ok(Value::Bool(true)) }
            b'f' if self.s[self.i..].starts_with(b"false") => { self.i += 5; Ok(Value::Bool(false)) }
            b'n' if self.s[self.i..].starts_with(b"null") => { self.i += 4; Ok(Value::Null) }
            b'-' | b'0'..=b'9' => {
                let st = self.i;
                self.i += 1;
                while self.i < self.s.len() && matches!(self.s[self.i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') { self.i += 1; }
                core::str::from_utf8(&self.s[st..self.i]).ok().and_then(|t| t.parse::<f64>().ok()).map(Value::Num).ok_or("número inválido")
            }
            _ => Err("caractere inesperado"),
        }
    }
    fn string(&mut self) -> Result<String, &'static str> {
        self.i += 1;
        let mut out: Vec<u16> = Vec::new();
        loop {
            let c = *self.s.get(self.i).ok_or("string sem fim")?;
            match c {
                b'"' => { self.i += 1; return Ok(String::from_utf16_lossy(&out)); }
                b'\\' => {
                    let e = *self.s.get(self.i + 1).ok_or("escape")?;
                    self.i += 2;
                    match e { b'n' => out.push(10), b't' => out.push(9), b'r' => out.push(13), b'b' => out.push(8), b'f' => out.push(12), b'/' => out.push(47), b'\\' => out.push(92), b'"' => out.push(34),
                        b'u' => { let h = core::str::from_utf8(self.s.get(self.i..self.i + 4).ok_or("\\u")?).map_err(|_| "\\u")?; out.push(u16::from_str_radix(h, 16).map_err(|_| "\\u")?); self.i += 4; }
                        _ => return Err("escape inválido") }
                }
                _ => {
                    let st = self.i;
                    while self.i < self.s.len() && self.s[self.i] != b'"' && self.s[self.i] != b'\\' { self.i += 1; }
                    let t = core::str::from_utf8(&self.s[st..self.i]).map_err(|_| "UTF-8 inválido")?;
                    out.extend(t.encode_utf16());
                }
            }
        }
    }
}

pub fn json_quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c { '"' => out.push_str("\\\""), '\\' => out.push_str("\\\\"), '\n' => out.push_str("\\n"), '\r' => out.push_str("\\r"), '\t' => out.push_str("\\t"), '\u{8}' => out.push_str("\\b"), '\u{c}' => out.push_str("\\f"), c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)), c => out.push(c) }
    }
    out.push('"');
}

#[allow(clippy::too_many_arguments)]
fn json_str(rt: &mut Rt, v: &Value, rep: &Value, ind: &str, cur: &str, out: &mut String, stack: &mut Vec<Oid>, key: Rc<str>) -> Res<bool> {
    let mut v = v.clone();
    if let Value::Obj(_) | Value::Big(_) = v { let tj = rt.get(&v, "toJSON")?; if rt.is_callable(&tj) { v = rt.call(&tj, v.clone(), &[Value::Str(key.clone())])?; } }
    if rt.is_callable(rep) { let h = rt.new_object()?; v = rt.call(rep, Value::Obj(h), &[Value::Str(key), v])?; }
    if let Value::Obj(o) = &v { if let Kind::Prim(p) = &rt.obj(*o).kind { v = p.clone(); } }
    match &v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Num(n) => out.push_str(&if n.is_finite() { num_to_string(*n) } else { "null".into() }),
        Value::Str(s) => json_quote(s, out),
        Value::Undef | Value::Sym(_) => return Ok(false),
        Value::Big(_) => return rt.type_err("JSON.stringify não sabe escrever BigInt"),
        Value::Obj(o) => {
            if rt.is_callable(&v) { return Ok(false); }
            if stack.contains(o) { return rt.type_err("JSON.stringify: estrutura circular"); }
            if stack.len() > 400 { return rt.range_err("JSON.stringify: aninhado demais"); }
            stack.push(*o);
            let inner = format!("{cur}{ind}");
            let (nl, sep) = if ind.is_empty() { ("", ":") } else { ("\n", ": ") };
            if rt.is_array(&v) {
                let items = this_vec(rt, &v)?;
                if items.is_empty() { out.push_str("[]"); } else {
                    out.push('[');
                    for (i, x) in items.iter().enumerate() {
                        if i > 0 { out.push(','); }
                        out.push_str(nl); out.push_str(&inner);
                        if !json_str(rt, x, rep, ind, &inner, out, stack, Rc::from(format!("{i}").as_str()))? { out.push_str("null"); }
                    }
                    out.push_str(nl); out.push_str(cur); out.push(']');
                }
            } else {
                let keys: Vec<Rc<str>> = if rt.is_array(rep) { this_vec(rt, rep)?.iter().filter_map(|k| rt.to_str(k).ok()).collect() } else { rt.keys(*o, true) };
                out.push('{');
                let mut first = true;
                for k in keys {
                    let x = rt.get(&v, &k)?;
                    let mark = out.len();
                    if !first { out.push(','); }
                    out.push_str(nl); out.push_str(&inner);
                    json_quote(&k, out);
                    out.push_str(sep);
                    if json_str(rt, &x, rep, ind, &inner, out, stack, k)? { first = false; } else { out.truncate(mark); }
                }
                if !first { out.push_str(nl); out.push_str(cur); }
                out.push('}');
            }
            stack.pop();
            if out.len() > 64 << 20 { return Err(Ctl::Abort("JSON grande demais".into())); }
        }
    }
    Ok(true)
}

// ───────────────────────── RegExp ─────────────────────────

pub fn new_regexp(rt: &mut Rt, src: &str, flags: &str) -> Res {
    let re = match Regex::new(src, flags) { Ok(r) => r, Err(e) => { let p = rt.protos.syntax_error; return rt.throw(p, &format!("regex inválida /{src}/: {e}")); } };
    let p = rt.protos.regexp;
    let o = rt.new_obj_proto(p, Kind::RegExp(Rc::new(re)), "RegExp")?;
    rt.define(o, "lastIndex", Value::Num(0.0), false);
    Ok(Value::Obj(o))
}

fn match_array(rt: &mut Rt, cs: &[char], m: &[Option<(usize, usize)>], re: &Regex) -> Res {
    let items: Vec<Value> = m.iter().map(|g| g.map(|(a, b)| sub(cs, a, b)).unwrap_or(Value::Undef)).collect();
    let arr = rt.new_array(items)?;
    let o = arr.as_obj().unwrap();
    rt.define(o, "index", Value::Num(m[0].map_or(0, |x| x.0) as f64), true);
    rt.define(o, "input", Value::Str(Rc::from(cs.iter().collect::<String>().as_str())), true);
    if !re.names.is_empty() {
        let gobj = rt.new_object()?;
        for (n, i) in &re.names { let v = m.get(*i).copied().flatten().map(|(a, b)| sub(cs, a, b)).unwrap_or(Value::Undef); rt.define(gobj, n, v, true); }
        rt.define(o, "groups", Value::Obj(gobj), true);
    } else { rt.define(o, "groups", Value::Undef, true); }
    Ok(arr)
}

fn regexp_exec(rt: &mut Rt, this: Value, a: &[Value], _: &Value) -> Res {
    let Some((o, re)) = regex_of(rt, &this) else { return rt.type_err("exec fora de uma regex") };
    let s = s_arg(rt, a, 0)?;
    let cs = chars_of(&s);
    let start = if re.global || re.sticky { let li = rt.get(&this, "lastIndex")?; to_integer(rt.to_number(&li)?).max(0.0) as usize } else { 0 };
    if start > cs.len() { rt.define(o, "lastIndex", Value::Num(0.0), false); return Ok(Value::Null); }
    match re.exec(&cs, start) {
        Some(m) => { if re.global || re.sticky { rt.define(o, "lastIndex", Value::Num(m[0].unwrap().1 as f64), false); } match_array(rt, &cs, &m, &re) }
        None => { if re.global || re.sticky { rt.define(o, "lastIndex", Value::Num(0.0), false); } Ok(Value::Null) }
    }
}

fn install_regexp(rt: &mut Rt) {
    let (_, rp) = ctor(rt, "RegExp", |rt, _, a, _| {
        let (src, fl) = match regex_of(rt, &arg(a, 0)) { Some((_, r)) => (r.source.clone(), r.flags.clone()), None => (match arg(a, 0) { Value::Undef => "(?:)".into(), v => rt.to_str(&v)?.to_string() }, String::new()) };
        let fl = match arg(a, 1) { Value::Undef => fl, v => rt.to_str(&v)?.to_string() };
        new_regexp(rt, &src, &fl)
    }, 2, None);
    rt.protos.regexp = Some(rp);
    rt.method(rp, "exec", regexp_exec, 1);
    rt.method(rp, "test", |rt, this, a, d| { let r = regexp_exec(rt, this, a, d)?; Ok(Value::Bool(!matches!(r, Value::Null))) }, 1);
    rt.method(rp, "toString", |rt, this, _, _| { let Some((_, re)) = regex_of(rt, &this) else { return ok_str("/(?:)/") }; ok_str(&format!("/{}/{}", re.source, re.flags)) }, 0);
    rt.getter(rp, "source", |rt, this, _, _| Ok(regex_of(rt, &this).map_or(Value::str("(?:)"), |(_, r)| Value::str(&r.source))));
    rt.getter(rp, "flags", |rt, this, _, _| Ok(regex_of(rt, &this).map_or(Value::str(""), |(_, r)| Value::str(&r.flags))));
    rt.getter(rp, "global", |rt, this, _, _| Ok(Value::Bool(regex_of(rt, &this).is_some_and(|(_, r)| r.global))));
    rt.getter(rp, "ignoreCase", |rt, this, _, _| Ok(Value::Bool(regex_of(rt, &this).is_some_and(|(_, r)| r.icase))));
    rt.getter(rp, "multiline", |rt, this, _, _| Ok(Value::Bool(regex_of(rt, &this).is_some_and(|(_, r)| r.multiline))));
}

// ───────────────────────── Date ─────────────────────────

const MS_DAY: f64 = 86_400_000.0;
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
pub fn make_time(y: f64, mo: f64, d: f64, h: f64, mi: f64, s: f64, ms: f64) -> f64 {
    if ![y, mo, d, h, mi, s, ms].iter().all(|x| x.is_finite()) { return f64::NAN; }
    let ym = y + libm::floor(mo / 12.0);
    let mn = libm::fmod(mo, 12.0); let mn = if mn < 0.0 { mn + 12.0 } else { mn };
    let days = days_from_civil(ym as i64, mn as i64 + 1, 1) as f64 + d - 1.0;
    days * MS_DAY + h * 3_600_000.0 + mi * 60_000.0 + s * 1000.0 + ms
}
/// Partes de um instante (já no fuso local): ano, mês 0-11, dia, hora, min, s, ms, dia da semana.
pub fn parts(t: f64) -> [i64; 8] {
    let days = libm::floor(t / MS_DAY) as i64;
    let ms_in = (t - days as f64 * MS_DAY) as i64;
    let (y, m, d) = civil_from_days(days);
    [y, m - 1, d, ms_in / 3_600_000, ms_in / 60_000 % 60, ms_in / 1000 % 60, ms_in % 1000, (days + 4).rem_euclid(7)]
}
fn this_time(rt: &mut Rt, this: &Value) -> Res<f64> { match this { Value::Obj(o) => if let Kind::Date(t) = rt.obj(*o).kind { Ok(t) } else { rt.type_err("não é uma Date") }, _ => rt.type_err("não é uma Date") } }
fn local(rt: &Rt, t: f64) -> f64 { t + rt.host.tz_offset_min as f64 * 60_000.0 }
pub fn parse_date(s: &str) -> f64 {
    // ISO 8601: AAAA-MM-DD[THH:MM[:SS[.mmm]]][Z|±HH:MM]
    let b = s.trim();
    let num = |a: usize, n: usize| -> Option<f64> { b.get(a..a + n).and_then(|x| x.parse::<f64>().ok()) };
    let (Some(y), m, d) = (num(0, 4), num(5, 2).unwrap_or(1.0), num(8, 2).unwrap_or(1.0)) else { return f64::NAN };
    let (mut h, mut mi, mut sec, mut ms) = (0.0, 0.0, 0.0, 0.0);
    let mut off = 0.0;
    if b.len() > 10 && matches!(b.as_bytes()[10], b'T' | b' ') {
        h = num(11, 2).unwrap_or(0.0); mi = num(14, 2).unwrap_or(0.0); sec = num(17, 2).unwrap_or(0.0);
        if b.get(19..20) == Some(".") { ms = num(20, 3).unwrap_or(0.0); }
        if let Some(p) = b[11..].rfind(['+', '-']).map(|p| p + 11) { let sign = if b.as_bytes()[p] == b'-' { -1.0 } else { 1.0 }; off = sign * (num(p + 1, 2).unwrap_or(0.0) * 60.0 + num(p + 4, 2).unwrap_or(0.0)); }
    }
    make_time(y, m - 1.0, d, h, mi, sec, ms) - off * 60_000.0
}
pub fn iso(t: f64) -> String { let p = parts(t); format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", p[0], p[1] + 1, p[2], p[3], p[4], p[5], p[6]) }

fn install_date(rt: &mut Rt) {
    let (c, dp) = ctor(rt, "Date", |rt, this, a, _| {
        let now = rt.host.epoch_ms as f64;
        let is_new = matches!(&this, Value::Obj(o) if rt.obj(*o).proto == rt.protos.date && matches!(rt.obj(*o).kind, Kind::Plain));
        if !is_new { return ok_str(&iso(now)); }
        let t = match a.len() {
            0 => now,
            1 => match &a[0] { Value::Str(s) => parse_date(s), v => { if let Value::Obj(o) = v { if let Kind::Date(t) = rt.obj(*o).kind { t } else { let n = rt.to_number(v)?; n } } else { rt.to_number(v)? } } },
            _ => { let mut f = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]; for (i, x) in f.iter_mut().enumerate().take(a.len().min(7)) { *x = num(rt, a, i)?; } let t = make_time(f[0], f[1], f[2], f[3], f[4], f[5], f[6]); t - rt.host.tz_offset_min as f64 * 60_000.0 }
        };
        if let Value::Obj(o) = &this { rt.obj_mut(*o).kind = Kind::Date(t); }
        Ok(this)
    }, 7, None);
    rt.protos.date = Some(dp);
    rt.method(c, "now", |rt, _, _, _| Ok(Value::Num(rt.host.epoch_ms as f64)), 0);
    rt.method(c, "parse", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; Ok(Value::Num(parse_date(&s))) }, 1);
    rt.method(c, "UTC", |rt, _, a, _| { let mut f = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]; for (i, x) in f.iter_mut().enumerate().take(a.len().min(7)) { *x = num(rt, a, i)?; } Ok(Value::Num(make_time(f[0], f[1], f[2], f[3], f[4], f[5], f[6]))) }, 7);
    rt.method(dp, "getTime", |rt, this, _, _| Ok(Value::Num(this_time(rt, &this)?)), 0);
    rt.method(dp, "valueOf", |rt, this, _, _| Ok(Value::Num(this_time(rt, &this)?)), 0);
    rt.method(dp, "getTimezoneOffset", |rt, _, _, _| Ok(Value::Num(-(rt.host.tz_offset_min as f64))), 0);
    macro_rules! part { ($name:expr, $utc:expr, $i:expr) => { rt.method(dp, $name, |rt, this, _, _| { let t = this_time(rt, &this)?; if t.is_nan() { return Ok(Value::Num(f64::NAN)); } let lt = if $utc { t } else { local(rt, t) }; Ok(Value::Num(parts(lt)[$i] as f64)) }, 0); } }
    part!("getFullYear", false, 0); part!("getMonth", false, 1); part!("getDate", false, 2); part!("getHours", false, 3); part!("getMinutes", false, 4); part!("getSeconds", false, 5); part!("getMilliseconds", false, 6); part!("getDay", false, 7);
    part!("getUTCFullYear", true, 0); part!("getUTCMonth", true, 1); part!("getUTCDate", true, 2); part!("getUTCHours", true, 3); part!("getUTCMinutes", true, 4); part!("getUTCSeconds", true, 5); part!("getUTCMilliseconds", true, 6); part!("getUTCDay", true, 7);
    rt.method(dp, "getYear", |rt, this, _, _| { let t = this_time(rt, &this)?; Ok(Value::Num(parts(local(rt, t))[0] as f64 - 1900.0)) }, 0);
    rt.method(dp, "setTime", |rt, this, a, _| { let t = num(rt, a, 0)?; if let Value::Obj(o) = &this { rt.obj_mut(*o).kind = Kind::Date(t); } Ok(Value::Num(t)) }, 1);
    macro_rules! setp { ($name:expr, $i:expr) => { setp!($name, $i, false); }; ($name:expr, $i:expr, $utc:expr) => { rt.method(dp, $name, |rt, this, a, _| {
        let t = this_time(rt, &this)?;
        let off = if $utc { 0.0 } else { rt.host.tz_offset_min as f64 * 60_000.0 };
        let p = parts(t + off);
        let mut f: [f64; 7] = [p[0] as f64, p[1] as f64, p[2] as f64, p[3] as f64, p[4] as f64, p[5] as f64, p[6] as f64];
        for (k, x) in a.iter().enumerate().take(7 - $i) { f[$i + k] = rt.to_number(x)?; }
        let nt = make_time(f[0], f[1], f[2], f[3], f[4], f[5], f[6]) - off;
        if let Value::Obj(o) = &this { rt.obj_mut(*o).kind = Kind::Date(nt); }
        Ok(Value::Num(nt))
    }, 1); } }
    setp!("setFullYear", 0); setp!("setMonth", 1); setp!("setDate", 2); setp!("setHours", 3); setp!("setMinutes", 4); setp!("setSeconds", 5); setp!("setMilliseconds", 6);
    // C29: os setters em UTC (o moment.js usa no modo `utc()`)
    setp!("setUTCFullYear", 0, true); setp!("setUTCMonth", 1, true); setp!("setUTCDate", 2, true); setp!("setUTCHours", 3, true); setp!("setUTCMinutes", 4, true); setp!("setUTCSeconds", 5, true); setp!("setUTCMilliseconds", 6, true);
    rt.method(dp, "toISOString", |rt, this, _, _| { let t = this_time(rt, &this)?; if t.is_nan() { return rt.range_err("data inválida"); } ok_str(&iso(t)) }, 0);
    rt.method(dp, "toJSON", |rt, this, _, _| { let t = this_time(rt, &this)?; if t.is_nan() { return Ok(Value::Null); } ok_str(&iso(t)) }, 0);
    const DIAS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MESES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    rt.method(dp, "toString", |rt, this, _, _| { let t = this_time(rt, &this)?; if t.is_nan() { return ok_str("Invalid Date"); } let p = parts(local(rt, t)); let o = rt.host.tz_offset_min; ok_str(&format!("{} {} {:02} {} {:02}:{:02}:{:02} GMT{}{:02}{:02}", DIAS[p[7] as usize], MESES[p[1] as usize], p[2], p[0], p[3], p[4], p[5], if o < 0 { '-' } else { '+' }, o.abs() / 60, o.abs() % 60)) }, 0);
    rt.method(dp, "toDateString", |rt, this, _, _| { let t = this_time(rt, &this)?; let p = parts(local(rt, t)); ok_str(&format!("{} {} {:02} {}", DIAS[p[7] as usize], MESES[p[1] as usize], p[2], p[0])) }, 0);
    rt.method(dp, "toTimeString", |rt, this, _, _| { let t = this_time(rt, &this)?; let p = parts(local(rt, t)); ok_str(&format!("{:02}:{:02}:{:02}", p[3], p[4], p[5])) }, 0);
    rt.method(dp, "toUTCString", |rt, this, _, _| { let t = this_time(rt, &this)?; let p = parts(t); ok_str(&format!("{}, {:02} {} {} {:02}:{:02}:{:02} GMT", DIAS[p[7] as usize], p[2], MESES[p[1] as usize], p[0], p[3], p[4], p[5])) }, 0);
    rt.method(dp, "toLocaleDateString", |rt, this, _, _| { let t = this_time(rt, &this)?; let p = parts(local(rt, t)); ok_str(&format!("{:02}/{:02}/{}", p[2], p[1] + 1, p[0])) }, 0);
    rt.method(dp, "toLocaleTimeString", |rt, this, _, _| { let t = this_time(rt, &this)?; let p = parts(local(rt, t)); ok_str(&format!("{:02}:{:02}:{:02}", p[3], p[4], p[5])) }, 0);
    rt.method(dp, "toLocaleString", |rt, this, _, _| { let t = this_time(rt, &this)?; let p = parts(local(rt, t)); ok_str(&format!("{:02}/{:02}/{}, {:02}:{:02}:{:02}", p[2], p[1] + 1, p[0], p[3], p[4], p[5])) }, 0);
}

// ───────────────────────── Map, Set ─────────────────────────

fn same_value_zero(a: &Value, b: &Value) -> bool { a == b || matches!((a, b), (Value::Num(x), Value::Num(y)) if x.is_nan() && y.is_nan()) }

fn install_collections(rt: &mut Rt) {
    let it = rt.sym_iterator.clone();
    for name in ["Map", "WeakMap"] {
        let (_, mp) = ctor(rt, name, |rt, this, a, _| {
            let Value::Obj(o) = this else { return rt.type_err("Map precisa de 'new'") };
            rt.obj_mut(o).kind = Kind::Map(Vec::new());
            if !arg(a, 0).is_nullish() { for e in rt.iterate(&arg(a, 0))? { let k = rt.get(&e, "0")?; let v = rt.get(&e, "1")?; map_set(rt, o, k, v); } }
            Ok(this)
        }, 0, None);
        if name == "Map" { rt.protos.map = Some(mp); }
        rt.method(mp, "get", |rt, this, a, _| { let k = arg(a, 0); Ok(match this { Value::Obj(o) => if let Kind::Map(m) = &rt.obj(o).kind { m.iter().find(|(x, _)| same_value_zero(x, &k)).map(|x| x.1.clone()).unwrap_or(Value::Undef) } else { Value::Undef }, _ => Value::Undef }) }, 1);
        rt.method(mp, "set", |rt, this, a, _| { if let Value::Obj(o) = this { map_set(rt, o, arg(a, 0), arg(a, 1)); } Ok(this) }, 2);
        rt.method(mp, "has", |rt, this, a, _| { let k = arg(a, 0); Ok(Value::Bool(match this { Value::Obj(o) => matches!(&rt.obj(o).kind, Kind::Map(m) if m.iter().any(|(x, _)| same_value_zero(x, &k))), _ => false })) }, 1);
        rt.method(mp, "delete", |rt, this, a, _| { let k = arg(a, 0); if let Value::Obj(o) = this { if let Kind::Map(m) = &mut rt.obj_mut(o).kind { if let Some(i) = m.iter().position(|(x, _)| same_value_zero(x, &k)) { m.remove(i); return Ok(Value::Bool(true)); } } } Ok(Value::Bool(false)) }, 1);
        rt.method(mp, "clear", |rt, this, _, _| { if let Value::Obj(o) = this { if let Kind::Map(m) = &mut rt.obj_mut(o).kind { m.clear(); } } Ok(Value::Undef) }, 0);
        rt.getter(mp, "size", |rt, this, _, _| Ok(Value::Num(match this { Value::Obj(o) => if let Kind::Map(m) = &rt.obj(o).kind { m.len() as f64 } else { 0.0 }, _ => 0.0 })));
        rt.method(mp, "forEach", |rt, this, a, _| { let f = arg(a, 0); let items = match &this { Value::Obj(o) => if let Kind::Map(m) = &rt.obj(*o).kind { m.clone() } else { Vec::new() }, _ => Vec::new() }; for (k, v) in items { rt.call(&f, arg(a, 1), &[v, k, this.clone()])?; } Ok(Value::Undef) }, 1);
        rt.method(mp, "keys", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 1), "Map Iterator")?)) }, 0);
        rt.method(mp, "values", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 0), "Map Iterator")?)) }, 0);
        let entries = rt.native("entries", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 2), "Map Iterator")?)) }, 0);
        rt.define(mp, "entries", Value::Obj(entries), false);
        if let Value::Sym(k) = &it { rt.obj_mut(mp).props.set(k.clone(), PVal::Data(Value::Obj(entries)), false); }
    }
    for name in ["Set", "WeakSet"] {
        let (_, sp) = ctor(rt, name, |rt, this, a, _| {
            let Value::Obj(o) = this else { return rt.type_err("Set precisa de 'new'") };
            rt.obj_mut(o).kind = Kind::Set(Vec::new());
            if !arg(a, 0).is_nullish() { for v in rt.iterate(&arg(a, 0))? { set_add(rt, o, v); } }
            Ok(this)
        }, 0, None);
        if name == "Set" { rt.protos.set = Some(sp); }
        rt.method(sp, "add", |rt, this, a, _| { if let Value::Obj(o) = this { set_add(rt, o, arg(a, 0)); } Ok(this) }, 1);
        rt.method(sp, "has", |rt, this, a, _| { let k = arg(a, 0); Ok(Value::Bool(match this { Value::Obj(o) => matches!(&rt.obj(o).kind, Kind::Set(s) if s.iter().any(|x| same_value_zero(x, &k))), _ => false })) }, 1);
        rt.method(sp, "delete", |rt, this, a, _| { let k = arg(a, 0); if let Value::Obj(o) = this { if let Kind::Set(s) = &mut rt.obj_mut(o).kind { if let Some(i) = s.iter().position(|x| same_value_zero(x, &k)) { s.remove(i); return Ok(Value::Bool(true)); } } } Ok(Value::Bool(false)) }, 1);
        rt.method(sp, "clear", |rt, this, _, _| { if let Value::Obj(o) = this { if let Kind::Set(s) = &mut rt.obj_mut(o).kind { s.clear(); } } Ok(Value::Undef) }, 0);
        rt.getter(sp, "size", |rt, this, _, _| Ok(Value::Num(match this { Value::Obj(o) => if let Kind::Set(s) = &rt.obj(o).kind { s.len() as f64 } else { 0.0 }, _ => 0.0 })));
        rt.method(sp, "forEach", |rt, this, a, _| { let f = arg(a, 0); let items = match &this { Value::Obj(o) => if let Kind::Set(s) = &rt.obj(*o).kind { s.clone() } else { Vec::new() }, _ => Vec::new() }; for v in items { rt.call(&f, arg(a, 1), &[v.clone(), v, this.clone()])?; } Ok(Value::Undef) }, 1);
        let values = rt.native("values", |rt, this, _, _| { let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 0), "Set Iterator")?)) }, 0);
        rt.define(sp, "values", Value::Obj(values), false);
        rt.define(sp, "keys", Value::Obj(values), false);
        if let Value::Sym(k) = &it { rt.obj_mut(sp).props.set(k.clone(), PVal::Data(Value::Obj(values)), false); }
    }
}
fn map_set(rt: &mut Rt, o: Oid, k: Value, v: Value) {
    if let Kind::Map(m) = &mut rt.obj_mut(o).kind { match m.iter_mut().find(|(x, _)| same_value_zero(x, &k)) { Some(e) => e.1 = v, None => m.push((k, v)) } }
}
fn set_add(rt: &mut Rt, o: Oid, v: Value) {
    if let Kind::Set(s) = &mut rt.obj_mut(o).kind { if !s.iter().any(|x| same_value_zero(x, &v)) { s.push(v); } }
}

// ───────────────────────── Promise ─────────────────────────

pub(crate) fn promise_new(rt: &mut Rt) -> Res<Oid> { let p = rt.protos.promise; rt.new_obj_proto(p, Kind::Promise(PromiseState::Pending(Vec::new())), "Promise") }

/// Funções resolve/reject ligadas à promessa `p` (o 2º elemento dos dados marca "já usada").
fn resolvers(rt: &mut Rt, p: Oid) -> Res<(Value, Value)> {
    let flag = rt.new_array(vec![Value::Obj(p), Value::Bool(false)])?;
    let res = rt.native_data("resolve", |rt, _, a, d| { if take_flag(rt, d) { if let Some(Value::Obj(p)) = flag_target(rt, d) { resolve_promise(rt, p, arg(a, 0))?; } } Ok(Value::Undef) }, flag.clone())?;
    let rej = rt.native_data("reject", |rt, _, a, d| { if take_flag(rt, d) { if let Some(Value::Obj(p)) = flag_target(rt, d) { settle(rt, p, false, arg(a, 0)); } } Ok(Value::Undef) }, flag)?;
    Ok((res, rej))
}
fn take_flag(rt: &mut Rt, d: &Value) -> bool {
    if let Value::Obj(o) = d { if let Kind::Array(a) = &mut rt.obj_mut(*o).kind { if matches!(a.get(1), Some(Value::Bool(true))) { return false; } if a.len() > 1 { a[1] = Value::Bool(true); } return true; } }
    false
}
fn flag_target(rt: &Rt, d: &Value) -> Option<Value> { if let Value::Obj(o) = d { if let Kind::Array(a) = &rt.obj(*o).kind { return a.first().cloned(); } } None }

pub(crate) fn resolve_promise(rt: &mut Rt, p: Oid, v: Value) -> Res<()> {
    if v == Value::Obj(p) { let e = rt.error_obj(rt.protos.type_error, "promessa resolvida com ela mesma"); settle(rt, p, false, e); return Ok(()); }
    if let Value::Obj(vo) = &v {
        let then = match rt.get(&v, "then") { Ok(t) => t, Err(Ctl::Throw(e)) => { settle(rt, p, false, e); return Ok(()); } Err(e) => return Err(e) };
        if rt.is_callable(&then) {
            let _ = vo;
            let (res, rej) = resolvers(rt, p)?;
            // como microtarefa: then.call(v, resolve, reject)
            let job_data = rt.new_array(vec![then, v.clone(), res, rej])?;
            let job = rt.native_data("thenable", |rt, _, _, d| { let items = match d { Value::Obj(o) => if let Kind::Array(a) = &rt.obj(*o).kind { a.clone() } else { Vec::new() }, _ => Vec::new() }; if items.len() == 4 { if let Err(Ctl::Throw(e)) = rt.call(&items[0], items[1].clone(), &[items[2].clone(), items[3].clone()]) { let _ = rt.call(&items[3], Value::Undef, &[e]); } } Ok(Value::Undef) }, job_data)?;
            rt.jobs.push((job, Value::Undef));
            return Ok(());
        }
    }
    settle(rt, p, true, v);
    Ok(())
}

pub(crate) fn settle(rt: &mut Rt, p: Oid, ok: bool, v: Value) {
    let reactions = match &mut rt.obj_mut(p).kind {
        Kind::Promise(st @ PromiseState::Pending(_)) => { let PromiseState::Pending(r) = core::mem::replace(st, if ok { PromiseState::Fulfilled(v.clone()) } else { PromiseState::Rejected(v.clone()) }) else { return }; r }
        _ => return,
    };
    for (onf, onr, child) in reactions { schedule_reaction(rt, ok, v.clone(), onf, onr, child); }
}

fn schedule_reaction(rt: &mut Rt, ok: bool, v: Value, onf: Value, onr: Value, child: Option<Oid>) {
    let handler = if ok { onf } else { onr };
    let data = match rt.new_array(vec![handler, Value::Bool(ok), child.map(Value::Obj).unwrap_or(Value::Undef)]) { Ok(d) => d, Err(_) => return };
    let Ok(job) = rt.native_data("reaction", |rt, _, a, d| {
        let items = match d { Value::Obj(o) => if let Kind::Array(x) = &rt.obj(*o).kind { x.clone() } else { Vec::new() }, _ => Vec::new() };
        let (h, ok, child) = (items[0].clone(), items[1].truthy(), items[2].as_obj());
        let v = arg(a, 0);
        if rt.is_callable(&h) {
            match rt.call(&h, Value::Undef, &[v]) {
                Ok(r) => if let Some(c) = child { resolve_promise(rt, c, r)?; },
                Err(Ctl::Throw(e)) => if let Some(c) = child { settle(rt, c, false, e); },
                Err(e) => return Err(e),
            }
        } else if let Some(c) = child { if ok { resolve_promise(rt, c, v)?; } else { settle(rt, c, false, v); } }
        Ok(Value::Undef)
    }, data) else { return };
    rt.jobs.push((job, v));
}

pub fn promise_resolved(rt: &mut Rt, v: Value) -> Res {
    if let Value::Obj(o) = &v { if matches!(rt.obj(*o).kind, Kind::Promise(_)) { return Ok(v); } }
    let p = promise_new(rt)?;
    resolve_promise(rt, p, v)?;
    Ok(Value::Obj(p))
}
pub fn promise_rejected(rt: &mut Rt, e: Value) -> Res { let p = promise_new(rt)?; settle(rt, p, false, e); Ok(Value::Obj(p)) }

/// `await v`: esvazia as microtarefas até a promessa decidir. Promessa que depende de algo externo (timer, rede)
/// não decide aqui: o valor fica `undefined` (o interpretador não suspende funções).
pub fn await_value(rt: &mut Rt, v: Value) -> Res {
    let Value::Obj(o) = &v else { return Ok(v) };
    if !matches!(rt.obj(*o).kind, Kind::Promise(_)) {
        let then = rt.get(&v, "then")?;
        if !rt.is_callable(&then) { return Ok(v); }
        let p = promise_resolved(rt, Value::Undef)?;
        if let Value::Obj(po) = p { rt.obj_mut(po).kind = Kind::Promise(PromiseState::Pending(Vec::new())); resolve_promise(rt, po, v.clone())?; return await_value(rt, p); }
    }
    for _ in 0..10_000 {
        match rt.obj(*o).kind.clone() {
            Kind::Promise(PromiseState::Fulfilled(x)) => return Ok(x),
            Kind::Promise(PromiseState::Rejected(e)) => return Err(Ctl::Throw(e)),
            _ => {}
        }
        if rt.jobs.is_empty() { break; }
        let (f, a) = rt.jobs.remove(0);
        if let Err(e) = rt.call(&f, Value::Undef, &[a]) { if let Ctl::Abort(_) = e { return Err(e); } }
    }
    rt.console.push("aviso: await de algo que não terminou (timer/rede): seguindo com undefined".into());
    Ok(Value::Undef)
}

pub(crate) fn then_impl(rt: &mut Rt, p: Oid, onf: Value, onr: Value) -> Res {
    let child = promise_new(rt)?;
    match rt.obj(p).kind.clone() {
        Kind::Promise(PromiseState::Pending(_)) => { if let Kind::Promise(PromiseState::Pending(r)) = &mut rt.obj_mut(p).kind { r.push((onf, onr, Some(child))); } }
        Kind::Promise(PromiseState::Fulfilled(v)) => schedule_reaction(rt, true, v, onf, onr, Some(child)),
        Kind::Promise(PromiseState::Rejected(v)) => schedule_reaction(rt, false, v, onf, onr, Some(child)),
        _ => return rt.type_err("then fora de uma Promise"),
    }
    Ok(Value::Obj(child))
}

fn install_promise(rt: &mut Rt) {
    let (c, pp) = ctor(rt, "Promise", |rt, _, a, _| {
        let exec = arg(a, 0);
        if !rt.is_callable(&exec) { return rt.type_err("Promise precisa de uma função"); }
        let p = promise_new(rt)?;
        let (res, rej) = resolvers(rt, p)?;
        if let Err(Ctl::Throw(e)) = rt.call(&exec, Value::Undef, &[res, rej.clone()]) { rt.call(&rej, Value::Undef, &[e])?; }
        Ok(Value::Obj(p))
    }, 1, None);
    rt.protos.promise = Some(pp);
    rt.method(pp, "then", |rt, this, a, _| { let Value::Obj(p) = this else { return rt.type_err("then fora de uma Promise") }; then_impl(rt, p, arg(a, 0), arg(a, 1)) }, 2);
    rt.method(pp, "catch", |rt, this, a, _| { let Value::Obj(p) = this else { return rt.type_err("catch fora de uma Promise") }; then_impl(rt, p, Value::Undef, arg(a, 0)) }, 1);
    rt.method(pp, "finally", |rt, this, a, _| {
        let Value::Obj(p) = this else { return rt.type_err("finally fora de uma Promise") };
        let f = arg(a, 0);
        let pass = rt.native_data("finally", |rt, _, a, d| { if rt.is_callable(d) { rt.call(d, Value::Undef, &[])?; } Ok(arg(a, 0)) }, f.clone())?;
        let thr = rt.native_data("finally", |rt, _, a, d| { if rt.is_callable(d) { rt.call(d, Value::Undef, &[])?; } Err(Ctl::Throw(arg(a, 0))) }, f)?;
        then_impl(rt, p, pass, thr)
    }, 1);
    rt.method(c, "resolve", |rt, _, a, _| promise_resolved(rt, arg(a, 0)), 1);
    rt.method(c, "reject", |rt, _, a, _| promise_rejected(rt, arg(a, 0)), 1);
    rt.method(c, "all", |rt, _, a, _| combinator(rt, &arg(a, 0), 0), 1);
    rt.method(c, "allSettled", |rt, _, a, _| combinator(rt, &arg(a, 0), 1), 1);
    rt.method(c, "race", |rt, _, a, _| {
        let p = promise_new(rt)?;
        let (res, rej) = resolvers(rt, p)?;
        for x in rt.iterate(&arg(a, 0))? { let xp = promise_resolved(rt, x)?; if let Value::Obj(xo) = xp { then_impl(rt, xo, res.clone(), rej.clone())?; } }
        Ok(Value::Obj(p))
    }, 1);
    rt.method(c, "any", |rt, _, a, _| combinator(rt, &arg(a, 0), 2), 1);
}

/// Promise.all (0), allSettled (1), any (2).
fn combinator(rt: &mut Rt, items: &Value, mode: u8) -> Res {
    let p = promise_new(rt)?;
    let list = rt.iterate(items)?;
    let n = list.len();
    let results = rt.new_array(vec![Value::Undef; n])?;
    // estado compartilhado: [promessa, resultados, faltam, modo]
    let state = rt.new_array(vec![Value::Obj(p), results, Value::Num(n as f64), Value::Num(mode as f64)])?;
    if n == 0 { if mode == 2 { let e = rt.error_obj(rt.protos.error, "nenhuma promessa"); settle(rt, p, false, e); } else { let r = rt.new_array(Vec::new())?; settle(rt, p, true, r); } return Ok(Value::Obj(p)); }
    for (i, x) in list.into_iter().enumerate() {
        let xp = promise_resolved(rt, x)?;
        let Value::Obj(xo) = xp else { continue };
        let d_ok = rt.new_array(vec![state.clone(), Value::Num(i as f64), Value::Bool(true)])?;
        let d_err = rt.new_array(vec![state.clone(), Value::Num(i as f64), Value::Bool(false)])?;
        let on = |rt: &mut Rt, _: Value, a: &[Value], d: &Value| -> Res {
            let it = match d { Value::Obj(o) => if let Kind::Array(x) = &rt.obj(*o).kind { x.clone() } else { return Ok(Value::Undef) }, _ => return Ok(Value::Undef) };
            let (st, i, ok) = (it[0].clone(), match it[1] { Value::Num(n) => n as usize, _ => 0 }, it[2].truthy());
            let s = match &st { Value::Obj(o) => if let Kind::Array(x) = &rt.obj(*o).kind { x.clone() } else { return Ok(Value::Undef) }, _ => return Ok(Value::Undef) };
            let (Value::Obj(p), results, Value::Num(left), Value::Num(mode)) = (s[0].clone(), s[1].clone(), s[2].clone(), s[3].clone()) else { return Ok(Value::Undef) };
            let v = arg(a, 0);
            match (mode as u8, ok) {
                (0, false) => { settle(rt, p, false, v); return Ok(Value::Undef); }
                (2, true) => { resolve_promise(rt, p, v)?; return Ok(Value::Undef); }
                (1, _) => { let o = rt.new_object()?; rt.define(o, "status", Value::str(if ok { "fulfilled" } else { "rejected" }), true); rt.define(o, if ok { "value" } else { "reason" }, v, true); rt.put(&results, &format!("{i}"), Value::Obj(o))?; }
                _ => { rt.put(&results, &format!("{i}"), v)?; }
            }
            let left = left - 1.0;
            rt.put(&st, "2", Value::Num(left))?;
            if left <= 0.0 { if mode as u8 == 2 { let e = rt.error_obj(rt.protos.error, "todas as promessas falharam"); settle(rt, p, false, e); } else { settle(rt, p, true, results); } }
            Ok(Value::Undef)
        };
        let f_ok = rt.native_data("", on, d_ok)?;
        let f_err = rt.native_data("", on, d_err)?;
        then_impl(rt, xo, f_ok, f_err)?;
    }
    Ok(Value::Obj(p))
}

// ───────────────────────── globais ─────────────────────────

const URI_KEEP: &str = "-_.!~*'()";
const URI_RESERVED: &str = ";/?:@&=+$,#";
fn uri_encode(s: &str, keep_reserved: bool) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || URI_KEEP.contains(c) || (keep_reserved && URI_RESERVED.contains(c)) { out.push(c); }
        else { let mut b = [0u8; 4]; for x in c.encode_utf8(&mut b).bytes() { out.push_str(&format!("%{:02X}", x)); } }
    }
    out
}
fn uri_decode(s: &str, keep_reserved: bool) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = core::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            let v = u8::from_str_radix(h, 16).ok()?;
            if keep_reserved && v < 0x80 && URI_RESERVED.contains(v as char) { out.extend_from_slice(&b[i..i + 3]); } else { out.push(v); }
            i += 3;
        } else { out.push(b[i]); i += 1; }
    }
    String::from_utf8(out).ok()
}

fn install_globals(rt: &mut Rt) {
    let g = rt.global;
    rt.define(g, "NaN", Value::Num(f64::NAN), false);
    rt.define(g, "Infinity", Value::Num(f64::INFINITY), false);
    rt.define(g, "undefined", Value::Undef, false);
    rt.method(g, "parseInt", |rt, _, a, _| {
        let s = s_arg(rt, a, 0)?;
        let t = s.trim_start();
        let (neg, mut t) = match t.as_bytes().first() { Some(b'-') => (true, &t[1..]), Some(b'+') => (false, &t[1..]), _ => (false, t) };
        let mut radix = match arg(a, 1) { Value::Undef => 0, v => to_int32(rt.to_number(&v)?) };
        if radix == 0 { radix = 10; if t.len() > 1 && (t.starts_with("0x") || t.starts_with("0X")) { radix = 16; t = &t[2..]; } }
        else if radix == 16 && (t.starts_with("0x") || t.starts_with("0X")) { t = &t[2..]; }
        if !(2..=36).contains(&radix) { return Ok(Value::Num(f64::NAN)); }
        let mut v = 0f64;
        let mut any = false;
        for c in t.chars() { match c.to_digit(radix as u32) { Some(d) => { v = v * radix as f64 + d as f64; any = true; } None => break } }
        Ok(Value::Num(if !any { f64::NAN } else if neg { -v } else { v }))
    }, 2);
    rt.method(g, "parseFloat", |rt, _, a, _| {
        let s = s_arg(rt, a, 0)?;
        let t = s.trim_start();
        if t.starts_with("Infinity") || t.starts_with("+Infinity") { return Ok(Value::Num(f64::INFINITY)); }
        if t.starts_with("-Infinity") { return Ok(Value::Num(f64::NEG_INFINITY)); }
        let b = t.as_bytes();
        let mut i = 0;
        if i < b.len() && matches!(b[i], b'+' | b'-') { i += 1; }
        let mut dot = false; let mut digits = false;
        while i < b.len() { if b[i].is_ascii_digit() { digits = true; i += 1; } else if b[i] == b'.' && !dot { dot = true; i += 1; } else { break; } }
        if digits && i < b.len() && (b[i] | 0x20) == b'e' { let mut j = i + 1; if j < b.len() && matches!(b[j], b'+' | b'-') { j += 1; } if j < b.len() && b[j].is_ascii_digit() { while j < b.len() && b[j].is_ascii_digit() { j += 1; } i = j; } }
        Ok(Value::Num(if digits { t[..i].parse().unwrap_or(f64::NAN) } else { f64::NAN }))
    }, 1);
    rt.method(g, "isNaN", |rt, _, a, _| Ok(Value::Bool(num(rt, a, 0)?.is_nan())), 1);
    rt.method(g, "isFinite", |rt, _, a, _| Ok(Value::Bool(num(rt, a, 0)?.is_finite())), 1);
    rt.method(g, "encodeURIComponent", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; ok_str(&uri_encode(&s, false)) }, 1);
    rt.method(g, "encodeURI", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; ok_str(&uri_encode(&s, true)) }, 1);
    rt.method(g, "decodeURIComponent", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; match uri_decode(&s, false) { Some(d) => ok_str(&d), None => { let p = rt.protos.error; rt.throw(p, "URI malformada") } } }, 1);
    rt.method(g, "decodeURI", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; match uri_decode(&s, true) { Some(d) => ok_str(&d), None => { let p = rt.protos.error; rt.throw(p, "URI malformada") } } }, 1);
    rt.method(g, "escape", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; ok_str(&uri_encode(&s, false)) }, 1);
    rt.method(g, "unescape", |rt, _, a, _| { let s = s_arg(rt, a, 0)?; ok_str(&uri_decode(&s, false).unwrap_or_else(|| s.to_string())) }, 1);
    rt.method(g, "queueMicrotask", |rt, _, a, _| { let f = arg(a, 0); if rt.is_callable(&f) { rt.jobs.push((f, Value::Undef)); } Ok(Value::Undef) }, 1);
    fn add_timer(rt: &mut Rt, a: &[Value], every: bool) -> Res {
        let f = arg(a, 0);
        let ms = match arg(a, 1) { Value::Undef => 0.0, v => rt.to_number(&v)?.max(0.0) };
        let ms = if ms.is_nan() { 0 } else { ms.min(2_147_483_647.0) as u64 };
        if rt.timers.len() >= 2000 { return Ok(Value::Num(0.0)); }
        let id = rt.next_timer;
        rt.next_timer += 1;
        let due = rt.now_ms + ms;
        rt.timers.push(Timer { id, due, every: if every { Some(ms.max(10)) } else { None }, func: f, args: a.get(2..).map(|x| x.to_vec()).unwrap_or_default() });
        Ok(Value::Num(id as f64))
    }
    rt.method(g, "setTimeout", |rt, _, a, _| add_timer(rt, a, false), 2);
    rt.method(g, "setInterval", |rt, _, a, _| add_timer(rt, a, true), 2);
    // C24 (N2½): não é mais um timer de 16 ms; o navegador chama `Page::frame` a cada quadro do Compasso, com a hora
    // em que o quadro vai aparecer na tela (a mesma das animações do sistema)
    rt.method(g, "requestAnimationFrame", |rt, _, a, _| {
        let f = arg(a, 0);
        if !rt.is_callable(&f) { return rt.type_err("requestAnimationFrame: o argumento não é uma função"); }
        if rt.raf.len() >= 2000 { return Ok(Value::Num(0.0)); }
        let id = rt.next_timer;
        rt.next_timer += 1;
        rt.raf.push((id, f));
        Ok(Value::Num(id as f64))
    }, 1);
    rt.method(g, "requestIdleCallback", |rt, _, a, _| add_timer(rt, &[arg(a, 0), Value::Num(50.0)], false), 1);
    fn clear(rt: &mut Rt, a: &[Value]) -> Res { if let Value::Num(n) = arg(a, 0) { rt.timers.retain(|t| t.id != n as u32); rt.raf.retain(|r| r.0 != n as u32); if rt.in_frame && rt.raf_dead.len() < 2000 { rt.raf_dead.push(n as u32); } } Ok(Value::Undef) }
    rt.method(g, "clearTimeout", |rt, _, a, _| clear(rt, a), 1);
    rt.method(g, "clearInterval", |rt, _, a, _| clear(rt, a), 1);
    rt.method(g, "cancelAnimationFrame", |rt, _, a, _| clear(rt, a), 1);
    rt.method(g, "cancelIdleCallback", |rt, _, a, _| clear(rt, a), 1);
    let console = rt.new_object().unwrap();
    rt.define(g, "console", Value::Obj(console), false);
    fn log(rt: &mut Rt, a: &[Value], level: &str) -> Res {
        let mut s = String::from(level);
        for (i, v) in a.iter().enumerate() {
            if i > 0 || !level.is_empty() { s.push(' '); }
            let t = match v { Value::Str(x) => x.to_string(), Value::Obj(_) if !rt.is_callable(v) => { let mut out = String::new(); let mut st = Vec::new(); if json_str(rt, v, &Value::Undef, "", "", &mut out, &mut st, Rc::from("")).unwrap_or(false) && out.len() < 400 { out } else { rt.to_string_lossy(v) } } _ => rt.to_string_lossy(v) };
            s.push_str(&t);
        }
        if rt.console.len() < 500 { rt.console.push(s); }
        Ok(Value::Undef)
    }
    rt.method(console, "log", |rt, _, a, _| log(rt, a, ""), 0);
    rt.method(console, "info", |rt, _, a, _| log(rt, a, ""), 0);
    rt.method(console, "debug", |rt, _, a, _| log(rt, a, ""), 0);
    rt.method(console, "warn", |rt, _, a, _| log(rt, a, "[aviso]"), 0);
    rt.method(console, "error", |rt, _, a, _| log(rt, a, "[erro]"), 0);
    for n in ["group", "groupEnd", "groupCollapsed", "time", "timeEnd", "table", "trace", "assert", "count", "dir", "clear"] { rt.method(console, n, |_, _, _, _| Ok(Value::Undef), 0); }
}

#[allow(dead_code)]
fn unused_to_string(v: f64) -> String { v.to_string() }

// ───────────────────────── Proxy e Reflect ─────────────────────────

fn install_proxy_reflect(rt: &mut Rt) {
    fn make(rt: &mut Rt, t: Value, h: Value) -> Res {
        let (Value::Obj(to), Value::Obj(_)) = (&t, &h) else { return rt.type_err("Proxy precisa de alvo e manipulador objetos") };
        let proto = rt.obj(*to).proto;
        let class = if rt.is_array(&t) { "Array" } else { "Object" };
        Ok(Value::Obj(rt.new_obj_proto(proto, Kind::Proxy(t, h), class)?))
    }
    let (c, _) = ctor(rt, "Proxy", |rt, _, a, _| make(rt, arg(a, 0), arg(a, 1)), 2, None);
    rt.method(c, "revocable", |rt, _, a, _| {
        let p = make(rt, arg(a, 0), arg(a, 1))?;
        let o = rt.new_object()?;
        rt.define(o, "proxy", p.clone(), true);
        // C29: revogar de verdade: toda operação no Proxy depois disso é TypeError
        let rv = rt.native_data("revoke", |rt, _, _, d| { if let Value::Obj(po) = d { if matches!(rt.obj(*po).kind, Kind::Proxy(..)) { rt.obj_mut(*po).kind = Kind::Proxy(Value::Null, Value::Null); } } Ok(Value::Undef) }, p)?;
        rt.define(o, "revoke", rv, true);
        Ok(Value::Obj(o))
    }, 2);
    let r = rt.new_object().expect("Reflect");
    let g = rt.global;
    rt.define(g, "Reflect", Value::Obj(r), false);
    fn target(rt: &mut Rt, a: &[Value], name: &str) -> Res<Oid> {
        match arg(a, 0) { Value::Obj(o) => Ok(o), _ => rt.type_err(&format!("Reflect.{name} precisa de um objeto")) }
    }
    rt.method(r, "get", |rt, _, a, _| { let o = target(rt, a, "get")?; let k = rt.key_of(&arg(a, 1))?; let this = if a.len() > 2 { arg(a, 2) } else { Value::Obj(o) }; rt.get_with_this(&Value::Obj(o), &k, &this) }, 2);
    rt.method(r, "set", |rt, _, a, _| {
        let o = target(rt, a, "set")?;
        let k = rt.key_of(&arg(a, 1))?;
        let recv = if a.len() > 3 { arg(a, 3) } else { Value::Obj(o) };
        let val = arg(a, 2);
        if recv == Value::Obj(o) || matches!(rt.obj(o).kind, Kind::Proxy(..)) {
            if !rt.obj(o).extensible && rt.obj(o).props.get(&k).is_none() && !matches!(rt.obj(o).kind, Kind::Proxy(..) | Kind::Array(_)) { return Ok(Value::Bool(false)); }
            if let Some(sl) = rt.obj(o).props.get(&k) { if let PVal::Data(_) = sl.val { if !sl.writable { return Ok(Value::Bool(false)); } } }
            rt.put(&Value::Obj(o), &k, val)?;
            return Ok(Value::Bool(true));
        }
        // receptor diferente: setter do alvo com `this` = receptor; dado vai para o receptor
        match rt.lookup(o, &k) {
            Some((_, PVal::Acc(_, Some(s)))) => { rt.call(&Value::Obj(s), recv, &[val])?; Ok(Value::Bool(true)) }
            Some((_, PVal::Acc(_, None))) => Ok(Value::Bool(false)),
            _ => match recv { Value::Obj(ro) => { let kv = Rt::key_value(&k); let d = rt.new_object()?; rt.define(d, "value", val, true); rt.define(d, "writable", Value::Bool(true), true); rt.define(d, "enumerable", Value::Bool(true), true); rt.define(d, "configurable", Value::Bool(true), true);
                    if rt.obj(ro).props.get(&k).is_some() { let v = rt.get(&Value::Obj(d), "value")?; rt.put(&Value::Obj(ro), &k, v)?; return Ok(Value::Bool(true)); }
                    Ok(Value::Bool(define_own(rt, ro, &kv, &Value::Obj(d))?)) }
                _ => Ok(Value::Bool(false)) },
        }
    }, 3);
    rt.method(r, "has", |rt, _, a, _| { let o = target(rt, a, "has")?; let k = rt.key_of(&arg(a, 1))?; Ok(Value::Bool(rt.has_prop(o, &k)?)) }, 2);
    rt.method(r, "deleteProperty", |rt, _, a, _| { let o = target(rt, a, "deleteProperty")?; let k = rt.key_of(&arg(a, 1))?; Ok(Value::Bool(rt.delete_prop(o, &k)?)) }, 2);
    rt.method(r, "ownKeys", |rt, _, a, _| { let o = target(rt, a, "ownKeys")?; let k = rt.keys(o, false); let mut v: Vec<Value> = k.iter().map(|k| Rt::key_value(k)).collect(); if !matches!(rt.obj(o).kind, Kind::Proxy(..)) { v.extend(own_symbols(rt, o)); } rt.new_array(v) }, 1);
    rt.method(r, "apply", |rt, _, a, _| {
        if !rt.is_callable(&arg(a, 0)) { return rt.type_err("Reflect.apply precisa de uma função"); }
        let Value::Obj(_) = arg(a, 2) else { return rt.type_err("Reflect.apply precisa de uma lista de argumentos") };
        let args = rt.iterate(&arg(a, 2))?;
        rt.call(&arg(a, 0), arg(a, 1), &args)
    }, 3);
    rt.method(r, "construct", |rt, _, a, _| {
        if !rt.is_callable(&arg(a, 0)) { return rt.type_err("Reflect.construct precisa de um construtor"); }
        let Value::Obj(_) = arg(a, 1) else { return rt.type_err("Reflect.construct precisa de uma lista de argumentos") };
        let args = rt.iterate(&arg(a, 1))?;
        let nt = if a.len() > 2 { if !rt.is_callable(&arg(a, 2)) { return rt.type_err("newTarget não é um construtor"); } Some(arg(a, 2)) } else { None };
        rt.construct(&arg(a, 0), &args, nt)
    }, 2);
    rt.method(r, "getPrototypeOf", |rt, _, a, _| { let o = target(rt, a, "getPrototypeOf")?; Ok(rt.proto_of(o)?.map(Value::Obj).unwrap_or(Value::Null)) }, 1);
    rt.method(r, "setPrototypeOf", |rt, _, a, _| {
        let o = target(rt, a, "setPrototypeOf")?;
        let p = match arg(a, 1) { Value::Obj(p) => Some(p), Value::Null => None, _ => return rt.type_err("o protótipo precisa ser objeto ou null") };
        Ok(Value::Bool(rt.set_proto(o, p)?))
    }, 2);
    rt.method(r, "isExtensible", |rt, _, a, _| { let o = target(rt, a, "isExtensible")?; Ok(Value::Bool(rt.is_extensible(o)?)) }, 1);
    rt.method(r, "preventExtensions", |rt, _, a, _| { let o = target(rt, a, "preventExtensions")?; Ok(Value::Bool(rt.prevent_extensions(o)?)) }, 1);
    rt.method(r, "defineProperty", |rt, _, a, _| { let o = target(rt, a, "defineProperty")?; Ok(Value::Bool(define_own(rt, o, &arg(a, 1), &arg(a, 2))?)) }, 3);
    if let Some(oc) = rt.global_get_obj("Object") {
        if let Ok(f) = rt.get(&Value::Obj(oc), "getOwnPropertyDescriptor") {
            let w = rt.native_data("getOwnPropertyDescriptor", |rt, _, a, d| { if !matches!(arg(a, 0), Value::Obj(_)) { return rt.type_err("Reflect.getOwnPropertyDescriptor precisa de um objeto"); } rt.call(d, Value::Undef, a) }, f);
            if let Ok(w) = w { rt.define(r, "getOwnPropertyDescriptor", w, false); }
        }
    }
}

/// Chaves-símbolo próprias (guardadas como "\0descrição\0n").
fn own_symbols(rt: &Rt, o: Oid) -> Vec<Value> {
    rt.obj(o).props.slots.iter().filter(|s| s.key.starts_with('\0') && s.key[1..].contains('\0')).map(|s| Value::Sym(s.key.clone())).collect()
}
