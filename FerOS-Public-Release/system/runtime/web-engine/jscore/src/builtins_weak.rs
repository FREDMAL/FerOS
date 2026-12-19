//! C31: `WeakRef`, `FinalizationRegistry` e as regras das coleções fracas.
//!
//! O heap deste motor vive o tempo de uma página e não coleta objetos no meio dela, então um alvo nunca "morre":
//! `deref()` sempre devolve o objeto e os callbacks de finalização não são chamados — a especificação permite isso
//! (a coleta é opcional e o momento dela não é observável). O que muda o resultado dos scripts, e é seguido à risca,
//! são as validações: só objetos e símbolos não registrados podem ser chaves e alvos fracos; `WeakMap`/`WeakSet`
//! não têm `size`, `clear` nem iteração.
use super::*;

/// "Pode ser guardado fracamente": objeto, ou símbolo que não veio de `Symbol.for`.
fn weak_ok(v: &Value) -> bool { match v { Value::Obj(_) => true, Value::Sym(k) => !k.ends_with("\0for"), _ => false } }

fn hidden(rt: &mut Rt, this: &Value, key: &str) -> Res<Oid> {
    let Value::Obj(o) = this else { return rt.type_err("objeto inválido") };
    match rt.obj(*o).props.get(key) { Some(Slot { val: PVal::Data(Value::Obj(x)), .. }) => Ok(*x), _ => rt.type_err("objeto inválido para este método") }
}

