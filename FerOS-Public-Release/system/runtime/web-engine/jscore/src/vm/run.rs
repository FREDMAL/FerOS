//! A máquina que executa o bytecode ([`super::Code`]).
//!
//! Os registradores de todas as molduras ficam numa pilha só (`Rt::vms`): uma chamada reserva `nregs` posições no
//! topo e devolve na volta. Nada é alocado por chamada além disso (e do escopo do heap, quando a função tem um).
use super::*;
use crate::rt::{Ctl, Kind, PVal, Res, Rt, Scope, F_CONST, F_IMPORT, F_TDZ};
use crate::value::*;
use alloc::format;
use alloc::string::String;
use core::cell::RefCell;

/// Instruções executadas entre uma conferência do teto de passos e a seguinte (no máximo).
const PASSOS: u64 = 64;

/// Uma moldura: quem é, `this`, argumentos (para `arguments` e `...resto`).
pub struct Frame<'a> { pub callee: Oid, pub this: Value, pub args: &'a [Value], pub new_target: Value, pub arrow: bool, pub coro: bool }

/// C29: de onde a moldura começa: do início, ou de onde uma corrotina parou (com uma exceção ou um `return` injetado
/// pelo `throw()`/`return()` do gerador).
pub struct Start { pub pc: u32, pub depth: u16, pub inject: Inject }
pub enum Inject { No, Throw(Value), Return(Value) }
impl Start { pub const INICIO: Start = Start { pc: 0, depth: 0, inject: Inject::No }; }

/// C31: função de módulo (estrita)?
fn strict_fn(rt: &Rt, fo: crate::value::Oid) -> bool { matches!(&rt.obj(fo).kind, Kind::Closure(f, ..) if f.strict) }

fn type_name(v: &Value) -> &'static str {
    match v { Value::Undef => "undefined", Value::Null => "null", Value::Bool(_) => "boolean", Value::Num(_) => "number", Value::Str(_) => "string", Value::Sym(_) => "symbol", Value::Obj(_) => "object", Value::Big(_) => "bigint" }
}

fn new_scope(layout: &[(Name, u8)], parent: Rc<Scope>) -> Rc<Scope> {
    Rc::new(Scope { vars: RefCell::new(layout.iter().map(|(n, f)| (n.clone(), Value::Undef, *f)).collect()), parent: Some(parent), this: RefCell::new(None), func: None, new_target: Value::Undef, global: false })
}

#[inline]
fn up(env: &Rc<Scope>, hops: u16) -> &Rc<Scope> {
    let mut s = env;
    for _ in 0..hops { s = s.parent.as_ref().expect("escopo do bytecode fora do lugar"); }
    s
}

/// Pode usar o cache de propriedade com este objeto e esta chave (nada de propriedades "virtuais").
#[inline]
fn ic_kind_ok(k: &Kind) -> bool { !matches!(k, Kind::Proxy(..) | Kind::Node(_)) }
#[inline]
fn ic_key_ok(k: &str) -> bool { k != "length" && k != "prototype" && array_index(k).is_none() && !k.starts_with('\0') }

/// Roda uma função traduzida.
pub fn run(rt: &mut Rt, code: &Rc<Code>, env: Rc<Scope>, fr: &Frame) -> Res {
    let base = rt.vms.len();
    rt.vms.resize(base + code.nregs as usize, Value::Undef);
    let n = fr.args.len().min(code.nparams as usize);
    for i in 0..n { rt.vms[base + i] = fr.args[i].clone(); }
    let r = exec(rt, code, env, fr, base, Start::INICIO);
    rt.vms.truncate(base);
    r
}

// SEGURANÇA: a tradução só usa registradores abaixo de `nregs`, e `run` reservou `base..base+nregs` em `vms` durante a
// moldura inteira (as molduras de dentro crescem e encolhem só acima). O endereço é relido a cada acesso: uma chamada
// de dentro pode realocar `vms`.
/// Como [`run`], com os argumentos lidos dos registradores `at..at+n` de quem chamou.
pub fn run_at(rt: &mut Rt, code: &Rc<Code>, env: Rc<Scope>, fr: &Frame, at: usize, n: usize) -> Res {
    let base = rt.vms.len();
    rt.vms.resize(base + code.nregs as usize, Value::Undef);
    for i in 0..n.min(code.nparams as usize) { let v = rt.vms[at + i].clone(); rt.vms[base + i] = v; }
    let r = exec(rt, code, env, fr, base, Start::INICIO);
    rt.vms.truncate(base);
    r
}

macro_rules! reg { ($rt:ident, $b:ident, $r:expr) => { *unsafe { $rt.vms.get_unchecked($b + $r as usize) } } }
macro_rules! set { ($rt:ident, $b:ident, $r:expr, $v:expr) => { { let v = $v; *unsafe { $rt.vms.get_unchecked_mut($b + $r as usize) } = v; } } }

/// ToInt32 sem `fmod` no caso comum (inteiro que cabe).
#[inline(always)]
fn i32_of(p: f64) -> i32 { if p.abs() < 2147483648.0 { p as i32 } else { to_int32(p) } }
#[inline(always)]
fn u32_of(p: f64) -> u32 { if (0.0..4294967296.0).contains(&p) { p as u32 } else { to_uint32(p) } }

