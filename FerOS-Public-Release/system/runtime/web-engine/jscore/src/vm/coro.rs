//! C29 (N3b): **corrotinas** — geradores, funções `async` e geradores `async` param de verdade no meio.
//!
//! Uma moldura do bytecode é só (registradores, posição, escopo do heap, profundidade de escopos). Para parar num
//! `yield`/`await`, a VM grava onde está (`Rt::suspend`) e volta; aqui os registradores saem da pilha única para
//! dentro do objeto ([`Gen`]) e voltam para o topo da pilha no `next()` seguinte. Nada da pilha do Rust fica preso,
//! então um gerador pode ficar parado para sempre, e mil funções `async` esperando a rede não custam pilha nenhuma.
//!
//! * gerador: a chamada roda os parâmetros até `GenStart` e devolve o objeto; `next/throw/return` continuam;
//! * `async`: roda até o 1º `await`; cada `await` assina a promessa e volta numa microtarefa;
//! * gerador `async`: fila de pedidos, cada um com a sua promessa (como a especificação).
//!
//! `throw()` entra como exceção no ponto do `yield` (os `catch` da função pegam); `return()` entra como `return` no
//! mesmo ponto (os `finally` abertos rodam). O `for…of` é preguiçoso e fecha o iterador (`return()`) quando sai antes.
use super::run::{exec, Frame, Inject, Start};
use super::*;
use crate::builtins::{promise_new, promise_resolved, resolve_promise, settle, then_impl};
use crate::rt::{Ctl, Kind, Obj, Props, PVal, Res, Rt, Scope};
use crate::value::*;
use alloc::collections::VecDeque;
use core::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Next, Throw, Return }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State { Fresh, SuspStart, Susp(SuspKind), Running, Done }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GKind { Sync, Async(Oid), AsyncGen }

pub struct Gen {
    code: Rc<Code>,
    env: Rc<Scope>,
    regs: Vec<Value>,
    pc: u32,
    depth: u16,
    dst: R,
    mreg: R,
    pub state: State,
    pub kind: GKind,
    callee: Oid,
    this: Value,
    args: Rc<[Value]>,
    new_target: Value,
    arrow: bool,
    /// Gerador `async`: pedidos (modo, valor, promessa) na ordem; esperando um `await`.
    queue: VecDeque<(Mode, Value, Oid)>,
    awaiting: bool,
}

pub enum Out { Yielded(Value, bool), Awaiting(Value), Done(Value) }

fn gen_of(rt: &Rt, v: &Value) -> Option<Rc<RefCell<Gen>>> {
    match v { Value::Obj(o) => match &rt.obj(*o).kind { Kind::Gen(g) => Some(g.clone()), _ => None }, _ => None }
}

pub fn iter_res(rt: &mut Rt, v: Value, done: bool) -> Res {
    let o = rt.new_object()?;
    rt.define(o, "value", v, true);
    rt.define(o, "done", Value::Bool(done), true);
    Ok(Value::Obj(o))
}

