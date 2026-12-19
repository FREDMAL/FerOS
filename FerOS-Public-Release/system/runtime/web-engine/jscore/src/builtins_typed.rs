//! C31: `ArrayBuffer`, os 11 arrays tipados e `DataView` com memória compartilhada de verdade.
//!
//! Antes os arrays tipados eram arrays comuns de números: `new Uint8Array(f32.buffer)` não via os bytes do outro e
//! `DataView` não existia. Agora todas as visões de um buffer leem e escrevem os mesmos bytes (`crate::typed`).
use super::*;
use crate::typed::{Ta, View, ALL};
use core::cell::RefCell;

const MAX_BYTES: usize = 256 << 20;

fn new_bytes(rt: &mut Rt, n: f64) -> Res<crate::typed::Bytes> {
    let n = to_integer(n);
    if !(0.0..=MAX_BYTES as f64).contains(&n) { return rt.range_err("tamanho de ArrayBuffer inválido"); }
    Ok(Rc::new(RefCell::new(vec![0u8; n as usize])))
}

/// Cria um `ArrayBuffer` com estes bytes.
pub(crate) fn new_buffer(rt: &mut Rt, bytes: Vec<u8>) -> Res<(Oid, crate::typed::Bytes)> {
    let p = rt.global_get_obj("ArrayBuffer").and_then(|c| match rt.obj(c).props.get("prototype") { Some(Slot { val: PVal::Data(Value::Obj(p)), .. }) => Some(*p), _ => None });
    let b: crate::typed::Bytes = Rc::new(RefCell::new(bytes));
    let o = rt.new_obj_proto(p, Kind::Buffer(b.clone()), "ArrayBuffer")?;
    Ok((o, b))
}

fn ta_proto(rt: &mut Rt, ty: Ta) -> Option<Oid> {
    let c = rt.global_get_obj(ty.name())?;
    match rt.obj(c).props.get("prototype") { Some(Slot { val: PVal::Data(Value::Obj(p)), .. }) => Some(*p), _ => None }
}

/// Novo array tipado de `len` elementos (buffer novo).
pub(crate) fn new_typed(rt: &mut Rt, ty: Ta, len: usize) -> Res<Value> {
    if len * ty.size() > MAX_BYTES { return rt.range_err("array tipado grande demais"); }
    let (bo, bytes) = new_buffer(rt, vec![0u8; len * ty.size()])?;
    let p = ta_proto(rt, ty);
    Ok(Value::Obj(rt.new_obj_proto(p, Kind::Typed(View { buf: bytes, buf_obj: bo, off: 0, len, ty }), ty.name())?))
}

pub(crate) fn view_of(rt: &Rt, v: &Value) -> Option<View> {
    if let Value::Obj(o) = v { if let Kind::Typed(tv) = &rt.obj(*o).kind { return Some(tv.clone()); } }
    None
}
fn this_view(rt: &mut Rt, this: &Value) -> Res<View> {
    match view_of(rt, this) { Some(v) => Ok(v), None => rt.type_err("não é um array tipado") }
}
fn buffer_of(rt: &Rt, v: &Value) -> Option<crate::typed::Bytes> {
    if let Value::Obj(o) = v { if let Kind::Buffer(b) = &rt.obj(*o).kind { return Some(b.clone()); } }
    None
}
fn conv(rt: &mut Rt, ty: Ta, v: &Value) -> Res<Value> {
    if ty.is_big() { Ok(Value::Big(rt.to_bigint(v)?)) } else { Ok(Value::Num(match v { Value::Num(n) => *n, _ => rt.to_number(v)? })) }
}
fn elems(tv: &View) -> Vec<Value> { (0..tv.len).filter_map(|i| tv.get(i)).collect() }