pub fn exec(rt: &mut Rt, code: &Rc<Code>, mut env: Rc<Scope>, fr: &Frame, b: usize, start: Start) -> Res {
    let ops = &code.ops[..];
    let mut pc: usize = start.pc as usize;
    let mut depth: u16 = start.depth;
    // C29: `throw()`/`return()` de um gerador parado: entra direto no tratamento, como se o `yield` tivesse lançado
    let mut pending: Option<Ctl> = match start.inject { Inject::No => None, Inject::Throw(v) => Some(Ctl::Throw(v)), Inject::Return(v) => Some(Ctl::Return(v)) };
    // a entrada conta como uma instrução (cobrada junto na volta do laço ou no `return`)
    let mut n: u64 = 1;
    // teto já estourado (outro script da mesma fase gastou tudo): para logo, sem rodar nada
    if rt.used >= rt.budget || rt.steps >= rt.step_limit { rt.charge(1)?; n = 0; }
    loop {
        let err: Ctl = if let Some(e) = pending.take() { e } else { 'exec: loop {
            macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => break 'exec e } } }
            // SEGURANÇA: toda função termina em `Ret` e todo salto aponta para dentro de `ops` (a tradução garante)
            let op = *unsafe { ops.get_unchecked(pc) };
            pc += 1;
            n += 1;
            match op {
                Op::Undef(d) => set!(rt, b, d, Value::Undef),
                Op::Null(d) => set!(rt, b, d, Value::Null),
                Op::Bool(d, x) => set!(rt, b, d, Value::Bool(x)),
                Op::Num(d, x) => set!(rt, b, d, Value::Num(x)),
                Op::Str(d, k) => set!(rt, b, d, Value::Str(code.strs[k as usize].clone())),
                Op::Mov(d, s) => { let v = reg!(rt, b, s).clone(); set!(rt, b, d, v); }
                Op::This(d) => set!(rt, b, d, fr.this.clone()),
                Op::ThisDyn(d) => { let v = tri!(rt.this_of(&env)); set!(rt, b, d, v); }
                Op::Callee(d) => set!(rt, b, d, Value::Obj(fr.callee)),
                Op::NewTarget(d) => {
                    let v = if fr.arrow { rt.enclosing_func(&env).map(|(_, s)| s.new_target.clone()).unwrap_or(Value::Undef) } else { fr.new_target.clone() };
                    set!(rt, b, d, v);
                }
                Op::GetEnv(d, h, i) => {
                    let s = up(&env, h);
                    let vs = s.vars.borrow();
                    let x = &vs[i as usize];
                    if x.2 & F_TDZ != 0 { let m = format!("'{}' usada antes de ser declarada", x.0); drop(vs); break 'exec tri_err(rt.ref_err::<()>(&m)); }
                    let v = x.1.clone();
                    drop(vs);
                    set!(rt, b, d, v);
                }
                Op::SetEnv(src, h, i) => {
                    let v = reg!(rt, b, src).clone();
                    let s = up(&env, h);
                    let mut vs = s.vars.borrow_mut();
                    let x = &mut vs[i as usize];
                    if x.2 & F_TDZ != 0 { let m = format!("'{}' usada antes de ser declarada", x.0); drop(vs); break 'exec tri_err(rt.ref_err::<()>(&m)); }
                    if x.2 & F_CONST != 0 { let m = format!("'{}' é constante", x.0); drop(vs); break 'exec tri_err(rt.type_err::<()>(&m)); }
                    x.1 = v;
                }
                Op::InitEnv(src, h, i, fl) => {
                    let v = reg!(rt, b, src).clone();
                    let s = up(&env, h);
                    let mut vs = s.vars.borrow_mut();
                    let x = &mut vs[i as usize];
                    x.1 = v;
                    x.2 = fl;
                }
                Op::GetName(d, k, c) => { let v = tri!(get_name(rt, code, &env, k, c)); set!(rt, b, d, v); }
                Op::TypeofName(d, k) => {
                    let name = code.strs[k as usize].clone();
                    let v = match rt.lookup_var(&name, &env) { Ok(v) => Value::str(rt.typeof_(&v)), Err(Ctl::Throw(_)) => Value::str("undefined"), Err(e) => break 'exec e };
                    set!(rt, b, d, v);
                }
                Op::SetName(s, k, c) => { let v = reg!(rt, b, s).clone(); tri!(set_name(rt, code, &env, k, c, v)); }
                Op::DeclGlobalVar(k) => {
                    let name = code.strs[k as usize].clone();
                    let g = rt.global;
                    if !rt.has_property(g, &name) { rt.obj_mut(g).props.set(name, PVal::Data(Value::Undef), true); }
                }
                Op::SetGlobalVar(s, k) => { let v = reg!(rt, b, s).clone(); let g = rt.global; rt.obj_mut(g).props.set(code.strs[k as usize].clone(), PVal::Data(v), true); }
                Op::DeclLex(k, fl) => { let gs = rt.gscope.clone(); gs.declare(&code.strs[k as usize], Value::Undef, fl); }
                Op::InitLex(s, k, fl) => { let v = reg!(rt, b, s).clone(); let gs = rt.gscope.clone(); gs.declare(&code.strs[k as usize], v, fl); }
                Op::PushScope(l) => { env = new_scope(&code.layouts[l as usize], env); depth += 1; }
                Op::PushFnScope(l) => {
                    let lay = &code.layouts[l as usize];
                    env = Rc::new(Scope { vars: RefCell::new(lay.iter().map(|(n, f)| (n.clone(), Value::Undef, *f)).collect()), parent: Some(env),
                        this: RefCell::new(if fr.arrow { None } else { Some(fr.this.clone()) }), func: Some(fr.callee), new_target: fr.new_target.clone(), global: false });
                    depth += 1;
                }
                Op::PopScope => { env = env.parent.clone().expect("escopo do bytecode fora do lugar"); depth -= 1; }
                Op::CloneScope => {
                    let vars = env.vars.borrow().clone();
                    let s = Rc::new(Scope { vars: RefCell::new(vars), parent: env.parent.clone(), this: RefCell::new(None), func: None, new_target: Value::Undef, global: false });
                    env = s;
                }
                Op::Bin(o, d, x, y) => {
                    let v = if let (Value::Num(p), Value::Num(q)) = (&reg!(rt, b, x), &reg!(rt, b, y)) {
                        let (p, q) = (*p, *q);
                        match o {
                            Bin::Add => Value::Num(p + q), Bin::Sub => Value::Num(p - q), Bin::Mul => Value::Num(p * q), Bin::Div => Value::Num(p / q),
                            Bin::Mod => Value::Num(if p >= 0.0 && q > 0.0 && p < 9007199254740992.0 && q < 9007199254740992.0 && p.fract() == 0.0 && q.fract() == 0.0 { ((p as u64) % (q as u64)) as f64 } else { libm::fmod(p, q) }),
                            Bin::Lt => Value::Bool(p < q), Bin::Gt => Value::Bool(p > q), Bin::Le => Value::Bool(p <= q), Bin::Ge => Value::Bool(p >= q),
                            Bin::SEq | Bin::Eq => Value::Bool(p == q), Bin::SNe | Bin::Ne => Value::Bool(p != q),
                            Bin::BAnd => Value::Num((i32_of(p) & i32_of(q)) as f64), Bin::BOr => Value::Num((i32_of(p) | i32_of(q)) as f64),
                            Bin::BXor => Value::Num((i32_of(p) ^ i32_of(q)) as f64),
                            Bin::Shl => Value::Num(i32_of(p).wrapping_shl(u32_of(q) & 31) as f64), Bin::Shr => Value::Num((i32_of(p) >> (u32_of(q) & 31)) as f64),
                            Bin::UShr => Value::Num((u32_of(p) >> (u32_of(q) & 31)) as f64),
                            Bin::Pow => Value::Num(crate::rt::pow(p, q)),
                            Bin::In | Bin::InstOf => { let (xv, yv) = (reg!(rt, b, x).clone(), reg!(rt, b, y).clone()); tri!(rt.binop(o.text(), &xv, &yv)) }
                        }
                    } else {
                        let (xv, yv) = (reg!(rt, b, x).clone(), reg!(rt, b, y).clone());
                        match o {
                            Bin::SEq => Value::Bool(xv == yv),
                            Bin::SNe => Value::Bool(xv != yv),
                            _ => tri!(rt.binop(o.text(), &xv, &yv)),
                        }
                    };
                    set!(rt, b, d, v);
                }
                Op::Not(d, s) => { let v = !reg!(rt, b, s).truthy(); set!(rt, b, d, Value::Bool(v)); }
                Op::Neg(d, s) => { let v = match &reg!(rt, b, s) { Value::Num(x) => Value::Num(-*x), other => { let o = other.clone(); match tri!(rt.to_numeric(&o)) { Value::Big(x) => Value::Big(alloc::rc::Rc::new(x.neg())), n => Value::Num(-tri!(rt.to_number(&n))) } } }; set!(rt, b, d, v); }
                Op::ToNumeric(d, s) => { let v = match &reg!(rt, b, s) { Value::Num(x) => Value::Num(*x), other => { let o = other.clone(); tri!(rt.to_numeric(&o)) } }; set!(rt, b, d, v); }
                Op::Big(d, k) => { let v = crate::bigint::BigInt::parse(&code.strs[k as usize], 10).unwrap_or_default(); set!(rt, b, d, Value::Big(alloc::rc::Rc::new(v))); }
                Op::ToNum(d, s) => { let v = match &reg!(rt, b, s) { Value::Num(x) => *x, other => { let o = other.clone(); tri!(rt.to_number(&o)) } }; set!(rt, b, d, Value::Num(v)); }
                Op::BitNot(d, s) => { let v = match &reg!(rt, b, s) { Value::Num(x) => Value::Num(!to_int32(*x) as f64), other => { let o = other.clone(); match tri!(rt.to_numeric(&o)) { Value::Big(x) => Value::Big(alloc::rc::Rc::new(x.not())), n => Value::Num(!to_int32(tri!(rt.to_number(&n))) as f64) } } }; set!(rt, b, d, v); }
                Op::Typeof(d, s) => { let t = rt.typeof_(&reg!(rt, b, s)); set!(rt, b, d, Value::str(t)); }
                Op::Inc(d, s, x) => { let v = match &reg!(rt, b, s) { Value::Num(v) => Value::Num(*v + x), Value::Big(v) => Value::Big(alloc::rc::Rc::new(v.add(&crate::bigint::BigInt::from_i64(x as i64)))), _ => Value::Num(f64::NAN) }; set!(rt, b, d, v); }
                Op::Jmp(t) => pc = t as usize,
                Op::JmpT(r, t) => if reg!(rt, b, r).truthy() { pc = t as usize },
                Op::JmpF(r, t) => if !reg!(rt, b, r).truthy() { pc = t as usize },
                Op::JmpNullish(r, t) => if reg!(rt, b, r).is_nullish() { pc = t as usize },
                Op::JmpNotUndef(r, t) => if !matches!(reg!(rt, b, r), Value::Undef) { pc = t as usize },
                Op::Loop(t) => { if n >= PASSOS { tri!(rt.charge(n)); n = 0; } pc = t as usize; }
                Op::NewObj(d) => { let o = tri!(rt.new_object()); set!(rt, b, d, Value::Obj(o)); }
                Op::NewArr(d) => { let a = tri!(rt.new_array(Vec::new())); set!(rt, b, d, a); }
                Op::ArrPush(a, v) => { let x = reg!(rt, b, v).clone(); if let Value::Obj(o) = reg!(rt, b, a) { if let Kind::Array(arr) = &mut rt.obj_mut(o).kind { arr.push(x); } } }
                Op::ArrHole(a) => { if let Value::Obj(o) = reg!(rt, b, a) { if let Kind::Array(arr) = &mut rt.obj_mut(o).kind { arr.push(Value::hole()); } } }
                Op::ArrSpread(a, v) => {
                    let x = reg!(rt, b, v).clone();
                    let items = tri!(rt.iterate(&x));
                    if let Value::Obj(o) = reg!(rt, b, a) { if let Kind::Array(arr) = &mut rt.obj_mut(o).kind { arr.extend(items); } }
                }
                Op::GetProp(d, o, k, c) => {
                    let v = tri!(get_prop(rt, code, pc - 1, &reg!(rt, b, o).clone(), k, c));
                    set!(rt, b, d, v);
                }
                Op::SetProp(o, k, v, c) => {
                    let (ov, vv) = (reg!(rt, b, o).clone(), reg!(rt, b, v).clone());
                    tri!(set_prop(rt, code, &ov, k, vv, c));
                }
                Op::GetIdx(d, o, k) => {
                    let fast = match (&reg!(rt, b, o), &reg!(rt, b, k)) {
                        (Value::Obj(ob), Value::Num(i)) if *i >= 0.0 && i.fract() == 0.0 => match &rt.obj(*ob).kind { Kind::Array(a) => Some(a.get(*i as usize).cloned().unwrap_or(Value::Undef).unhole()), Kind::Typed(tv) => Some(tv.get(*i as usize).unwrap_or(Value::Undef)), _ => None },
                        _ => None,
                    };
                    let v = match fast {
                        Some(v) => v,
                        None => {
                            let (ov, kv) = (reg!(rt, b, o).clone(), reg!(rt, b, k).clone());
                            if ov.is_nullish() {
                                let ks = rt.to_string_lossy(&kv);
                                let m = format!("não dá para ler '{ks}' de {} ({})", type_name(&ov), err_name(code, pc - 1));
                                break 'exec tri_err(rt.type_err::<()>(&m));
                            }
                            let key = tri!(rt.key_of(&kv));
                            tri!(rt.get(&ov, &key))
                        }
                    };
                    set!(rt, b, d, v);
                }
                Op::SetIdx(o, k, v) => {
                    let x = reg!(rt, b, v).clone();
                    let done = match (&reg!(rt, b, o), &reg!(rt, b, k)) {
                        (Value::Obj(ob), Value::Num(i)) if *i >= 0.0 && i.fract() == 0.0 => {
                            let ob = *ob; let i = *i as usize;
                            match &mut rt.obj_mut(ob).kind {
                                Kind::Array(a) if i < a.len() => { a[i] = x.clone(); true }
                                // C31: número em array tipado de números: grava direto
                                Kind::Typed(tv) if !tv.ty.is_big() && matches!(x, Value::Num(_)) => { tv.set_raw(i, &x); true }
                                _ => false
                            }
                        }
                        _ => false,
                    };
                    if !done {
                        let (ov, kv) = (reg!(rt, b, o).clone(), reg!(rt, b, k).clone());
                        let key = tri!(rt.key_of(&kv));
                        if ov.is_nullish() { let m = format!("não dá para definir '{key}' em {}", type_name(&ov)); break 'exec tri_err(rt.type_err::<()>(&m)); }
                        tri!(rt.put(&ov, &key, x));
                    }
                }
                Op::DefProp(o, k, v) => {
                    let (kv, x) = (reg!(rt, b, k).clone(), reg!(rt, b, v).clone());
                    let key = tri!(rt.key_of(&kv));
                    if let Value::Obj(ob) = reg!(rt, b, o) { rt.obj_mut(ob).props.set(key, PVal::Data(x), true); }
                }
                Op::DefAcc(o, k, f, is_get) => {
                    let kv = reg!(rt, b, k).clone();
                    let key = tri!(rt.key_of(&kv));
                    let fo = reg!(rt, b, f).as_obj();
                    if let Value::Obj(ob) = reg!(rt, b, o) {
                        let cur = rt.obj(ob).props.get(&key).map(|s| s.val.clone());
                        let (g, s) = match cur { Some(PVal::Acc(g, s)) => (g, s), _ => (None, None) };
                        let val = if is_get { PVal::Acc(fo, s) } else { PVal::Acc(g, fo) };
                        rt.obj_mut(ob).props.set(key, val, true);
                    }
                }
                Op::ObjSpread(o, v) => {
                    let (ov, x) = (reg!(rt, b, o).clone(), reg!(rt, b, v).clone());
                    let Value::Obj(ob) = ov else { continue };
                    match &x {
                        Value::Obj(src) => for key in rt.keys(*src, true) { let y = tri!(rt.get(&x, &key)); rt.obj_mut(ob).props.set(key, PVal::Data(y), true); },
                        Value::Str(s) => for (i, c) in s.chars().enumerate() { let cs = alloc::string::ToString::to_string(&c); rt.define(ob, &format!("{i}"), Value::Str(Rc::from(cs.as_str())), true); },
                        _ => {}
                    }
                }
                Op::SetProtoLit(o, v) => {
                    let x = reg!(rt, b, v).clone();
                    if let Value::Obj(ob) = reg!(rt, b, o) { match x { Value::Obj(p) => rt.obj_mut(ob).proto = Some(p), Value::Null => rt.obj_mut(ob).proto = None, _ => {} } }
                }
                Op::Delete(d, o, k) => {
                    let (ov, kv) = (reg!(rt, b, o).clone(), reg!(rt, b, k).clone());
                    let key = tri!(rt.key_of(&kv));
                    let r = match ov { Value::Obj(ob) => tri!(rt.delete_prop(ob, &key)), _ => true };
                    set!(rt, b, d, Value::Bool(r));
                }
                Op::Closure(d, i) => { let v = closure(rt, code, &env, i, None); set!(rt, b, d, v); }
                Op::Method(d, i, h) => { let home = reg!(rt, b, h).as_obj(); let v = closure(rt, code, &env, i, home); set!(rt, b, d, v); }
                Op::SetFnName(f, k) => {
                    let kv = reg!(rt, b, k).clone();
                    if let Value::Obj(fo) = reg!(rt, b, f) { let name = match &kv { Value::Str(s) => s.clone(), other => { let o = other.clone(); tri!(rt.key_of(&o)) } }; rt.define(fo, "name", Value::Str(name), false); }
                }
                Op::Call(d, f, t, a, argc, en) => {
                    if n >= PASSOS { tri!(rt.charge(n)); n = 0; }
                    let fv = reg!(rt, b, f).clone();
                    if !rt.is_callable(&fv) { let m = format!("{} não é uma função", code.strs[en as usize]); break 'exec tri_err(rt.type_err::<()>(&m)); }
                    let tv = reg!(rt, b, t).clone();
                    // closure traduzida que não usa `arguments`/`...resto`: os argumentos vão direto de registrador para registrador
                    let direto = if let Value::Obj(fo) = &fv { match &rt.obj(*fo).kind {
                        Kind::Closure(func, scope, _, None, _) if !func.generator && !func.is_async => match func.bc.get() { Some(Some(c)) if !c.uses_args => Some((*fo, c.clone(), scope.clone(), func.arrow)), _ => None },
                        _ => None,
                    } } else { None };
                    let r = match direto {
                        Some((fo, c2, sc2, arrow)) => {
                            rt.depth += 1;
                            if rt.depth > crate::rt::MAX_CALL_DEPTH { rt.depth -= 1; break 'exec tri_err(rt.range_err::<()>("pilha de chamadas cheia (recursão demais)")); }
                            let this = if arrow { Value::Undef } else if tv.is_nullish() && !strict_fn(rt, fo) { Value::Obj(rt.global) } else { tv };
                            let fr2 = Frame { callee: fo, this, args: &[], new_target: Value::Undef, arrow, coro: false };
                            let r = run_at(rt, &c2, sc2, &fr2, b + a as usize, argc as usize);
                            rt.depth -= 1;
                            tri!(r)
                        }
                        None => tri!(call_with(rt, b + a as usize, argc as usize, |rt, args| call_fast(rt, &fv, tv, args))),
                    };
                    set!(rt, b, d, r);
                }
                Op::CallArr(d, f, t, a, en) => {
                    let fv = reg!(rt, b, f).clone();
                    if !rt.is_callable(&fv) { let m = format!("{} não é uma função", code.strs[en as usize]); break 'exec tri_err(rt.type_err::<()>(&m)); }
                    let tv = reg!(rt, b, t).clone();
                    let args = arr_items(rt, &reg!(rt, b, a).clone());
                    let r = tri!(rt.call(&fv, tv, &args));
                    set!(rt, b, d, r);
                }
                Op::New(d, f, a, argc, en) => {
                    let fv = reg!(rt, b, f).clone();
                    if !rt.is_callable(&fv) { let m = format!("{} não é um construtor", code.strs[en as usize]); break 'exec tri_err(rt.type_err::<()>(&m)); }
                    let r = tri!(call_with(rt, b + a as usize, argc as usize, |rt, args| rt.construct(&fv, args, None)));
                    set!(rt, b, d, r);
                }
                Op::NewArr2(d, f, a, en) => {
                    let fv = reg!(rt, b, f).clone();
                    if !rt.is_callable(&fv) { let m = format!("{} não é um construtor", code.strs[en as usize]); break 'exec tri_err(rt.type_err::<()>(&m)); }
                    let args = arr_items(rt, &reg!(rt, b, a).clone());
                    let r = tri!(rt.construct(&fv, &args, None));
                    set!(rt, b, d, r);
                }
                Op::SuperCall(d, a) => {
                    let args = arr_items(rt, &reg!(rt, b, a).clone());
                    let r = tri!(rt.super_call(&args, &env));
                    set!(rt, b, d, r);
                }
                Op::SuperGet(d, k) => {
                    let kv = reg!(rt, b, k).clone();
                    let key = tri!(rt.key_of(&kv));
                    let r = tri!(rt.super_get(&key, &env));
                    set!(rt, b, d, r);
                }
                Op::Ret(r) => { if n > 0 { rt.charge(n)?; } return Ok(reg!(rt, b, r).clone()); }
                Op::Throw(r) => break 'exec Ctl::Throw(reg!(rt, b, r).clone()),
                Op::TypeErr(k) => { let m = code.strs[k as usize].clone(); break 'exec tri_err(rt.type_err::<()>(&m)); }
                Op::RefErr(k) => { let m = code.strs[k as usize].clone(); break 'exec tri_err(rt.ref_err::<()>(&m)); }
                Op::ToArr(d, s) => {
                    let x = reg!(rt, b, s).clone();
                    let items = tri!(rt.iterate(&x));
                    let a = tri!(rt.new_array(items));
                    set!(rt, b, d, a);
                }
                Op::ForInKeys(d, s) => {
                    let x = reg!(rt, b, s).clone();
                    let keys = tri!(rt.for_in_keys(&x));
                    let a = tri!(rt.new_array(keys));
                    set!(rt, b, d, a);
                }
                Op::ArrNext(d, a, i, end) => {
                    let idx = match reg!(rt, b, i) { Value::Num(x) => x as usize, _ => 0 };
                    let item = match &reg!(rt, b, a) { Value::Obj(o) => match &rt.obj(*o).kind { Kind::Array(v) => v.get(idx).cloned().map(Value::unhole), _ => None }, _ => None };
                    match item {
                        Some(v) => { set!(rt, b, d, v); set!(rt, b, i, Value::Num((idx + 1) as f64)); }
                        None => pc = end as usize,
                    }
                }
                Op::ArrRest(d, a, from) => {
                    let items = arr_items(rt, &reg!(rt, b, a).clone());
                    let r = tri!(rt.new_array(items.get(from as usize..).map(|s| s.to_vec()).unwrap_or_default()));
                    set!(rt, b, d, r);
                }
                Op::GetI(d, a, i) => {
                    let v = match &reg!(rt, b, a) { Value::Obj(o) => match &rt.obj(*o).kind { Kind::Array(v) => v.get(i as usize).cloned().unwrap_or(Value::Undef).unhole(), _ => Value::Undef }, _ => Value::Undef };
                    set!(rt, b, d, v);
                }
                Op::Args(d) => { let a = tri!(rt.new_array(fr.args.to_vec())); set!(rt, b, d, a); }
                Op::Rest(d, from) => { let a = tri!(rt.new_array(fr.args.get(from as usize..).map(|s| s.to_vec()).unwrap_or_default())); set!(rt, b, d, a); }
                Op::ObjRest(d, s, u) => {
                    let (src, used) = (reg!(rt, b, s).clone(), arr_items(rt, &reg!(rt, b, u).clone()));
                    let mut skip: Vec<Rc<str>> = Vec::new();
                    for k in &used { skip.push(tri!(rt.key_of(k))); }
                    let o = tri!(rt.new_object());
                    if let Value::Obj(so) = &src { for k in rt.keys(*so, true) { if !skip.contains(&k) { let x = tri!(rt.get(&src, &k)); rt.define(o, &k, x, true); } } }
                    set!(rt, b, d, Value::Obj(o));
                }
                Op::CheckCoercible(r) => {
                    if reg!(rt, b, r).is_nullish() { break 'exec tri_err(rt.type_err::<()>("não dá para desestruturar undefined/null")); }
                }
                Op::ToKey(d, s) => {
                    let v = reg!(rt, b, s).clone();
                    if !matches!(v, Value::Str(_) | Value::Sym(_)) { let k = tri!(rt.key_of(&v)); set!(rt, b, d, Rt::key_value(&k)); }
                    else if d != s { set!(rt, b, d, v); }
                }
                Op::StrCat(d, x, y) => {
                    let (xv, yv) = (reg!(rt, b, x).clone(), reg!(rt, b, y).clone());
                    let (p, q) = (tri!(rt.to_str(&xv)), tri!(rt.to_str(&yv)));
                    let mut s = String::with_capacity(p.len() + q.len());
                    s.push_str(&p); s.push_str(&q);
                    set!(rt, b, d, Value::Str(Rc::from(s.as_str())));
                }
                Op::Regex(d, s, f) => { let v = tri!(crate::builtins::new_regexp(rt, &code.strs[s as usize], &code.strs[f as usize])); set!(rt, b, d, v); }
                Op::Await(d, s) => {
                    let v = reg!(rt, b, s).clone();
                    // C29: numa corrotina a função para de verdade e volta quando a promessa decidir
                    if fr.coro { if n > 0 { rt.charge(n)?; } return suspend(rt, pc, depth, &env, d, 0, SuspKind::Await, v); }
                    let r = tri!(crate::builtins::await_value(rt, v)); set!(rt, b, d, r);
                }
                Op::Class(d, i) => { let c = code.classes[i as usize].clone(); let v = tri!(rt.eval_class(&c, &env)); set!(rt, b, d, v); }
                Op::TagArr(d, i) => {
                    let parts = &code.tmpl[i as usize];
                    let strs = tri!(rt.new_array(parts.iter().map(|p| Value::Str(p.clone())).collect()));
                    let raw = tri!(rt.new_array(parts.iter().map(|p| Value::Str(p.clone())).collect()));
                    if let Value::Obj(o) = &strs { rt.define(*o, "raw", raw, false); }
                    set!(rt, b, d, strs);
                }
                Op::EndFin(c, v, t) => {
                    let comp = match reg!(rt, b, c) { Value::Num(x) => x as usize, _ => 0 };
                    match comp {
                        0 => {}
                        1 => break 'exec Ctl::Throw(reg!(rt, b, v).clone()),
                        k => {
                            let to = code.tables[t as usize][k - 2];
                            if to == u32::MAX { if n > 0 { rt.charge(n)?; } return Ok(reg!(rt, b, v).clone()); }
                            pc = to as usize;
                        }
                    }
                }
                Op::GenStart => { if n > 0 { rt.charge(n)?; } return suspend(rt, pc, depth, &env, 0, 0, SuspKind::Start, Value::Undef); }
                Op::Yield(d, s) => {
                    if n > 0 { rt.charge(n)?; }
                    let v = reg!(rt, b, s).clone();
                    return suspend(rt, pc, depth, &env, d, 0, SuspKind::Yield, v);
                }
                Op::YieldDel(d, s, m) => {
                    if n > 0 { rt.charge(n)?; }
                    let v = reg!(rt, b, s).clone();
                    return suspend(rt, pc, depth, &env, d, m, SuspKind::YieldDel, v);
                }
                Op::GetIter(it, nx, s, asy) => {
                    let src = reg!(rt, b, s).clone();
                    let (i, f) = tri!(crate::vm::coro::get_iter(rt, &src, asy));
                    set!(rt, b, it, i); set!(rt, b, nx, f);
                }
                Op::DelStep(r, it, nx, recv, m) => {
                    let (iv, nv, rv) = (reg!(rt, b, it).clone(), reg!(rt, b, nx).clone(), reg!(rt, b, recv).clone());
                    let mode = match reg!(rt, b, m) { Value::Num(x) => x as u8, _ => 0 };
                    let (res, mode2) = tri!(crate::vm::coro::del_step(rt, &iv, &nv, rv, mode));
                    set!(rt, b, r, res);
                    if mode2 != mode { set!(rt, b, m, Value::Num(mode2 as f64)); }
                }
                Op::ResDone(d, r) => {
                    let rv = reg!(rt, b, r).clone();
                    if !matches!(rv, Value::Obj(_)) { break 'exec tri_err(rt.type_err::<()>("o resultado do iterador não é um objeto")); }
                    let dv = tri!(rt.get(&rv, "done"));
                    set!(rt, b, d, Value::Bool(dv.truthy()));
                }
                Op::IterInit(it, nx, s) => {
                    let src = reg!(rt, b, s).clone();
                    let (i, f) = tri!(crate::vm::coro::iter_init(rt, &src));
                    set!(rt, b, it, i); set!(rt, b, nx, f);
                }
                Op::IterNext(d, it, nx, i, end) => {
                    if matches!(reg!(rt, b, nx), Value::Undef) {
                        // array: por posição (como antes)
                        let idx = match reg!(rt, b, i) { Value::Num(x) => x as usize, _ => 0 };
                        let item = match &reg!(rt, b, it) { Value::Obj(o) => match &rt.obj(*o).kind { Kind::Array(v) => v.get(idx).cloned().map(Value::unhole), _ => None }, _ => None };
                        match item {
                            Some(v) => { set!(rt, b, d, v); set!(rt, b, i, Value::Num((idx + 1) as f64)); }
                            None => pc = end as usize,
                        }
                    } else {
                        if n >= PASSOS { tri!(rt.charge(n)); n = 0; }
                        let (iv, nv) = (reg!(rt, b, it).clone(), reg!(rt, b, nx).clone());
                        match tri!(crate::vm::coro::iter_step(rt, &iv, &nv)) {
                            Some(v) => set!(rt, b, d, v),
                            None => { set!(rt, b, nx, Value::Undef); set!(rt, b, it, Value::Undef); pc = end as usize; }
                        }
                    }
                }
                Op::IterClose(it, nx, c) => {
                    if !matches!(reg!(rt, b, nx), Value::Undef) {
                        let iv = reg!(rt, b, it).clone();
                        let thrown = matches!(reg!(rt, b, c), Value::Num(x) if x == 1.0);
                        tri!(crate::vm::coro::iter_close(rt, &iv, thrown));
                    }
                }
                Op::IterTake(d, s, k, rest) => {
                    let src = reg!(rt, b, s).clone();
                    let items = tri!(rt.iter_take(&src, k as usize, rest));
                    let a = tri!(rt.new_array(items));
                    set!(rt, b, d, a);
                }
                Op::AsyncIterClose(d, it, c) => {
                    let iv = reg!(rt, b, it).clone();
                    let thrown = matches!(reg!(rt, b, c), Value::Num(x) if x == 1.0);
                    let r = if thrown || matches!(iv, Value::Undef) { Value::Undef } else {
                        let f = tri!(rt.get(&iv, "return"));
                        if f.is_nullish() { Value::Undef } else { tri!(rt.call(&f, iv, &[])) }
                    };
                    set!(rt, b, d, r);
                }
            }
        } };
        // C29: `return()` injetado num gerador parado: passa pelos `finally` abertos (código 2 = retorno)
        if let Ctl::Return(v) = err {
            let at = (pc - 1) as u32;
            let Some(h) = code.handlers.iter().find(|h| h.comp.is_some() && h.start <= at && at < h.end) else { if n > 0 { rt.charge(n)?; } return Ok(v) };
            while depth > h.depth { env = env.parent.clone().expect("escopo do bytecode fora do lugar"); depth -= 1; }
            set!(rt, b, h.reg, v);
            if let Some(c) = h.comp { set!(rt, b, c, Value::Num(2.0)); }
            pc = h.target as usize;
            continue;
        }
        // erro: um `try` desta função pega (exceções; paradas forçadas nunca)
        let Ctl::Throw(v) = err else { return Err(err) };
        let at = (pc - 1) as u32;
        let Some(h) = code.handlers.iter().find(|h| h.start <= at && at < h.end) else { return Err(Ctl::Throw(v)) };
        while depth > h.depth { env = env.parent.clone().expect("escopo do bytecode fora do lugar"); depth -= 1; }
        set!(rt, b, h.reg, v);
        if let Some(c) = h.comp { set!(rt, b, c, Value::Num(1.0)); }
        pc = h.target as usize;
    }
}

/// Para a corrotina: guarda onde recomeça (quem chamou, em `coro.rs`, pega na hora) e devolve o valor.
#[allow(clippy::too_many_arguments)]
fn suspend(rt: &mut Rt, pc: usize, depth: u16, env: &Rc<Scope>, dst: R, mreg: R, kind: SuspKind, v: Value) -> Res {
    rt.suspend = Some(Susp { pc: pc as u32, depth, env: env.clone(), dst, mreg, kind });
    Ok(v)
}

#[inline]
fn tri_err<T>(r: Res<T>) -> Ctl { match r { Err(e) => e, Ok(_) => Ctl::Abort("erro interno do bytecode".into()) } }

fn err_name(code: &Code, pc: usize) -> Rc<str> {
    code.errnames.iter().find(|x| x.0 as usize == pc).map(|x| code.strs[x.1 as usize].clone()).unwrap_or_else(|| Rc::from("a expressão"))
}

/// Itens de um array (argumentos com `...`).
fn arr_items(rt: &Rt, v: &Value) -> Vec<Value> {
    match v { Value::Obj(o) => match &rt.obj(*o).kind { Kind::Array(a) => a.iter().map(|x| x.clone().unhole()).collect(), _ => Vec::new() }, _ => Vec::new() }
}

/// Chama `f` com os argumentos que estão nos registradores `at..at+n`, sem alocar (até 8).
#[inline]
fn call_with(rt: &mut Rt, at: usize, n: usize, f: impl FnOnce(&mut Rt, &[Value]) -> Res) -> Res {
    if n <= 8 {
        let mut buf: [Value; 8] = core::array::from_fn(|_| Value::Undef);
        for i in 0..n { buf[i] = rt.vms[at + i].clone(); }
        f(rt, &buf[..n])
    } else {
        let v: Vec<Value> = rt.vms[at..at + n].to_vec();
        f(rt, &v)
    }
}

/// Chamada: closure já traduzida (sem classe, gerador ou async) vai direto para a moldura nova; o resto, pelo `Rt`.
#[inline]
fn call_fast(rt: &mut Rt, f: &Value, this: Value, args: &[Value]) -> Res {
    if let Value::Obj(fo) = f {
        if let Kind::Closure(func, scope, _, None, _) = &rt.obj(*fo).kind {
            if !func.generator && !func.is_async {
                if let Some(Some(code)) = func.bc.get() {
                    let (code, scope, arrow) = (code.clone(), scope.clone(), func.arrow);
                    rt.depth += 1;
                    if rt.depth > crate::rt::MAX_CALL_DEPTH { rt.depth -= 1; return rt.range_err("pilha de chamadas cheia (recursão demais)"); }
                    let this = if arrow { Value::Undef } else if this.is_nullish() && !strict_fn(rt, *fo) { Value::Obj(rt.global) } else { this };
                    let fr = Frame { callee: *fo, this, args, new_target: Value::Undef, arrow, coro: false };
                    let r = run(rt, &code, scope, &fr);
                    rt.depth -= 1;
                    return r;
                }
            }
        }
    }
    rt.call(f, this, args)
}

fn closure(rt: &mut Rt, code: &Code, env: &Rc<Scope>, i: u32, home: Option<Oid>) -> Value {
    let f = &code.funcs[i as usize];
    let v = rt.make_closure_raw(f, env, home);
    // expressão de função com nome cujo código não liga o nome sozinho (roda na árvore, ou foi traduzida sem a cadeia
    // desta função): o nome vale dentro dela por um escopo, como o interpretador faz
    let liga = match f.bc.get() { Some(Some(c)) => c.callee, Some(None) => false, None => f.lazy.borrow().as_ref().is_some_and(|l| l.1) };
    if home.is_none() && !f.arrow && code.funcs_expr[i as usize] && !liga {
        if let (Some(nm), Value::Obj(o)) = (&f.name, &v) {
            let inner = Scope::new(Some(env.clone()));
            inner.declare(nm, v.clone(), 0);
            if let Kind::Closure(_, s, ..) = &mut rt.obj_mut(*o).kind { *s = inner; }
        }
    }
    v
}

// ───────────── nomes ─────────────

/// Nome que a tradução não resolveu. Escopos sem nenhum nome são pulados direto. No escopo global a posição lembrada
/// (cache) evita percorrer as variáveis; no objeto global, a posição da propriedade. Qualquer coisa fora do comum
/// (`with`, zona morta, acessor) vai pelo caminho do interpretador.
enum Onde { Lex(usize), Global, Devagar }

fn onde(code: &Code, env: &Rc<Scope>, name: &Rc<str>, c: u32) -> (Onde, Rc<Scope>) {
    let mut s = env;
    loop {
        if s.global { break; }
        {
            let vs = s.vars.borrow();
            if !vs.is_empty() && vs.iter().any(|x| x.0 == *name || &*x.0 == "\0with") { return (Onde::Devagar, env.clone()); }
        }
        match &s.parent { Some(p) => s = p, None => return (Onde::Devagar, env.clone()) }
    }
    let cell = &code.name_ics[c as usize];
    let (len, pos, gslot) = cell.get();
    let vs = s.vars.borrow();
    if pos != u32::MAX && (pos as usize) < vs.len() && (Rc::ptr_eq(&vs[pos as usize].0, name) || vs[pos as usize].0 == *name) { return (Onde::Lex(pos as usize), s.clone()); }
    // C31: escopo de módulo: o que não é dele pode ser um `let` de script clássico (no escopo global de verdade)
    let in_outer = |s: &Rc<Scope>| s.parent.as_ref().is_some_and(|p| p.vars.borrow().iter().any(|x| x.0 == *name));
    if pos == u32::MAX && len as usize == vs.len() { if in_outer(s) { return (Onde::Devagar, env.clone()); } return (Onde::Global, s.clone()); }
    match vs.iter().position(|x| x.0 == *name || &*x.0 == "\0with") {
        Some(i) if &*vs[i].0 == "\0with" => (Onde::Devagar, env.clone()),
        Some(i) => { cell.set((vs.len() as u32, i as u32, gslot)); (Onde::Lex(i), s.clone()) }
        None => { cell.set((vs.len() as u32, u32::MAX, gslot)); if in_outer(s) { return (Onde::Devagar, env.clone()); } (Onde::Global, s.clone()) }
    }
}

fn get_name(rt: &mut Rt, code: &Code, env: &Rc<Scope>, k: u32, c: u32) -> Res {
    let name = &code.strs[k as usize];
    match onde(code, env, name, c) {
        (Onde::Lex(i), gs) => { let vs = gs.vars.borrow(); let x = &vs[i]; if x.2 & (F_TDZ | F_IMPORT) == 0 { return Ok(x.1.clone()); } }
        (Onde::Global, _) => {
            let cell = &code.name_ics[c as usize];
            let (len, pos, gslot) = cell.get();
            let ob = rt.obj(rt.global);
            if let Some(sl) = ob.props.slots.get(gslot as usize) { if sl.key == *name { if let PVal::Data(v) = &sl.val { return Ok(v.clone()); } } }
            if let Some(i) = ob.props.find(name) {
                if let PVal::Data(v) = &ob.props.slots[i].val { let v = v.clone(); cell.set((len, pos, i as u32)); return Ok(v); }
            }
        }
        (Onde::Devagar, _) => {}
    }
    rt.lookup_var(name, env)
}

fn set_name(rt: &mut Rt, code: &Code, env: &Rc<Scope>, k: u32, c: u32, v: Value) -> Res<()> {
    let name = code.strs[k as usize].clone();
    match onde(code, env, &name, c) {
        (Onde::Lex(i), gs) => {
            let mut vs = gs.vars.borrow_mut();
            let x = &mut vs[i];
            if x.2 & (F_TDZ | F_CONST) == 0 { x.1 = v; return Ok(()); }
        }
        (Onde::Global, _) => {
            let cell = &code.name_ics[c as usize];
            let (len, pos, gslot) = cell.get();
            let g = rt.global;
            {
                let ob = rt.obj_mut(g);
                if let Some(sl) = ob.props.slots.get_mut(gslot as usize) { if sl.key == name && sl.writable { if let PVal::Data(x) = &mut sl.val { *x = v; return Ok(()); } } }
            }
            rt.put(&Value::Obj(g), &name, v)?;
            if let Some(i) = rt.obj(g).props.find(&name) { cell.set((len, pos, i as u32)); }
            return Ok(());
        }
        (Onde::Devagar, _) => {}
    }
    rt.assign_var(&name, v, env)
}

// ───────────── propriedades ─────────────

fn get_prop(rt: &mut Rt, code: &Code, pc: usize, o: &Value, k: u32, c: u32) -> Res {
    let name = &code.strs[k as usize];
    if let Value::Obj(oid) = o {
        let cell = &code.ics[c as usize];
        let ic = cell.get();
        if ic.recv == oid.0 {
            let ob = rt.obj(*oid);
            if ic_kind_ok(&ob.kind) {
                if ic.holder == oid.0 {
                    if let Some(s) = ob.props.slots.get(ic.slot as usize) { if Rc::ptr_eq(&s.key, name) || s.key == *name { if let PVal::Data(v) = &s.val { return Ok(v.clone()); } } }
                } else if ob.proto == Some(Oid(ic.holder)) && ob.props.find(name).is_none() {
                    let h = rt.obj(Oid(ic.holder));
                    if let Some(s) = h.props.slots.get(ic.slot as usize) { if Rc::ptr_eq(&s.key, name) || s.key == *name { if let PVal::Data(v) = &s.val { return Ok(v.clone()); } } }
                }
            }
        }
        // devagar: e lembra onde achou (o próprio objeto ou o protótipo direto, propriedade de dado)
        let v = rt.get(o, name)?;
        if ic_key_ok(name) {
            let ob = rt.obj(*oid);
            if ic_kind_ok(&ob.kind) {
                if let Some(i) = ob.props.find(name) {
                    if matches!(ob.props.slots[i].val, PVal::Data(_)) {
                        cell.set(Ic { recv: oid.0, holder: oid.0, slot: i as u32 });
                        // a mesma chave, com o texto desta instrução: a conferência seguinte compara só o ponteiro
                        rt.obj_mut(*oid).props.slots[i].key = name.clone();
                    }
                } else if let Some(p) = ob.proto {
                    let po = rt.obj(p);
                    if let Some(i) = po.props.find(name) { if matches!(po.props.slots[i].val, PVal::Data(_)) { cell.set(Ic { recv: oid.0, holder: p.0, slot: i as u32 }); } }
                }
            }
        }
        return Ok(v);
    }
    if o.is_nullish() {
        let m = format!("não dá para ler '{name}' de {} ({})", type_name(o), err_name(code, pc));
        return rt.type_err(&m);
    }
    rt.get(o, name)
}

fn set_prop(rt: &mut Rt, code: &Code, o: &Value, k: u32, v: Value, c: u32) -> Res<()> {
    let name = &code.strs[k as usize];
    if let Value::Obj(oid) = o {
        let cell = &code.ics[c as usize];
        let ic = cell.get();
        if ic.recv == oid.0 && ic.holder == oid.0 {
            let ob = rt.obj_mut(*oid);
            if ic_kind_ok(&ob.kind) {
                if let Some(s) = ob.props.slots.get_mut(ic.slot as usize) {
                    if (Rc::ptr_eq(&s.key, name) || s.key == *name) && s.writable { if let PVal::Data(x) = &mut s.val { *x = v; return Ok(()); } }
                }
            }
        }
        rt.put(o, name, v)?;
        if ic_key_ok(name) {
            let ob = rt.obj(*oid);
            if ic_kind_ok(&ob.kind) {
                if let Some(i) = ob.props.find(name) { if matches!(ob.props.slots[i].val, PVal::Data(_)) && ob.props.slots[i].writable { cell.set(Ic { recv: oid.0, holder: oid.0, slot: i as u32 }); } }
            }
        }
        return Ok(());
    }
    if o.is_nullish() { let m = format!("não dá para definir '{name}' em {}", type_name(o)); return rt.type_err(&m); }
    Ok(())
}