/// Chamada de uma função geradora ou `async`. `None` = o compilador recusou (`with`): a função `async` roda na
/// árvore como antes.
#[allow(clippy::too_many_arguments)]
pub fn call(rt: &mut Rt, fo: Oid, func: &Rc<crate::ast::Func>, scope: Rc<Scope>, this: Value, args: &[Value], new_target: Value, has_class: bool) -> Option<Res> {
    let Some(code) = code_of(func) else {
        if func.generator { return Some(rt.type_err("gerador com 'with' não é suportado")); }
        return None;
    };
    let this = if func.arrow { Value::Undef } else if this.is_nullish() && !has_class && !func.strict { Value::Obj(rt.global) } else { this };
    let mut regs = alloc::vec![Value::Undef; code.nregs as usize];
    for i in 0..args.len().min(code.nparams as usize) { regs[i] = args[i].clone(); }
    let kind = if func.generator { if func.is_async { GKind::AsyncGen } else { GKind::Sync } } else {
        match promise_new(rt) { Ok(p) => GKind::Async(p), Err(e) => return Some(Err(e)) }
    };
    let g = Rc::new(RefCell::new(Gen {
        code, env: scope, regs, pc: 0, depth: 0, dst: 0, mreg: 0, state: State::Fresh, kind, callee: fo, this,
        args: Rc::from(args), new_target, arrow: func.arrow, queue: VecDeque::new(), awaiting: false,
    }));
    Some((|| -> Res {
        match kind {
            GKind::Async(p) => {
                let holder = Value::Obj(rt.alloc(Obj { proto: None, props: Props::default(), kind: Kind::Gen(g.clone()), extensible: false, class: "AsyncFunction" }));
                async_drive(rt, &holder, &g, Mode::Next, Value::Undef)?;
                Ok(Value::Obj(p))
            }
            _ => {
                // parâmetros (padrões, desestruturação) rodam já na chamada; o corpo, no 1º next()
                match step(rt, &g, Mode::Next, Value::Undef)? { Out::Done(_) => g.borrow_mut().state = State::Done, _ => {} }
                let def = if kind == GKind::AsyncGen { rt.protos.async_generator } else { rt.protos.generator };
                let proto = match rt.get(&Value::Obj(fo), "prototype")? { Value::Obj(p) => Some(p), _ => def };
                let class = if kind == GKind::AsyncGen { "AsyncGenerator" } else { "Generator" };
                Ok(Value::Obj(rt.new_obj_proto(proto, Kind::Gen(g), class)?))
            }
        }
    })())
}

/// Roda a corrotina até ela parar de novo ou terminar.
fn step(rt: &mut Rt, g: &Rc<RefCell<Gen>>, mode: Mode, v: Value) -> Res<Out> {
    let (code, env, regs, pc, depth, inject, args, callee, this, nt, arrow) = {
        let mut s = g.borrow_mut();
        if s.state == State::Running { drop(s); return rt.type_err("o gerador já está rodando"); }
        let mut regs = core::mem::take(&mut s.regs);
        let mut inject = Inject::No;
        match (s.state, mode) {
            (State::Susp(SuspKind::YieldDel), m) => {
                regs[s.dst as usize] = v;
                regs[s.mreg as usize] = Value::Num(match m { Mode::Next => 0.0, Mode::Throw => 1.0, Mode::Return => 2.0 });
            }
            (State::Susp(_), Mode::Next) => regs[s.dst as usize] = v,
            (State::Susp(_), Mode::Throw) => inject = Inject::Throw(v),
            (State::Susp(_), Mode::Return) => inject = Inject::Return(v),
            _ => {}
        }
        s.state = State::Running;
        (s.code.clone(), s.env.clone(), regs, s.pc, s.depth, inject, s.args.clone(), s.callee, s.this.clone(), s.new_target.clone(), s.arrow)
    };
    let base = rt.vms.len();
    rt.vms.extend(regs);
    rt.depth += 1;
    let r = if rt.depth > crate::rt::MAX_CALL_DEPTH { rt.range_err("pilha de chamadas cheia (recursão demais)") } else {
        let fr = Frame { callee, this, args: &args, new_target: nt, arrow, coro: true };
        exec(rt, &code, env, &fr, base, Start { pc, depth, inject })
    };
    rt.depth -= 1;
    let susp = rt.suspend.take();
    let mut s = g.borrow_mut();
    match (r, susp) {
        (Ok(v), Some(su)) => {
            s.regs = rt.vms.drain(base..).collect();
            s.pc = su.pc;
            s.depth = su.depth;
            s.env = su.env;
            s.dst = su.dst;
            s.mreg = su.mreg;
            s.state = if su.kind == SuspKind::Start { State::SuspStart } else { State::Susp(su.kind) };
            Ok(match su.kind { SuspKind::Await => Out::Awaiting(v), SuspKind::YieldDel => Out::Yielded(v, true), _ => Out::Yielded(v, false) })
        }
        (r, _) => {
            rt.vms.truncate(base);
            s.state = State::Done;
            s.regs = Vec::new();
            r.map(Out::Done)
        }
    }
}

// ───────────── gerador ─────────────