/// Array tipado do mesmo tipo de `this`, com estes valores (já do tipo certo).
fn same_type(rt: &mut Rt, this: &Value, vals: Vec<Value>) -> Res<Value> {
    let ty = this_view(rt, this)?.ty;
    // subclasse: `constructor` próprio
    let c = rt.get(this, "constructor")?;
    let base = rt.global_get_obj(ty.name()).map(Value::Obj).unwrap_or(Value::Undef);
    if rt.is_callable(&c) && c != base {
        let r = rt.construct(&c, &[Value::Num(vals.len() as f64)], None)?;
        let tv = this_view(rt, &r)?;
        for (i, x) in vals.iter().enumerate() { let x = conv(rt, tv.ty, x)?; tv.set_raw(i, &x); }
        return Ok(r);
    }
    let r = new_typed(rt, ty, vals.len())?;
    let tv = this_view(rt, &r)?;
    for (i, x) in vals.iter().enumerate() { tv.set_raw(i, x); }
    Ok(r)
}

/// `new X(...)` para os 11 tipos: o tipo vem no dado da função nativa.
fn construct_typed(rt: &mut Rt, this: Value, a: &[Value], data: &Value) -> Res {
    let ty = ALL[match data { Value::Num(n) => *n as usize, _ => 0 }.min(ALL.len() - 1)];
    let Value::Obj(o) = this else { return rt.type_err(&format!("{} precisa de 'new'", ty.name())) };
    if !matches!(rt.obj(o).kind, Kind::Plain) || o == rt.global { return rt.type_err(&format!("{} precisa de 'new'", ty.name())); }
    let src = arg(a, 0);
    let view = match &src {
        Value::Obj(so) => {
            if let Kind::Buffer(b) = &rt.obj(*so).kind {
                // new X(buffer, deslocamento, tamanho): visão sobre os mesmos bytes
                let b = b.clone();
                let total = b.borrow().len();
                let off = to_integer(rt.to_number(&arg(a, 1))?);
                if off < 0.0 || off as usize % ty.size() != 0 { return rt.range_err(&format!("o deslocamento de {} precisa ser múltiplo de {}", ty.name(), ty.size())); }
                let off = off as usize;
                let len = match arg(a, 2) {
                    Value::Undef => { if total % ty.size() != 0 { return rt.range_err(&format!("o tamanho do buffer precisa ser múltiplo de {}", ty.size())); } if off > total { return rt.range_err("deslocamento fora do buffer"); } (total - off) / ty.size() }
                    v => { let n = to_integer(rt.to_number(&v)?); if n < 0.0 { return rt.range_err("tamanho inválido"); } n as usize }
                };
                if off + len * ty.size() > total { return rt.range_err("o array tipado passa do fim do buffer"); }
                View { buf: b, buf_obj: *so, off, len, ty }
            } else {
                let vals: Vec<Value> = if let Some(tv) = view_of(rt, &src) {
                    if tv.ty.is_big() != ty.is_big() { return rt.type_err("não dá para misturar BigInt e Number entre arrays tipados"); }
                    elems(&tv)
                } else {
                    let it = rt.get(&src, &match &rt.sym_iterator { Value::Sym(k) => k.clone(), _ => Rc::from("") })?;
                    if rt.is_callable(&it) { rt.iterate(&src)? } else { this_vec(rt, &src)? }
                };
                if vals.len() * ty.size() > MAX_BYTES { return rt.range_err("array tipado grande demais"); }
                let mut conv_vals = Vec::with_capacity(vals.len());
                for x in &vals { conv_vals.push(conv(rt, ty, x)?); }
                let (bo, b) = new_buffer(rt, vec![0u8; vals.len() * ty.size()])?;
                let v = View { buf: b, buf_obj: bo, off: 0, len: vals.len(), ty };
                for (i, x) in conv_vals.iter().enumerate() { v.set_raw(i, x); }
                v
            }
        }
        Value::Undef => { let (bo, b) = new_buffer(rt, Vec::new())?; View { buf: b, buf_obj: bo, off: 0, len: 0, ty } }
        v => {
            let n = to_integer(rt.to_number(v)?);
            if n < 0.0 || n * ty.size() as f64 > MAX_BYTES as f64 { return rt.range_err(&format!("tamanho de {} inválido", ty.name())); }
            let (bo, b) = new_buffer(rt, vec![0u8; n as usize * ty.size()])?;
            View { buf: b, buf_obj: bo, off: 0, len: n as usize, ty }
        }
    };
    rt.obj_mut(o).kind = Kind::Typed(view);
    rt.obj_mut(o).class = ty.name();
    Ok(this)
}

