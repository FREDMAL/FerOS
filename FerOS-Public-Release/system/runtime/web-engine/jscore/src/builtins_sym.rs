//! C31 (N3b, 2ª parte): `Symbol` completo — os símbolos bem conhecidos que o motor consulta.
//!
//! * `Symbol.toPrimitive` (no ToPrimitive, com a dica `"default"`/`"number"`/`"string"`), `Symbol.hasInstance`
//!   (`instanceof`), `Symbol.toStringTag` (`Object.prototype.toString`), `Symbol.isConcatSpreadable` (`concat`),
//!   `Symbol.match`/`matchAll`/`replace`/`search`/`split` (os métodos de `String` passam o trabalho ao objeto),
//!   `Symbol.species` (getters nos construtores), `Symbol.unscopables`;
//! * `Symbol()` sem descrição (`description` é `undefined`), `Symbol.for`/`Symbol.keyFor`, `description`, `valueOf`.
use super::*;

/// Descrição "ausente" (`Symbol()`): distinta de `Symbol('')`.
pub(super) const NO_DESC: &str = "\u{1}";

fn sym_desc(k: &str) -> Option<&str> { let d = k.split('\0').nth(1).unwrap_or(""); if d == NO_DESC { None } else { Some(d) } }
pub(super) fn sym_to_string(k: &str) -> String { format!("Symbol({})", sym_desc(k).unwrap_or("")) }

fn this_sym(rt: &mut Rt, this: &Value) -> Res<Rc<str>> {
    match this {
        Value::Sym(k) => Ok(k.clone()),
        Value::Obj(o) => match &rt.obj(*o).kind { Kind::Prim(Value::Sym(k)) => Ok(k.clone()), _ => rt.type_err("não é um símbolo") },
        _ => rt.type_err("não é um símbolo"),
    }
}

fn sym_def(rt: &mut Rt, o: Oid, key: &Rc<str>, v: Value) { rt.obj_mut(o).props.set(key.clone(), PVal::Data(v), false); }
fn sym_method(rt: &mut Rt, o: Oid, key: &Rc<str>, name: &str, f: NativeFn, len: u32) { let fo = rt.native(name, f, len); sym_def(rt, o, key, Value::Obj(fo)); }
fn sym_getter(rt: &mut Rt, o: Oid, key: &Rc<str>, name: &str, f: NativeFn) { let fo = rt.native(name, f, 0); rt.obj_mut(o).props.set(key.clone(), PVal::Acc(Some(fo), None), false); }

/// `String.prototype.split/replace/...`: um argumento-objeto que não é RegExp mas tem `Symbol.split` (etc.) faz o
/// trabalho (`"a-b".split({ [Symbol.split](s) { ... } })`).
pub(super) fn delegate(rt: &mut Rt, this: &Value, a: &[Value], key: fn(&WellKnown) -> &Rc<str>) -> Res<Option<Value>> {
    let x = arg(a, 0);
    let Value::Obj(o) = &x else { return Ok(None) };
    if matches!(rt.obj(*o).kind, Kind::RegExp(_)) { return Ok(None); }
    let k = key(&rt.wk).clone();
    let f = rt.get(&x, &k)?;
    if f.is_nullish() { return Ok(None); }
    if !rt.is_callable(&f) { return rt.type_err("o método do símbolo não é uma função"); }
    if this.is_nullish() { return rt.type_err("método de texto chamado em null ou undefined"); }
    let mut args = Vec::with_capacity(a.len());
    args.push(this.clone());
    args.extend(a.iter().skip(1).cloned());
    Ok(Some(rt.call(&f, x, &args)?))
}

/// `Symbol.isConcatSpreadable` (com a regra do array como padrão).
pub(super) fn spreadable(rt: &mut Rt, v: &Value) -> Res<bool> {
    let Value::Obj(_) = v else { return Ok(false) };
    let k = rt.wk.is_concat_spreadable.clone();
    let s = rt.get(v, &k)?;
    if !matches!(s, Value::Undef) { return Ok(s.truthy()); }
    Ok(rt.is_array(v))
}

/// `Object.prototype.toString`: a etiqueta de `Symbol.toStringTag`, se for texto.
pub(super) fn tag_of(rt: &mut Rt, v: &Value) -> Res<Option<Rc<str>>> {
    let k = rt.wk.to_string_tag.clone();
    if k.is_empty() { return Ok(None); }
    match rt.get(v, &k)? { Value::Str(s) => Ok(Some(s)), _ => Ok(None) }
}