fn gen_resume(rt: &mut Rt, this: &Value, mode: Mode, v: Value) -> Res {
    let Some(g) = gen_of(rt, this).filter(|g| g.borrow().kind == GKind::Sync) else { return rt.type_err("next/return/throw fora de um gerador") };
    let st = g.borrow().state;
    match st {
        State::Running => return rt.type_err("o gerador já está rodando"),
        State::Done => return match mode { Mode::Next => iter_res(rt, Value::Undef, true), Mode::Return => iter_res(rt, v, true), Mode::Throw => Err(Ctl::Throw(v)) },
        State::SuspStart | State::Fresh if mode != Mode::Next => {
            g.borrow_mut().state = State::Done;
            return if mode == Mode::Return { iter_res(rt, v, true) } else { Err(Ctl::Throw(v)) };
        }
        _ => {}
    }
    match step(rt, &g, mode, v)? {
        Out::Yielded(x, true) => Ok(x),
        Out::Yielded(x, false) => iter_res(rt, x, false),
        Out::Done(x) => iter_res(rt, x, true),
        Out::Awaiting(_) => rt.type_err("await fora de função async"),
    }
}

// ───────────── async ─────────────

fn async_drive(rt: &mut Rt, holder: &Value, g: &Rc<RefCell<Gen>>, mode: Mode, v: Value) -> Res<()> {
    let GKind::Async(p) = g.borrow().kind else { return Ok(()) };
    match step(rt, g, mode, v) {
        Ok(Out::Awaiting(x)) => await_then(rt, holder, x),
        Ok(Out::Done(x)) | Ok(Out::Yielded(x, _)) => resolve_promise(rt, p, x),
        Err(Ctl::Throw(e)) => { settle(rt, p, false, e); Ok(()) }
        Err(e) => Err(e),
    }
}

/// `await x`: volta para a corrotina numa microtarefa, quando `x` decidir.
fn await_then(rt: &mut Rt, holder: &Value, x: Value) -> Res<()> {
    let p = match promise_resolved(rt, x) {
        Ok(Value::Obj(p)) => p,
        Ok(_) => return Ok(()),
        Err(Ctl::Throw(e)) => { let p = promise_new(rt)?; settle(rt, p, false, e); p }
        Err(e) => return Err(e),
    };
    let onf = rt.native_data("", |rt, _, a, d| { after_await(rt, d, Mode::Next, a.first().cloned().unwrap_or(Value::Undef))?; Ok(Value::Undef) }, holder.clone())?;
    let onr = rt.native_data("", |rt, _, a, d| { after_await(rt, d, Mode::Throw, a.first().cloned().unwrap_or(Value::Undef))?; Ok(Value::Undef) }, holder.clone())?;
    then_impl(rt, p, onf, onr)?;
    Ok(())
}

fn after_await(rt: &mut Rt, holder: &Value, mode: Mode, v: Value) -> Res<()> {
    let Some(g) = gen_of(rt, holder) else { return Ok(()) };
    let kind = g.borrow().kind;
    match kind {
        GKind::Async(_) => async_drive(rt, holder, &g, mode, v),
        GKind::AsyncGen => {
            g.borrow_mut().awaiting = false;
            let out = step(rt, &g, mode, v);
            ag_handle(rt, holder, &g, out)?;
            ag_drain(rt, holder, &g)
        }
        GKind::Sync => Ok(()),
    }
}

// ───────────── gerador async ─────────────

fn ag_enqueue(rt: &mut Rt, this: &Value, mode: Mode, v: Value) -> Res {
    let p = promise_new(rt)?;
    let Some(g) = gen_of(rt, this).filter(|g| g.borrow().kind == GKind::AsyncGen) else {
        let e = rt.error_obj(rt.protos.type_error, "next/return/throw fora de um gerador async");
        settle(rt, p, false, e);
        return Ok(Value::Obj(p));
    };
    g.borrow_mut().queue.push_back((mode, v, p));
    let busy = { let s = g.borrow(); s.awaiting || s.state == State::Running };
    if !busy { ag_drain(rt, this, &g)?; }
    Ok(Value::Obj(p))
}