pub(super) fn install(rt: &mut Rt) {
    let wk = rt.wk.clone();
    let it: Option<Rc<str>> = match &rt.sym_iterator { Value::Sym(k) => Some(k.clone()), _ => None };
    // WeakMap/WeakSet: sem tamanho nem iteração; chaves fracas
    for (name, adder) in [("WeakMap", "set"), ("WeakSet", "add")] {
        let Some(c) = rt.global_get_obj(name) else { continue };
        let Ok(Value::Obj(p)) = rt.get(&Value::Obj(c), "prototype") else { continue };
        for k in ["size", "clear", "forEach", "keys", "values", "entries"] { rt.obj_mut(p).props.remove(k); }
        if let Some(k) = &it { rt.obj_mut(p).props.remove(k); }
        let orig = rt.obj(p).props.get(adder).map(|s| s.val.clone());
        if let Some(PVal::Data(f)) = orig {
            rt.define(p, &format!("\0orig_{adder}"), f, false);
            if adder == "set" {
                rt.method(p, "set", |rt, this, a, _| { if !weak_ok(&arg(a, 0)) { return rt.type_err("chave inválida para WeakMap (precisa ser objeto)"); } let f = rt.get(&this, "\0orig_set")?; rt.call(&f, this, a) }, 2);
            } else {
                rt.method(p, "add", |rt, this, a, _| { if !weak_ok(&arg(a, 0)) { return rt.type_err("valor inválido para WeakSet (precisa ser objeto)"); } let f = rt.get(&this, "\0orig_add")?; rt.call(&f, this, a) }, 1);
            }
        }
        rt.obj_mut(p).props.set(wk.to_string_tag.clone(), PVal::Data(Value::str(name)), false);
    }
    // o construtor também valida as entradas iniciais (passa pelo `set`/`add` novo)
    for (name, ctor_fn) in [("WeakMap", (|rt: &mut Rt, this: Value, a: &[Value], _: &Value| -> Res {
        let Value::Obj(o) = this else { return rt.type_err("WeakMap precisa de 'new'") };
        rt.obj_mut(o).kind = Kind::Map(Vec::new());
        if !arg(a, 0).is_nullish() { let set = rt.get(&this, "set")?; for e in rt.iterate(&arg(a, 0))? { let k = rt.get(&e, "0")?; let v = rt.get(&e, "1")?; rt.call(&set, this.clone(), &[k, v])?; } }
        Ok(this)
    }) as NativeFn), ("WeakSet", (|rt: &mut Rt, this: Value, a: &[Value], _: &Value| -> Res {
        let Value::Obj(o) = this else { return rt.type_err("WeakSet precisa de 'new'") };
        rt.obj_mut(o).kind = Kind::Set(Vec::new());
        if !arg(a, 0).is_nullish() { let add = rt.get(&this, "add")?; for v in rt.iterate(&arg(a, 0))? { rt.call(&add, this.clone(), &[v])?; } }
        Ok(this)
    }) as NativeFn)] {
        if let Some(c) = rt.global_get_obj(name) { if let Kind::Native(f, _) = &mut rt.obj_mut(c).kind { *f = ctor_fn; } }
    }

    // WeakRef
    let (_, wrp) = ctor(rt, "WeakRef", |rt, this, a, _| {
        let Value::Obj(o) = this else { return rt.type_err("WeakRef precisa de 'new'") };
        if o == rt.global || !matches!(rt.obj(o).kind, Kind::Plain) { return rt.type_err("WeakRef precisa de 'new'"); }
        let t = arg(a, 0);
        if !weak_ok(&t) { return rt.type_err("o alvo de WeakRef precisa ser um objeto"); }
        rt.define(o, "\0target", t, false);
        Ok(this)
    }, 1, None);
    rt.method(wrp, "deref", |rt, this, _, _| { let Value::Obj(o) = &this else { return rt.type_err("não é um WeakRef") }; match rt.obj(*o).props.get("\0target") { Some(Slot { val: PVal::Data(v), .. }) => Ok(v.clone()), _ => rt.type_err("não é um WeakRef") } }, 0);
    rt.obj_mut(wrp).props.set(wk.to_string_tag.clone(), PVal::Data(Value::str("WeakRef")), false);

    // FinalizationRegistry
    let (_, frp) = ctor(rt, "FinalizationRegistry", |rt, this, a, _| {
        let Value::Obj(o) = this else { return rt.type_err("FinalizationRegistry precisa de 'new'") };
        if o == rt.global || !matches!(rt.obj(o).kind, Kind::Plain) { return rt.type_err("FinalizationRegistry precisa de 'new'"); }
        if !rt.is_callable(&arg(a, 0)) { return rt.type_err("FinalizationRegistry precisa de uma função de limpeza"); }
        let regs = rt.new_array(Vec::new())?;
        rt.define(o, "\0cleanup", arg(a, 0), false);
        rt.define(o, "\0regs", regs, false);
        Ok(this)
    }, 1, None);
    rt.method(frp, "register", |rt, this, a, _| {
        let regs = hidden(rt, &this, "\0regs")?;
        let (t, held, tok) = (arg(a, 0), arg(a, 1), arg(a, 2));
        if !weak_ok(&t) { return rt.type_err("o alvo de register precisa ser um objeto"); }
        if t == held { return rt.type_err("o alvo e o valor guardado não podem ser o mesmo"); }
        if !matches!(tok, Value::Undef) && !weak_ok(&tok) { return rt.type_err("o token de register precisa ser um objeto"); }
        // o alvo não fica guardado (seria uma referência forte); só o token, para o unregister
        if let Kind::Array(v) = &mut rt.obj_mut(regs).kind { v.push(tok); }
        Ok(Value::Undef)
    }, 2);
    rt.method(frp, "unregister", |rt, this, a, _| {
        let regs = hidden(rt, &this, "\0regs")?;
        let tok = arg(a, 0);
        if !weak_ok(&tok) { return rt.type_err("o token de unregister precisa ser um objeto"); }
        let mut hit = false;
        if let Kind::Array(v) = &mut rt.obj_mut(regs).kind { let n = v.len(); v.retain(|x| *x != tok); hit = v.len() != n; }
        Ok(Value::Bool(hit))
    }, 1);
    rt.obj_mut(frp).props.set(wk.to_string_tag.clone(), PVal::Data(Value::str("FinalizationRegistry")), false);
}
