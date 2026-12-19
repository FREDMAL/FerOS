//! C31: o objeto global `BigInt` e `BigInt.prototype`.
use super::*;
use crate::bigint::BigInt;

fn this_big(rt: &mut Rt, this: &Value) -> Res<Rc<BigInt>> {
    match this {
        Value::Big(b) => Ok(b.clone()),
        Value::Obj(o) => match &rt.obj(*o).kind { Kind::Prim(Value::Big(b)) => Ok(b.clone()), _ => rt.type_err("não é um BigInt") },
        _ => rt.type_err("não é um BigInt"),
    }
}

/// ToBigInt (a conversão de `BigInt.asIntN` e dos arrays `BigInt64Array`): Number é erro.
pub(super) fn to_bigint(rt: &mut Rt, v: &Value) -> Res<Rc<BigInt>> {
    let p = rt.to_prim(v, crate::rt::HINT_NUMBER)?;
    match p {
        Value::Big(b) => Ok(b),
        Value::Bool(t) => Ok(Rc::new(BigInt::from_u64(t as u64))),
        Value::Str(s) => match BigInt::from_js_str(&s) { Some(b) => Ok(Rc::new(b)), None => { let e = rt.protos.syntax_error; rt.throw(e, &format!("não dá para converter \"{s}\" em BigInt")) } },
        Value::Num(_) => rt.type_err("não dá para converter um Number em BigInt aqui (use BigInt(x))"),
        Value::Undef | Value::Null => rt.type_err("não dá para converter undefined/null em BigInt"),
        Value::Sym(_) => rt.type_err("não dá para converter um símbolo em BigInt"),
        Value::Obj(_) => rt.type_err("não dá para converter em BigInt"),
    }
}

fn bits_arg(rt: &mut Rt, a: &[Value]) -> Res<usize> {
    let n = rt.to_number(&arg(a, 0))?;
    let n = to_integer(n);
    if !(0.0..=9007199254740991.0).contains(&n) { return rt.range_err("número de bits inválido"); }
    if n > (1u64 << 24) as f64 { return rt.range_err("número de bits grande demais"); }
    Ok(n as usize)
}

pub(super) fn install(rt: &mut Rt) {
    let op = rt.protos.object;
    let bp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "BigInt" });
    rt.protos.bigint = Some(bp);
    let (c, _) = ctor(rt, "BigInt", |rt, this, a, _| {
        if matches!(&this, Value::Obj(o) if rt.obj(*o).proto == rt.protos.bigint && matches!(rt.obj(*o).kind, Kind::Plain)) { return rt.type_err("BigInt não é um construtor"); }
        let p = rt.to_prim(&arg(a, 0), crate::rt::HINT_NUMBER)?;
        if let Value::Num(n) = p {
            return match BigInt::from_f64(n) { Some(b) => Ok(Value::Big(Rc::new(b))), None => rt.range_err(&format!("{} não é um inteiro: não vira BigInt", num_to_string(n))) };
        }
        Ok(Value::Big(to_bigint(rt, &p)?))
    }, 1, Some(bp));
    rt.method(c, "asIntN", |rt, _, a, _| { let n = bits_arg(rt, a)?; let b = to_bigint(rt, &arg(a, 1))?; Ok(Value::Big(Rc::new(b.as_int_n(n)))) }, 2);
    rt.method(c, "asUintN", |rt, _, a, _| { let n = bits_arg(rt, a)?; let b = to_bigint(rt, &arg(a, 1))?; Ok(Value::Big(Rc::new(b.as_uint_n(n)))) }, 2);
    rt.method(bp, "toString", |rt, this, a, _| {
        let b = this_big(rt, &this)?;
        let r = match arg(a, 0) { Value::Undef => 10.0, v => to_integer(rt.to_number(&v)?) };
        if !(2.0..=36.0).contains(&r) { return rt.range_err("a base de toString vai de 2 a 36"); }
        Ok(Value::str(&b.to_string_radix(r as u32)))
    }, 0);
    rt.method(bp, "toLocaleString", |rt, this, a, _| {
        let b = this_big(rt, &this)?;
        let loc = match arg(a, 0) { Value::Str(s) => s.to_string(), _ => String::from("en-US") };
        Ok(Value::str(&crate::builtins::intl_group_digits(&b.to_string_radix(10), &loc)))
    }, 0);
    rt.method(bp, "valueOf", |rt, this, _, _| Ok(Value::Big(this_big(rt, &this)?)), 0);
    let tag = rt.wk.to_string_tag.clone();
    rt.obj_mut(bp).props.set(tag, PVal::Data(Value::str("BigInt")), false);
    // Number(10n) === 10
    if let Some(nc) = rt.global_get_obj("Number") {
        if let Kind::Native(_, _) = rt.obj(nc).kind {
            rt.obj_mut(nc).kind = Kind::Native(|rt, this, a, _| {
                let v = if a.is_empty() { 0.0 } else { match rt.to_numeric(&arg(a, 0))? { Value::Big(b) => b.to_f64(), n => rt.to_number(&n)? } };
                let v = Value::Num(v);
                if let Value::Obj(o) = &this { if rt.obj(*o).proto == rt.protos.number && matches!(rt.obj(*o).kind, Kind::Plain) { rt.obj_mut(*o).kind = Kind::Prim(v); return Ok(this); } }
                Ok(v)
            }, Value::Undef);
        }
    }
}