fn ag_drain(rt: &mut Rt, holder: &Value, g: &Rc<RefCell<Gen>>) -> Res<()> {
    loop {
        let (head, st, busy) = { let s = g.borrow(); (s.queue.front().cloned(), s.state, s.awaiting) };
        let Some((mode, v, p)) = head else { return Ok(()) };
        if busy || st == State::Running { return Ok(()); }
        match st {
            State::Done => {
                g.borrow_mut().queue.pop_front();
                match mode {
                    Mode::Next => { let r = iter_res(rt, Value::Undef, true)?; resolve_promise(rt, p, r)?; }
                    Mode::Return => { let r = iter_res(rt, v, true)?; resolve_promise(rt, p, r)?; }
                    Mode::Throw => settle(rt, p, false, v),
                }
                continue;
            }
            State::SuspStart | State::Fresh if mode != Mode::Next => { g.borrow_mut().state = State::Done; continue; }
            _ => {}
        }
        let out = step(rt, g, mode, v);
        ag_handle(rt, holder, g, out)?;
    }
}

fn ag_handle(rt: &mut Rt, holder: &Value, g: &Rc<RefCell<Gen>>, out: Res<Out>) -> Res<()> {
    if let Ok(Out::Awaiting(x)) = out { g.borrow_mut().awaiting = true; return await_then(rt, holder, x); }
    let Some((_, _, p)) = g.borrow_mut().queue.pop_front() else { return out.map(|_| ()) };
    match out {
        Ok(Out::Yielded(x, _)) => { let r = iter_res(rt, x, false)?; resolve_promise(rt, p, r) }
        Ok(Out::Done(x)) => { let r = iter_res(rt, x, true)?; resolve_promise(rt, p, r) }
        Err(Ctl::Throw(e)) => { settle(rt, p, false, e); Ok(()) }
        Err(e) => Err(e),
        Ok(Out::Awaiting(_)) => Ok(()),
    }
}

// ───────────── iteração ─────────────

fn sym_key(v: &Value) -> Rc<str> { match v { Value::Sym(s) => s.clone(), _ => Rc::from("") } }

/// for…of: (iterador, next). Array, string, Set e Map por posição (`next` = undefined, como antes); o resto pelo
/// protocolo (geradores, iteradores do usuário).
pub fn iter_init(rt: &mut Rt, v: &Value) -> Res<(Value, Value)> {
    match v {
        Value::Obj(o) => match &rt.obj(*o).kind {
            Kind::Array(_) => return Ok((v.clone(), Value::Undef)),
            Kind::Set(_) | Kind::Map(_) => { let a = rt.iterate(v)?; return Ok((rt.new_array(a)?, Value::Undef)); }
            _ => {}
        },
        Value::Str(_) => { let a = rt.iterate(v)?; return Ok((rt.new_array(a)?, Value::Undef)); }
        _ => {}
    }
    if v.is_nullish() { return rt.type_err("o valor não é iterável"); }
    let k = sym_key(&rt.sym_iterator);
    let f = rt.get(v, &k)?;
    if !rt.is_callable(&f) {
        // tipo-array (NodeList, `arguments`) ou erro, como antes
        let a = rt.iterate(v)?;
        return Ok((rt.new_array(a)?, Value::Undef));
    }
    let it = rt.call(&f, v.clone(), &[])?;
    if !matches!(it, Value::Obj(_)) { return rt.type_err("o iterador não é um objeto"); }
    let next = rt.get(&it, "next")?;
    if !rt.is_callable(&next) { return rt.type_err("o iterador não tem next()"); }
    Ok((it, next))
}

/// Próximo item (`None` = acabou).
pub fn iter_step(rt: &mut Rt, it: &Value, next: &Value) -> Res<Option<Value>> {
    let r = rt.call(next, it.clone(), &[])?;
    if !matches!(r, Value::Obj(_)) { return rt.type_err("o resultado do iterador não é um objeto"); }
    if rt.get(&r, "done")?.truthy() { return Ok(None); }
    Ok(Some(rt.get(&r, "value")?))
}

/// Saída antes do fim: `return()` do iterador. Saindo por exceção, erros do `return()` são ignorados (vale a primeira).
pub fn iter_close(rt: &mut Rt, it: &Value, thrown: bool) -> Res<()> {
    let f = match rt.get(it, "return") { Ok(f) => f, Err(Ctl::Throw(e)) => return if thrown { Ok(()) } else { Err(Ctl::Throw(e)) }, Err(e) => return Err(e) };
    if f.is_nullish() { return Ok(()); }
    match rt.call(&f, it.clone(), &[]) {
        Ok(r) => { if !thrown && !matches!(r, Value::Obj(_)) { return rt.type_err("o resultado de return() não é um objeto"); } Ok(()) }
        Err(Ctl::Throw(_)) if thrown => Ok(()),
        Err(e) => Err(e),
    }
}