fn dv_index(rt: &mut Rt, dv: &View, a: &[Value], size: usize) -> Res<usize> {
    let i = to_integer(rt.to_number(&arg(a, 0))?);
    if i < 0.0 || i as usize + size > dv.len { return rt.range_err("posição fora do DataView"); }
    if !dv.alive() { return rt.type_err("o buffer do DataView foi transferido"); }
    Ok(dv.off + i as usize)
}
fn this_dv(rt: &mut Rt, this: &Value) -> Res<View> {
    if let Value::Obj(o) = this { if let Kind::DataView(v) = &rt.obj(*o).kind { return Ok(v.clone()); } }
    rt.type_err("não é um DataView")
}

pub(super) fn install(rt: &mut Rt) {
    let op = rt.protos.object;
    let it_key: Rc<str> = match &rt.sym_iterator { Value::Sym(k) => k.clone(), _ => Rc::from("") };
    let wk = rt.wk.clone();

    // ───── ArrayBuffer ─────
    let (abc, abp) = ctor(rt, "ArrayBuffer", |rt, this, a, _| {
        let Value::Obj(o) = this else { return rt.type_err("ArrayBuffer precisa de 'new'") };
        if !matches!(rt.obj(o).kind, Kind::Plain) || o == rt.global { return rt.type_err("ArrayBuffer precisa de 'new'"); }
        let n = rt.to_number(&arg(a, 0))?;
        let b = new_bytes(rt, if n.is_nan() { 0.0 } else { n })?;
        rt.obj_mut(o).kind = Kind::Buffer(b);
        rt.obj_mut(o).class = "ArrayBuffer";
        Ok(this)
    }, 1, None);
    rt.getter(abp, "byteLength", |rt, this, _, _| match buffer_of(rt, &this) { Some(b) => Ok(Value::Num(b.borrow().len() as f64)), None => rt.type_err("não é um ArrayBuffer") });
    rt.getter(abp, "maxByteLength", |rt, this, _, _| match buffer_of(rt, &this) { Some(b) => Ok(Value::Num(b.borrow().len() as f64)), None => rt.type_err("não é um ArrayBuffer") });
    rt.getter(abp, "resizable", |_, _, _, _| Ok(Value::Bool(false)));
    rt.getter(abp, "detached", |rt, this, _, _| match buffer_of(rt, &this) { Some(b) => Ok(Value::Bool(b.borrow().is_empty() && rt.obj(this.as_obj().unwrap()).props.get("\0detached").is_some())), None => rt.type_err("não é um ArrayBuffer") });
    rt.method(abp, "slice", |rt, this, a, _| {
        let Some(b) = buffer_of(rt, &this) else { return rt.type_err("não é um ArrayBuffer") };
        let n = b.borrow().len();
        let s = if matches!(arg(a, 0), Value::Undef) { 0 } else { rel_index(num(rt, a, 0)?, n) };
        let e = if matches!(arg(a, 1), Value::Undef) { n } else { rel_index(num(rt, a, 1)?, n) };
        let part = b.borrow()[s.min(e)..e.max(s)].to_vec();
        Ok(Value::Obj(new_buffer(rt, part)?.0))
    }, 2);
    // transfer(): os bytes passam para um buffer novo; o antigo fica vazio (as visões dele também)
    rt.method(abp, "transfer", |rt, this, a, _| {
        let Some(b) = buffer_of(rt, &this) else { return rt.type_err("não é um ArrayBuffer") };
        let mut bytes = core::mem::take(&mut *b.borrow_mut());
        if let Value::Num(n) = arg(a, 0) { bytes.resize(to_integer(n).max(0.0).min(MAX_BYTES as f64) as usize, 0); }
        if let Value::Obj(o) = &this { rt.define(*o, "\0detached", Value::Bool(true), false); }
        Ok(Value::Obj(new_buffer(rt, bytes)?.0))
    }, 0);
    rt.method(abc, "isView", |rt, _, a, _| Ok(Value::Bool(matches!(arg(a, 0), Value::Obj(o) if matches!(rt.obj(o).kind, Kind::Typed(_) | Kind::DataView(_))))), 1);
    rt.obj_mut(abp).props.set(wk.to_string_tag.clone(), PVal::Data(Value::str("ArrayBuffer")), false);
    // SharedArrayBuffer: o mesmo buffer (não há outras threads de JavaScript aqui)
    let g = rt.global;
    rt.define(g, "SharedArrayBuffer", Value::Obj(abc), false);

    // ───── %TypedArray% ─────
    let tap = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" });
    let tac = rt.native("TypedArray", |rt, _, _, _| rt.type_err("TypedArray é abstrato: use Uint8Array, Float32Array…"), 0);
    rt.define(tac, "prototype", Value::Obj(tap), false);
    rt.define(tap, "constructor", Value::Obj(tac), false);
    rt.getter(tap, "length", |rt, this, _, _| { let v = this_view(rt, &this)?; Ok(Value::Num(if v.alive() { v.len as f64 } else { 0.0 })) });
    rt.getter(tap, "byteLength", |rt, this, _, _| { let v = this_view(rt, &this)?; Ok(Value::Num(if v.alive() { v.byte_len() as f64 } else { 0.0 })) });
    rt.getter(tap, "byteOffset", |rt, this, _, _| { let v = this_view(rt, &this)?; Ok(Value::Num(if v.alive() { v.off as f64 } else { 0.0 })) });
    rt.getter(tap, "buffer", |rt, this, _, _| { let v = this_view(rt, &this)?; Ok(Value::Obj(v.buf_obj)) });
    {
        let f = rt.native("get [Symbol.toStringTag]", |rt, this, _, _| Ok(match view_of(rt, &this) { Some(v) => Value::str(v.ty.name()), None => Value::Undef }), 0);
        rt.obj_mut(tap).props.set(wk.to_string_tag.clone(), PVal::Acc(Some(f), None), false);
        let s = rt.native("get [Symbol.species]", |_, this, _, _| Ok(this), 0);
        rt.obj_mut(tac).props.set(wk.species.clone(), PVal::Acc(Some(s), None), false);
    }
    // os de só leitura são os mesmos de Array.prototype (eles leem por `this_vec`, que entende arrays tipados)
    if let Some(ap) = rt.protos.array {
        for n in ["at", "every", "find", "findIndex", "findLast", "findLastIndex", "forEach", "includes", "indexOf", "join", "lastIndexOf", "reduce", "reduceRight", "some", "toLocaleString", "entries", "keys"] {
            if let Some(Slot { val: PVal::Data(f), .. }) = rt.obj(ap).props.get(n).cloned() { rt.define(tap, n, f, false); }
        }
        if let Some(Slot { val: PVal::Data(f), .. }) = rt.obj(ap).props.get("toString").cloned() { rt.define(tap, "toString", f, false); }
    }
    let values = rt.native("values", |rt, this, _, _| { this_view(rt, &this)?; let p = rt.protos.iterator; Ok(Value::Obj(rt.new_obj_proto(p, Kind::Iter(this, 0, 0), "Array Iterator")?)) }, 0);
    rt.define(tap, "values", Value::Obj(values), false);
    rt.obj_mut(tap).props.set(it_key.clone(), PVal::Data(Value::Obj(values)), false);
    rt.method(tap, "set", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let off = to_integer(rt.to_number(&arg(a, 1))?);
        if off < 0.0 { return rt.range_err("deslocamento negativo"); }
        let off = off as usize;
        let src = arg(a, 0);
        // de outro array tipado (talvez sobre o mesmo buffer): copia antes de gravar
        let vals = match view_of(rt, &src) {
            Some(sv) => { if sv.ty.is_big() != tv.ty.is_big() { return rt.type_err("não dá para misturar BigInt e Number entre arrays tipados"); } elems(&sv) }
            None => { let o = rt.to_object(&src)?; this_vec(rt, &Value::Obj(o))? }
        };
        if off + vals.len() > tv.len { return rt.range_err("o array de origem não cabe a partir desse deslocamento"); }
        let mut conv_vals = Vec::with_capacity(vals.len());
        for x in &vals { conv_vals.push(conv(rt, tv.ty, x)?); }
        for (i, x) in conv_vals.iter().enumerate() { tv.set_raw(off + i, x); }
        Ok(Value::Undef)
    }, 1);
    rt.method(tap, "subarray", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let s = if matches!(arg(a, 0), Value::Undef) { 0 } else { rel_index(num(rt, a, 0)?, tv.len) };
        let e = if matches!(arg(a, 1), Value::Undef) { tv.len } else { rel_index(num(rt, a, 1)?, tv.len) };
        let n = e.saturating_sub(s);
        let p = ta_proto(rt, tv.ty);
        let p = match rt.obj(this.as_obj().unwrap()).proto { Some(q) => Some(q), None => p };
        Ok(Value::Obj(rt.new_obj_proto(p, Kind::Typed(View { buf: tv.buf.clone(), buf_obj: tv.buf_obj, off: tv.off + s * tv.ty.size(), len: n, ty: tv.ty }), tv.ty.name())?))
    }, 2);
    rt.method(tap, "slice", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let s = if matches!(arg(a, 0), Value::Undef) { 0 } else { rel_index(num(rt, a, 0)?, tv.len) };
        let e = if matches!(arg(a, 1), Value::Undef) { tv.len } else { rel_index(num(rt, a, 1)?, tv.len) };
        let vals: Vec<Value> = (s..e.max(s)).filter_map(|i| tv.get(i)).collect();
        same_type(rt, &this, vals)
    }, 2);
    rt.method(tap, "fill", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let x = conv(rt, tv.ty, &arg(a, 0))?;
        let s = if matches!(arg(a, 1), Value::Undef) { 0 } else { rel_index(num(rt, a, 1)?, tv.len) };
        let e = if matches!(arg(a, 2), Value::Undef) { tv.len } else { rel_index(num(rt, a, 2)?, tv.len) };
        for i in s..e { tv.set_raw(i, &x); }
        Ok(this)
    }, 1);
    rt.method(tap, "reverse", |rt, this, _, _| { let tv = this_view(rt, &this)?; let mut v = elems(&tv); v.reverse(); for (i, x) in v.iter().enumerate() { tv.set_raw(i, x); } Ok(this) }, 0);
    rt.method(tap, "toReversed", |rt, this, _, _| { let tv = this_view(rt, &this)?; let mut v = elems(&tv); v.reverse(); same_type(rt, &this, v) }, 0);
    fn sort_typed(rt: &mut Rt, v: &mut Vec<Value>, cmp: &Value) -> Res<()> {
        if cmp.is_nullish() {
            // ordem numérica (não a de texto do Array.prototype.sort); -0 antes de +0, NaN no fim
            v.sort_by(|x, y| match (x, y) {
                (Value::Num(p), Value::Num(q)) => if p.is_nan() { if q.is_nan() { core::cmp::Ordering::Equal } else { core::cmp::Ordering::Greater } } else if q.is_nan() { core::cmp::Ordering::Less } else if *p == 0.0 && *q == 0.0 { p.is_sign_positive().cmp(&q.is_sign_positive()) } else { p.partial_cmp(q).unwrap_or(core::cmp::Ordering::Equal) },
                (Value::Big(p), Value::Big(q)) => p.cmp(q),
                _ => core::cmp::Ordering::Equal,
            });
            return Ok(());
        }
        if !rt.is_callable(cmp) { return rt.type_err("o comparador de sort precisa ser uma função"); }
        sort_values(rt, v, cmp)
    }
    rt.method(tap, "sort", |rt, this, a, _| { let tv = this_view(rt, &this)?; let mut v = elems(&tv); sort_typed(rt, &mut v, &arg(a, 0))?; for (i, x) in v.iter().enumerate() { tv.set_raw(i, x); } Ok(this) }, 1);
    rt.method(tap, "toSorted", |rt, this, a, _| { let tv = this_view(rt, &this)?; let mut v = elems(&tv); sort_typed(rt, &mut v, &arg(a, 0))?; same_type(rt, &this, v) }, 1);
    rt.method(tap, "with", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let i = to_integer(num(rt, a, 0)?);
        let i = if i < 0.0 { tv.len as f64 + i } else { i };
        let x = conv(rt, tv.ty, &arg(a, 1))?;
        if i < 0.0 || i as usize >= tv.len { return rt.range_err("índice fora do array tipado"); }
        let mut v = elems(&tv); v[i as usize] = x;
        same_type(rt, &this, v)
    }, 2);
    rt.method(tap, "copyWithin", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let t = rel_index(num(rt, a, 0)?, tv.len);
        let s = if matches!(arg(a, 1), Value::Undef) { 0 } else { rel_index(num(rt, a, 1)?, tv.len) };
        let e = if matches!(arg(a, 2), Value::Undef) { tv.len } else { rel_index(num(rt, a, 2)?, tv.len) };
        let n = e.saturating_sub(s).min(tv.len - t);
        if n > 0 { let sz = tv.ty.size(); let mut b = tv.buf.borrow_mut(); let base = tv.off; b.copy_within(base + s * sz..base + (s + n) * sz, base + t * sz); }
        Ok(this)
    }, 2);
    rt.method(tap, "map", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let f = arg(a, 0); if !rt.is_callable(&f) { return rt.type_err("map precisa de uma função"); }
        let mut out = Vec::with_capacity(tv.len);
        for i in 0..tv.len { let x = tv.get(i).unwrap_or(Value::Undef); let r = rt.call(&f, arg(a, 1), &[x, Value::Num(i as f64), this.clone()])?; out.push(conv(rt, tv.ty, &r)?); }
        same_type(rt, &this, out)
    }, 1);
    rt.method(tap, "filter", |rt, this, a, _| {
        let tv = this_view(rt, &this)?;
        let f = arg(a, 0); if !rt.is_callable(&f) { return rt.type_err("filter precisa de uma função"); }
        let mut out = Vec::new();
        for i in 0..tv.len { let x = tv.get(i).unwrap_or(Value::Undef); if rt.call(&f, arg(a, 1), &[x.clone(), Value::Num(i as f64), this.clone()])?.truthy() { out.push(x); } }
        same_type(rt, &this, out)
    }, 1);
    // TypedArray.from / of
    rt.method(tac, "from", |rt, this, a, _| {
        let src = arg(a, 0);
        let it = rt.get(&src, &match &rt.sym_iterator { Value::Sym(k) => k.clone(), _ => Rc::from("") })?;
        let mut v = if rt.is_callable(&it) { rt.iterate(&src)? } else { let o = rt.to_object(&src)?; this_vec(rt, &Value::Obj(o))? };
        let f = arg(a, 1);
        if !f.is_nullish() { if !rt.is_callable(&f) { return rt.type_err("from: o segundo argumento precisa ser uma função"); } for (i, x) in v.iter_mut().enumerate() { *x = rt.call(&f, arg(a, 2), &[x.clone(), Value::Num(i as f64)])?; } }
        let arr = rt.new_array(v)?;
        rt.construct(&this, &[arr], None)
    }, 1);
    rt.method(tac, "of", |rt, this, a, _| { let arr = rt.new_array(a.to_vec())?; rt.construct(&this, &[arr], None) }, 0);

    // ───── os 11 construtores ─────
    for ty in ALL {
        let p = rt.alloc(Obj { proto: Some(tap), props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" });
        let c = rt.native(ty.name(), construct_typed, 3);
        if let Kind::Native(_, d) = &mut rt.obj_mut(c).kind { *d = Value::Num(ty.index() as f64); }
        rt.obj_mut(c).proto = Some(tac);
        rt.define(c, "prototype", Value::Obj(p), false);
        rt.define(p, "constructor", Value::Obj(c), false);
        rt.define(c, "BYTES_PER_ELEMENT", Value::Num(ty.size() as f64), false);
        rt.define(p, "BYTES_PER_ELEMENT", Value::Num(ty.size() as f64), false);
        rt.define(g, ty.name(), Value::Obj(c), false);
    }

    // ───── DataView ─────
    let (_, dvp) = ctor(rt, "DataView", |rt, this, a, _| {
        let Value::Obj(o) = this else { return rt.type_err("DataView precisa de 'new'") };
        if o == rt.global || !matches!(rt.obj(o).kind, Kind::Plain) { return rt.type_err("DataView precisa de 'new'"); }
        let src = arg(a, 0);
        let Some(b) = buffer_of(rt, &src) else { return rt.type_err("DataView precisa de um ArrayBuffer") };
        let total = b.borrow().len();
        let off = to_integer(rt.to_number(&arg(a, 1))?);
        if off < 0.0 || off as usize > total { return rt.range_err("deslocamento fora do buffer"); }
        let off = off as usize;
        let len = match arg(a, 2) { Value::Undef => total - off, v => { let n = to_integer(rt.to_number(&v)?); if n < 0.0 || off + n as usize > total { return rt.range_err("o DataView passa do fim do buffer"); } n as usize } };
        let bo = src.as_obj().unwrap();
        rt.obj_mut(o).kind = Kind::DataView(View { buf: b, buf_obj: bo, off, len, ty: Ta::U8 });
        rt.obj_mut(o).class = "DataView";
        Ok(this)
    }, 1, None);
    rt.getter(dvp, "buffer", |rt, this, _, _| { let v = this_dv(rt, &this)?; Ok(Value::Obj(v.buf_obj)) });
    rt.getter(dvp, "byteLength", |rt, this, _, _| { let v = this_dv(rt, &this)?; Ok(Value::Num(v.len as f64)) });
    rt.getter(dvp, "byteOffset", |rt, this, _, _| { let v = this_dv(rt, &this)?; Ok(Value::Num(v.off as f64)) });
    rt.obj_mut(dvp).props.set(wk.to_string_tag.clone(), PVal::Data(Value::str("DataView")), false);
    macro_rules! dv_rw {
        ($get:literal, $set:literal, $ty:expr) => {{
            rt.method(dvp, $get, |rt, this, a, _| {
                let dv = this_dv(rt, &this)?;
                let ty: Ta = $ty;
                let p = dv_index(rt, &dv, a, ty.size())?;
                let le = arg(a, 1).truthy();
                let b = dv.buf.borrow();
                Ok(crate::typed::decode(ty, &b[p..p + ty.size()], le))
            }, 1);
            rt.method(dvp, $set, |rt, this, a, _| {
                let dv = this_dv(rt, &this)?;
                let ty: Ta = $ty;
                let x = conv(rt, ty, &arg(a, 1))?;
                let p = dv_index(rt, &dv, a, ty.size())?;
                let le = arg(a, 2).truthy();
                let mut b = dv.buf.borrow_mut();
                crate::typed::encode(ty, &x, &mut b[p..p + ty.size()], le);
                Ok(Value::Undef)
            }, 2);
        }};
    }
    dv_rw!("getInt8", "setInt8", Ta::I8);
    dv_rw!("getUint8", "setUint8", Ta::U8);
    dv_rw!("getInt16", "setInt16", Ta::I16);
    dv_rw!("getUint16", "setUint16", Ta::U16);
    dv_rw!("getInt32", "setInt32", Ta::I32);
    dv_rw!("getUint32", "setUint32", Ta::U32);
    dv_rw!("getFloat32", "setFloat32", Ta::F32);
    dv_rw!("getFloat64", "setFloat64", Ta::F64);
    dv_rw!("getBigInt64", "setBigInt64", Ta::BI64);
    dv_rw!("getBigUint64", "setBigUint64", Ta::BU64);

    // ───── TextEncoder / TextDecoder (UTF-8) ─────
    let (_, tep) = ctor(rt, "TextEncoder", |_, this, _, _| Ok(this), 0, None);
    rt.define(tep, "encoding", Value::str("utf-8"), false);
    rt.method(tep, "encode", |rt, _, a, _| {
        let s = match arg(a, 0) { Value::Undef => String::new(), v => rt.to_string_lossy(&v) };
        let r = new_typed(rt, Ta::U8, s.len())?;
        let tv = view_of(rt, &r).unwrap();
        tv.buf.borrow_mut().copy_from_slice(s.as_bytes());
        Ok(r)
    }, 0);
    rt.method(tep, "encodeInto", |rt, _, a, _| {
        let s = match arg(a, 0) { Value::Undef => String::new(), v => rt.to_string_lossy(&v) };
        let Some(tv) = view_of(rt, &arg(a, 1)) else { return rt.type_err("encodeInto precisa de um Uint8Array") };
        let (mut read, mut written) = (0usize, 0usize);
        { let mut b = tv.buf.borrow_mut(); for c in s.chars() { let n = c.len_utf8(); if written + n > tv.len { break; } let mut tmp = [0u8; 4]; c.encode_utf8(&mut tmp); b[tv.off + written..tv.off + written + n].copy_from_slice(&tmp[..n]); written += n; read += c.len_utf16(); } }
        let o = rt.new_object()?;
        rt.define(o, "read", Value::Num(read as f64), true);
        rt.define(o, "written", Value::Num(written as f64), true);
        Ok(Value::Obj(o))
    }, 2);
    let (_, tdp) = ctor(rt, "TextDecoder", |rt, this, a, _| {
        if let Value::Obj(o) = &this { let l = match arg(a, 0) { Value::Undef => Rc::from("utf-8"), v => rt.to_str(&v)? }; let l = if l.eq_ignore_ascii_case("utf8") { Rc::from("utf-8") } else { Rc::from(l.to_ascii_lowercase().as_str()) }; rt.define(*o, "encoding", Value::Str(l), false); }
        Ok(this)
    }, 0, None);
    rt.define(tdp, "encoding", Value::str("utf-8"), false);
    rt.method(tdp, "decode", |rt, this, a, _| {
        let src = arg(a, 0);
        let bytes: Vec<u8> = if let Some(b) = buffer_of(rt, &src) { b.borrow().clone() }
            else if let Value::Obj(o) = &src { match &rt.obj(*o).kind {
                Kind::Typed(v) | Kind::DataView(v) => { let b = v.buf.borrow(); if v.alive() { b[v.off..v.off + v.byte_len()].to_vec() } else { Vec::new() } }
                _ => { let v = this_vec(rt, &src)?; let mut out = Vec::with_capacity(v.len()); for x in v { out.push(rt.to_number(&x)? as u8); } out }
            } } else { Vec::new() };
        let enc = rt.get(&this, "encoding")?;
        let latin1 = matches!(&enc, Value::Str(s) if matches!(&**s, "latin1" | "iso-8859-1" | "windows-1252" | "ascii" | "us-ascii"));
        let b = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) && !latin1 { &bytes[3..] } else { &bytes[..] };
        if latin1 { return ok_str(&b.iter().map(|&c| c as char).collect::<String>()); }
        ok_str(&String::from_utf8_lossy(b))
    }, 1);
}