pub(super) fn install(rt: &mut Rt) {
    let wk = rt.wk.clone();
    let g = rt.global;
    // Symbol: as constantes bem conhecidas são as mesmas chaves que o motor usa
    if let Some(c) = rt.global_get_obj("Symbol") {
        for (n, k) in [("toPrimitive", &wk.to_primitive), ("hasInstance", &wk.has_instance), ("toStringTag", &wk.to_string_tag),
            ("isConcatSpreadable", &wk.is_concat_spreadable), ("species", &wk.species), ("unscopables", &wk.unscopables), ("match", &wk.match_),
            ("matchAll", &wk.match_all), ("replace", &wk.replace), ("search", &wk.search), ("split", &wk.split)] {
            rt.define(c, n, Value::Sym(k.clone()), false);
        }
        rt.method(c, "keyFor", |rt, _, a, _| match arg(a, 0) {
            Value::Sym(k) => Ok(if k.ends_with("\0for") { Value::str(k.split('\0').nth(1).unwrap_or("")) } else { Value::Undef }),
            _ => rt.type_err("Symbol.keyFor precisa de um símbolo"),
        }, 1);
    }
    if let Some(syp) = rt.protos.symbol {
        rt.getter(syp, "description", |rt, this, _, _| { let k = this_sym(rt, &this)?; Ok(sym_desc(&k).map(Value::str).unwrap_or(Value::Undef)) });
        rt.method(syp, "toString", |rt, this, _, _| { let k = this_sym(rt, &this)?; Ok(Value::str(&sym_to_string(&k))) }, 0);
        rt.method(syp, "valueOf", |rt, this, _, _| { let k = this_sym(rt, &this)?; Ok(Value::Sym(k)) }, 0);
        sym_method(rt, syp, &wk.to_primitive, "[Symbol.toPrimitive]", |rt, this, _, _| { let k = this_sym(rt, &this)?; Ok(Value::Sym(k)) }, 1);
        sym_def(rt, syp, &wk.to_string_tag, Value::str("Symbol"));
    }
    // Function.prototype[Symbol.hasInstance]: o instanceof comum
    if let Some(fp) = rt.protos.function {
        let f = rt.native("[Symbol.hasInstance]", |rt, this, a, _| { if !rt.is_callable(&this) { return Ok(Value::Bool(false)); } Ok(Value::Bool(rt.ordinary_instance_of(&arg(a, 0), &this)?)) }, 1);
        sym_def(rt, fp, &wk.has_instance, Value::Obj(f));
        rt.wk.ordinary_has_instance = Some(f);
    }
    // Date.prototype[Symbol.toPrimitive]
    if let Some(dp) = rt.protos.date {
        sym_method(rt, dp, &wk.to_primitive, "[Symbol.toPrimitive]", |rt, this, a, _| {
            let Value::Obj(_) = this else { return rt.type_err("Date.prototype[Symbol.toPrimitive] precisa de um objeto") };
            let h = match arg(a, 0) { Value::Str(s) => s, _ => return rt.type_err("dica inválida") };
            let order = match &*h { "string" | "default" => ["toString", "valueOf"], "number" => ["valueOf", "toString"], _ => return rt.type_err("dica inválida") };
            for m in order { let f = rt.get(&this, m)?; if rt.is_callable(&f) { let r = rt.call(&f, this.clone(), &[])?; if !matches!(r, Value::Obj(_)) { return Ok(r); } } }
            rt.type_err("não consegui converter a data para um valor primitivo")
        }, 1);
    }
    // Symbol.toStringTag dos objetos da biblioteca
    for (name, tag) in [("Math", "Math"), ("JSON", "JSON"), ("Reflect", "Reflect"), ("Atomics", "Atomics")] {
        if let Some(o) = rt.global_get_obj(name) { sym_def(rt, o, &wk.to_string_tag, Value::str(tag)); }
    }
    for (proto, tag) in [(rt.protos.promise, "Promise"), (rt.protos.map, "Map"), (rt.protos.set, "Set"), (rt.protos.generator, "Generator"),
        (rt.protos.async_generator, "AsyncGenerator"), (rt.protos.async_function, "AsyncFunction"), (rt.protos.generator_function, "GeneratorFunction"),
        (rt.protos.async_generator_function, "AsyncGeneratorFunction")] {
        if let Some(p) = proto { sym_def(rt, p, &wk.to_string_tag, Value::str(tag)); }
    }
    for name in ["WeakMap", "WeakSet", "ArrayBuffer", "DataView", "WeakRef", "FinalizationRegistry"] {
        if let Some(c) = rt.global_get_obj(name) { if let Ok(Value::Obj(p)) = rt.get(&Value::Obj(c), "prototype") { sym_def(rt, p, &wk.to_string_tag, Value::str(name)); } }
    }
    // Symbol.species: `get [Symbol.species]() { return this }`
    for name in ["Array", "Map", "Set", "Promise", "RegExp", "ArrayBuffer"] {
        if let Some(c) = rt.global_get_obj(name) { sym_getter(rt, c, &wk.species, "get [Symbol.species]", |_, this, _, _| Ok(this)); }
    }
    // Array.prototype[Symbol.unscopables]
    if let Some(ap) = rt.protos.array {
        if let Ok(u) = rt.new_obj_proto(None, Kind::Plain, "Object") {
            for n in ["at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap", "includes", "keys", "toReversed", "toSorted", "toSpliced", "values"] { rt.define(u, n, Value::Bool(true), true); }
            sym_def(rt, ap, &wk.unscopables, Value::Obj(u));
        }
    }
    // RegExp.prototype[Symbol.match/matchAll/replace/search/split]: o trabalho é o dos métodos de String
    if let Some(rp) = rt.protos.regexp {
        fn via_string(rt: &mut Rt, this: Value, a: &[Value], m: &str) -> Res {
            let s = match arg(a, 0) { Value::Undef => Value::str("undefined"), v => Value::Str(rt.to_str(&v)?) };
            let f = rt.get(&s, m)?;
            let mut args = vec![this];
            args.extend(a.iter().skip(1).cloned());
            rt.call(&f, s, &args)
        }
        sym_method(rt, rp, &wk.match_, "[Symbol.match]", |rt, this, a, _| via_string(rt, this, a, "match"), 1);
        sym_method(rt, rp, &wk.match_all, "[Symbol.matchAll]", |rt, this, a, _| via_string(rt, this, a, "matchAll"), 1);
        sym_method(rt, rp, &wk.replace, "[Symbol.replace]", |rt, this, a, _| via_string(rt, this, a, "replace"), 2);
        sym_method(rt, rp, &wk.search, "[Symbol.search]", |rt, this, a, _| via_string(rt, this, a, "search"), 1);
        sym_method(rt, rp, &wk.split, "[Symbol.split]", |rt, this, a, _| via_string(rt, this, a, "split"), 2);
    }
    let _ = g;
}