/// Iterador pelo protocolo (`yield*`, `for await`). `async`: `Symbol.asyncIterator`, ou o síncrono embrulhado.
pub fn get_iter(rt: &mut Rt, v: &Value, asy: bool) -> Res<(Value, Value)> {
    if v.is_nullish() { return rt.type_err("o valor não é iterável"); }
    if asy {
        let k = sym_key(&rt.sym_async_iterator);
        let f = rt.get(v, &k)?;
        if !f.is_nullish() {
            let it = rt.call(&f, v.clone(), &[])?;
            if !matches!(it, Value::Obj(_)) { return rt.type_err("o iterador não é um objeto"); }
            let next = rt.get(&it, "next")?;
            return Ok((it, next));
        }
    }
    let k = sym_key(&rt.sym_iterator);
    let f = rt.get(v, &k)?;
    let (it, next) = if rt.is_callable(&f) {
        let it = rt.call(&f, v.clone(), &[])?;
        if !matches!(it, Value::Obj(_)) { return rt.type_err("o iterador não é um objeto"); }
        let next = rt.get(&it, "next")?;
        (it, next)
    } else {
        // tipo-array: vira um iterador de array
        let a = rt.iterate(v)?;
        let arr = rt.new_array(a)?;
        let vals = rt.get(&arr, &k)?;
        let it = rt.call(&vals, arr, &[])?;
        let next = rt.get(&it, "next")?;
        (it, next)
    };
    if !asy { return Ok((it, next)); }
    // %AsyncFromSyncIteratorPrototype%: o mesmo iterador, com cada valor esperado
    let pair = rt.new_array(alloc::vec![it, next])?;
    let w = rt.new_object()?;
    for (name, mode) in [("next", 0.0), ("return", 1.0), ("throw", 2.0)] {
        let data = rt.new_array(alloc::vec![pair.clone(), Value::Num(mode)])?;
        let f = rt.native_data(name, |rt, _, a, d| from_sync(rt, d, a.first().cloned().unwrap_or(Value::Undef)), data)?;
        rt.define(w, name, f, false);
    }
    let next = rt.get(&Value::Obj(w), "next")?;
    Ok((Value::Obj(w), next))
}

fn items_of(rt: &Rt, v: &Value) -> Vec<Value> { match v { Value::Obj(o) => match &rt.obj(*o).kind { Kind::Array(a) => a.iter().map(|x| x.clone().unhole()).collect(), _ => Vec::new() }, _ => Vec::new() } }

/// Passo do iterador embrulhado: chama o síncrono e devolve uma promessa de `{value: await valor, done}`.
fn from_sync(rt: &mut Rt, d: &Value, v: Value) -> Res {
    let d = items_of(rt, d);
    let pair = items_of(rt, &d[0]);
    let (it, next) = (pair[0].clone(), pair[1].clone());
    let mode = match d[1] { Value::Num(x) => x as u8, _ => 0 };
    let r = (|| -> Res<Option<Value>> {
        let f = match mode { 0 => next, 1 => rt.get(&it, "return")?, _ => rt.get(&it, "throw")? };
        if f.is_nullish() {
            if mode == 1 { return Ok(None); }
            let _ = iter_close(rt, &it, true);
            return rt.type_err("o iterador não tem throw()");
        }
        Ok(Some(rt.call(&f, it.clone(), &[v.clone()])?))
    })();
    let r = match r {
        Ok(Some(r)) => r,
        Ok(None) => { let res = iter_res(rt, v, true)?; return promise_resolved(rt, res); }
        Err(Ctl::Throw(e)) => return crate::builtins::promise_rejected(rt, e),
        Err(e) => return Err(e),
    };
    if !matches!(r, Value::Obj(_)) { let e = rt.error_obj(rt.protos.type_error, "o resultado do iterador não é um objeto"); return crate::builtins::promise_rejected(rt, e); }
    let done = rt.get(&r, "done")?.truthy();
    let value = rt.get(&r, "value")?;
    let p = match promise_resolved(rt, value) { Ok(Value::Obj(p)) => p, Ok(_) => return Ok(Value::Undef), Err(Ctl::Throw(e)) => return crate::builtins::promise_rejected(rt, e), Err(e) => return Err(e) };
    let wrap = rt.native_data("", |rt, _, a, d| iter_res(rt, a.first().cloned().unwrap_or(Value::Undef), d.truthy()), Value::Bool(done))?;
    then_impl(rt, p, wrap, Value::Undef)
}

/// Um passo do `yield*`: repassa next/throw/return ao iterador de dentro. Devolve (resultado, modo); modo 3 =
/// `return()` sem `return` no de dentro (o de fora só retorna).
pub fn del_step(rt: &mut Rt, it: &Value, next: &Value, recv: Value, mode: u8) -> Res<(Value, u8)> {
    match mode {
        0 => Ok((rt.call(next, it.clone(), &[recv])?, 0)),
        1 => {
            let f = rt.get(it, "throw")?;
            if f.is_nullish() { iter_close(rt, it, false)?; return rt.type_err("o iterador de yield* não tem throw()"); }
            Ok((rt.call(&f, it.clone(), &[recv])?, 1))
        }
        _ => {
            let f = rt.get(it, "return")?;
            if f.is_nullish() { return Ok((Value::Undef, 3)); }
            Ok((rt.call(&f, it.clone(), &[recv])?, 2))
        }
    }
}

// ───────────── protótipos ─────────────

pub fn install(rt: &mut Rt) {
    let op = rt.protos.object;
    let fp = rt.protos.function;
    let gp = rt.alloc(Obj { proto: rt.protos.iterator.or(op), props: Props::default(), kind: Kind::Plain, extensible: true, class: "Generator" });
    rt.method(gp, "next", |rt, this, a, _| gen_resume(rt, &this, Mode::Next, a.first().cloned().unwrap_or(Value::Undef)), 1);
    rt.method(gp, "return", |rt, this, a, _| gen_resume(rt, &this, Mode::Return, a.first().cloned().unwrap_or(Value::Undef)), 1);
    rt.method(gp, "throw", |rt, this, a, _| gen_resume(rt, &this, Mode::Throw, a.first().cloned().unwrap_or(Value::Undef)), 1);
    let agp = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "AsyncGenerator" });
    rt.method(agp, "next", |rt, this, a, _| ag_enqueue(rt, &this, Mode::Next, a.first().cloned().unwrap_or(Value::Undef)), 1);
    rt.method(agp, "return", |rt, this, a, _| ag_enqueue(rt, &this, Mode::Return, a.first().cloned().unwrap_or(Value::Undef)), 1);
    rt.method(agp, "throw", |rt, this, a, _| ag_enqueue(rt, &this, Mode::Throw, a.first().cloned().unwrap_or(Value::Undef)), 1);
    let self_it = rt.native("[Symbol.asyncIterator]", |_, this, _, _| Ok(this), 0);
    if let Value::Sym(k) = rt.sym_async_iterator.clone() { rt.obj_mut(agp).props.set(k, PVal::Data(Value::Obj(self_it)), false); }
    // %GeneratorFunction.prototype% e %AsyncGeneratorFunction.prototype%
    let gfp = rt.alloc(Obj { proto: fp, props: Props::default(), kind: Kind::Plain, extensible: true, class: "GeneratorFunction" });
    let agfp = rt.alloc(Obj { proto: fp, props: Props::default(), kind: Kind::Plain, extensible: true, class: "AsyncGeneratorFunction" });
    rt.define(gfp, "prototype", Value::Obj(gp), false);
    rt.define(gp, "constructor", Value::Obj(gfp), false);
    rt.define(agfp, "prototype", Value::Obj(agp), false);
    rt.define(agp, "constructor", Value::Obj(agfp), false);
    rt.protos.generator = Some(gp);
    rt.protos.async_generator = Some(agp);
    rt.protos.generator_function = Some(gfp);
    rt.protos.async_generator_function = Some(agfp);
}
