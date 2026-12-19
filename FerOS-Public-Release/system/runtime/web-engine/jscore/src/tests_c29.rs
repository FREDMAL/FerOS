//! C29 (N3b): geradores, `async` de verdade, geradores `async`, `for await`, for…of preguiçoso, `Proxy`/`Reflect`.
//! Cada caso roda nos dois modos (bytecode e árvore; geradores e `async` rodam como corrotinas nos dois).
use crate::rt::Rt;
use crate::value::Value;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Roda o script, esvazia as microtarefas e devolve `out` (ou o valor do script, sem `out`).
fn run_with(src: &str, vm: bool) -> String {
    let mut rt = Rt::new();
    rt.vm = vm;
    rt.vm_eager = vm;
    let v = match rt.run_script(src) { Ok(v) => v, Err(e) => return alloc::format!("ERRO {e}") };
    rt.run_jobs();
    let out = rt.run_script("typeof out === 'undefined' ? undefined : out").unwrap_or(Value::Undef);
    let v = if matches!(out, Value::Undef) { v } else { out };
    if let Value::Str(s) = &v { s.to_string() } else { rt.to_string_lossy(&v) }
}

fn check(cases: &[(&str, &str)]) {
    let mut fails = Vec::new();
    for (src, want) in cases {
        for vm in [true, false] {
            let got = run_with(src, vm);
            if got != *want { fails.push(alloc::format!("{src}\n   esperado: {want}\n   obtido:   {got} ({})", if vm { "bytecode" } else { "árvore" })); }
        }
    }
    assert!(fails.is_empty(), "{} falhas:\n{}", fails.len(), fails.join("\n"));
}

#[test]
fn geradores_basicos() {
    check(&[
        ("function* g() { yield 1; yield 2; return 3; } const it = g(); [it.next(), it.next(), it.next(), it.next()].map(r => r.value + ':' + r.done).join()", "1:false,2:false,3:true,undefined:true"),
        ("function* g() { const x = yield 1; const y = yield x * 2; return x + y; } const it = g(); [it.next('ignorado').value, it.next(10).value, it.next(5).value].join()", "1,20,15"),
        ("function* g() { yield* [1, 2]; yield 3; } [...g()].join()", "1,2,3"),
        ("function* nat() { let i = 0; while (true) yield i++; } let s = 0; for (const n of nat()) { if (n > 10) break; s += n; } s", "55"),
        ("function* nat() { let i = 0; while (true) yield i++; } const [a, b, c] = nat(); a + b + c", "3"),
        ("function* nat() { let i = 0; while (true) yield i++; } const [p, , q] = nat(); p + ':' + q", "0:2"),
        ("const o = { *[Symbol.iterator]() { yield 'a'; yield 'b'; } }; Array.from(o).join('') + [...o].length", "ab2"),
        ("class C { *itens() { yield this.x; yield this.x + 1; } constructor() { this.x = 7; } } [...new C().itens()].join()", "7,8"),
        ("function* g() { try { yield 1; yield 2; } finally { out = 'fechou'; } } var out; for (const x of g()) { break; } out", "fechou"),
        ("var log = []; function* g() { try { yield 1; } catch (e) { log.push('pegou ' + e); yield 2; } } const it = g(); it.next(); log.push(it.throw('x').value); log.push(it.next().done); log.join()", "pegou x,2,true"),
        ("var log = []; function* g() { try { yield 1; yield 2; } finally { log.push('fim'); } } const it = g(); it.next(); const r = it.return(9); log.push(r.value, r.done, it.next().done); log.join()", "fim,9,true,true"),
        ("function* g() { yield 1; } const it = g(); const r = it.return(5); [r.value, r.done, it.next().done].join()", "5,true,true"),
        ("function* g() { yield 1; } const it = g(); try { it.throw(new Error('e')); } catch (e) { out = e.message + it.next().done; } var out; out", "etrue"),
        ("function* g() { const r = yield* inner(); yield r; } function* inner() { yield 'a'; return 'ret'; } [...g()].join()", "a,ret"),
        ("function* inner() { try { yield 1; yield 2; } catch (e) { yield 'in:' + e; } } function* g() { yield* inner(); } const it = g(); it.next(); [it.throw('E').value, it.next().done].join()", "in:E,true"),
        ("var log = []; function* inner() { try { yield 1; } finally { log.push('inner'); } } function* g() { try { yield* inner(); } finally { log.push('outer'); } } const it = g(); it.next(); it.return(0); log.join()", "inner,outer"),
        ("function* g(a, b = a * 2) { yield a; yield b; } [...g(3)].join()", "3,6"),
        ("function* g() { yield arguments.length; } g(1, 2, 3).next().value", "3"),
        ("function* g() { yield 1; } const it = g(); it[Symbol.iterator]() === it", "true"),
        ("function* g() {} Object.getPrototypeOf(g()) === g.prototype && Object.getPrototypeOf(g.prototype) === Object.getPrototypeOf(function*(){}).prototype", "true"),
        ("var out = 'sem erro'; function* g() {} try { new g(); } catch (e) { out = e instanceof TypeError; } out", "true"),
        ("function* g() { const it = yield; it.next(); } const it = g(); it.next(); try { it.next(it); } catch (e) { out = e instanceof TypeError; } var out; out", "true"),
        ("function* fib() { let [a, b] = [0, 1]; for (;;) { yield a; [a, b] = [b, a + b]; } } const r = []; for (const f of fib()) { if (r.length == 10) break; r.push(f); } r.join()", "0,1,1,2,3,5,8,13,21,34"),
        ("function* g() { for (const x of [1, 2, 3]) { let y = x * 10; yield () => y; } } [...g()].map(f => f()).join()", "10,20,30"),
        ("const m = new Map([[1, 'a'], [2, 'b']]); function* g() { yield* m; } [...g()].map(e => e.join(':')).join()", "1:a,2:b"),
        ("function* g() { yield* 'oi'; } [...g()].join('-')", "o-i"),
    ]);
}

#[test]
fn for_of_fecha_o_iterador() {
    check(&[
        ("var log = []; const it = { i: 0, [Symbol.iterator]() { return this; }, next() { return { value: this.i++, done: this.i > 5 }; }, return() { log.push('return'); return {}; } };\
          for (const x of it) { if (x == 2) break; } log.join() + it.i", "return3"),
        ("var log = []; const it = { [Symbol.iterator]() { return this; }, next() { return { value: 1, done: false }; }, return() { log.push('r'); return {}; } };\
          try { for (const x of it) { throw 'erro'; } } catch (e) { log.push(e); } log.join()", "r,erro"),
        ("var log = []; const it = { [Symbol.iterator]() { return this; }, next() { return { value: 1, done: false }; }, return() { log.push('r'); return {}; } };\
          function f() { for (const x of it) { return 'saiu'; } } log.push(f()); log.join()", "r,saiu"),
        ("var log = []; let n = 0; const it = { [Symbol.iterator]() { return this; }, next() { return { value: n, done: n++ >= 3 }; }, return() { log.push('r'); return {}; } };\
          for (const x of it) { if (x == 1) continue; log.push(x); } log.join()", "0,2"),
        ("var log = []; const mk = () => ({ [Symbol.iterator]() { return this; }, next() { return { value: 1, done: false }; }, return() { log.push('r'); return {}; } });\
          fora: for (const a of mk()) { for (const b of mk()) { break fora; } } log.join()", "r,r"),
        ("var s = 0; for (const [k, v] of Object.entries({ a: 1, b: 2 })) s += v; s", "3"),
        ("var t = ''; for (const c of 'abc') t += c.toUpperCase(); t", "ABC"),
        ("var t = 0; for (const x of new Set([1, 2, 2, 3])) t += x; t", "6"),
        ("const it = { [Symbol.iterator]() { return { next: () => 5 }; } }; try { for (const x of it) {} } catch (e) { out = e instanceof TypeError; } var out; out", "true"),
        ("var log = []; const it = { [Symbol.iterator]() { return this; }, next() { return { value: [1, 2], done: false }; }, return() { log.push('r'); return {}; } };\
          for (const [a, b] of it) { log.push(a + b); break; } log.join()", "3,r"),
    ]);
}

#[test]
fn async_de_verdade() {
    check(&[
        // a ordem das microtarefas: o corpo async para no await e o código de fora continua antes
        ("var log = []; async function f() { log.push('a'); await null; log.push('c'); } f(); log.push('b'); var out; Promise.resolve().then(() => {}).then(() => { out = log.join(''); }); 0", "abc"),
        ("var out; async function f(x) { const a = await x; const b = await Promise.resolve(a + 1); return a + b; } f(5).then(v => out = v); 0", "11"),
        ("var out; async function f() { try { await Promise.reject(new Error('falhou')); } catch (e) { return 'pegou ' + e.message; } } f().then(v => out = v); 0", "pegou falhou"),
        ("var out; async function f() { throw new TypeError('t'); } f().catch(e => out = e instanceof TypeError); 0", "true"),
        // await de algo que só decide depois (timer): antes o valor virava undefined
        ("var out = 'nada'; var resolver; const p = new Promise(r => resolver = r); (async () => { out = 'esperando'; out = await p; })(); resolver('chegou'); 0", "chegou"),
        ("var out; const sleep = v => ({ then(r) { r(v * 2); } }); (async () => { out = await sleep(21); })(); 0", "42"),
        ("var out = []; async function f(n) { for (let i = 0; i < 3; i++) { await null; out.push(n + i); } } f('a'); f('b'); 0", "a0,b0,a1,b1,a2,b2"),
        ("var out; class C { async m() { return await this.v(); } v() { return 7; } } new C().m().then(v => out = v); 0", "7"),
        ("var out; const f = async (...a) => { let s = 0; for (const x of a) s += await x; return s; }; f(1, Promise.resolve(2), 3).then(v => out = v); 0", "6"),
        ("var out; async function f() {} out = f() instanceof Promise; out", "true"),
    ]);
}

#[test]
fn geradores_async_e_for_await() {
    check(&[
        ("var out = []; async function* g() { yield 1; await null; yield 2; } (async () => { for await (const x of g()) out.push(x); out.push('fim'); })(); 0", "1,2,fim"),
        ("var out = []; (async () => { for await (const x of [Promise.resolve('a'), 'b']) out.push(x); })(); 0", "a,b"),
        ("var out; async function* g() { yield* [1, 2]; } (async () => { const r = []; for await (const x of g()) r.push(x); out = r.join(); })(); 0", "1,2"),
        ("var out; async function* g() { try { yield 1; yield 2; } finally { out = 'fechou'; } } (async () => { for await (const x of g()) break; })(); 0", "fechou"),
        ("var out = []; async function* g() { const x = yield 'a'; out.push('recebeu ' + x); } const it = g(); it.next().then(r => out.push(r.value)); it.next('B').then(r => out.push(r.done)); 0", "recebeu B,a,true"),
        ("var out; async function* g() { yield 1; } const it = g(); out = typeof it[Symbol.asyncIterator]; out", "function"),
        ("var out; async function* g() { throw new Error('x'); } g().next().catch(e => out = e.message); 0", "x"),
    ]);
}

#[test]
fn proxy_e_reflect() {
    check(&[
        ("var log = []; const p = new Proxy({ a: 1 }, { get(t, k, r) { log.push('get ' + String(k)); return Reflect.get(t, k, r); } }); p.a + p.b; log.join()", "get a,get b"),
        ("const p = new Proxy({}, { has(t, k) { return k.startsWith('x'); } }); ['xa' in p, 'ya' in p].join()", "true,false"),
        ("const p = new Proxy({}, { has() { throw new Error('armadilha'); } }); try { 'a' in p; } catch (e) { out = e.message; } var out; out", "armadilha"),
        ("const p = new Proxy({ a: 1 }, { deleteProperty(t, k) { out = 'apagou ' + k; return delete t[k]; } }); var out; delete p.a; out", "apagou a"),
        ("const p = new Proxy({}, { deleteProperty() { throw new TypeError('não'); } }); try { delete p.x; } catch (e) { out = e instanceof TypeError; } var out; out", "true"),
        ("const proto = { oi: 1 }; const p = new Proxy({}, { getPrototypeOf() { return proto; } }); Object.getPrototypeOf(p) === proto && Reflect.getPrototypeOf(p) === proto", "true"),
        ("class A {} const p = new Proxy({}, { getPrototypeOf() { return A.prototype; } }); p instanceof A", "true"),
        ("var log = []; const p = new Proxy({}, { setPrototypeOf(t, v) { log.push('set'); return Reflect.setPrototypeOf(t, v); } }); Object.setPrototypeOf(p, Array.prototype); log.join() + (Object.getPrototypeOf(p) === Array.prototype)", "settrue"),
        ("var log = []; const p = new Proxy({}, { isExtensible(t) { log.push('ie'); return Reflect.isExtensible(t); }, preventExtensions(t) { log.push('pe'); return Reflect.preventExtensions(t); } }); Object.preventExtensions(p); log.push(Object.isExtensible(p)); log.join()", "pe,ie,false"),
        ("var log = []; const p = new Proxy({}, { defineProperty(t, k, d) { log.push(k + '=' + d.value); return Reflect.defineProperty(t, k, d); } }); Object.defineProperty(p, 'x', { value: 5, configurable: true }); log.join() + p.x", "x=55"),
        ("const p = new Proxy({ a: 1, b: 2, c: 3 }, { ownKeys(t) { return ['c', 'a']; } }); Object.keys(p).join()", "c,a"),
        ("const p = new Proxy({ a: 1 }, { ownKeys() { return ['a', 'z']; }, getOwnPropertyDescriptor(t, k) { return { value: 1, enumerable: k == 'z', configurable: true }; } }); Object.keys(p).join()", "z"),
        ("const r = Proxy.revocable({ a: 1 }, {}); const p = r.proxy; const antes = p.a; r.revoke(); try { p.a; } catch (e) { out = antes + ':' + (e instanceof TypeError); } var out; out", "1:true"),
        ("const f = new Proxy(function (a, b) { return a + b; }, { apply(t, th, args) { return t(...args) * 10; } }); f(1, 2)", "30"),
        ("class P { constructor(x) { this.x = x; } } const C = new Proxy(P, { construct(t, args) { return new t(args[0] * 2); } }); new C(4).x", "8"),
        ("Reflect.ownKeys({ a: 1, [Symbol.iterator]: 2 }).length", "2"),
        ("Reflect.has({ a: 1 }, 'a') && !Reflect.has({}, 'a') && Reflect.has([], 'length')", "true"),
        ("const o = Object.freeze({ a: 1 }); [Reflect.set(o, 'a', 2), Reflect.defineProperty(o, 'b', { value: 1 }), o.a].join()", "false,false,1"),
        ("const o = { set v(x) { this.y = x * 2; } }; const r = {}; Reflect.set(o, 'v', 5, r); r.y + ':' + o.y", "10:undefined"),
        ("Reflect.apply(Math.max, null, [1, 5, 3])", "5"),
        ("class A { constructor() { this.nt = new.target === B; } } class B {} Reflect.construct(A, [], B).nt", "true"),
        ("try { Reflect.get(1, 'a'); } catch (e) { out = e instanceof TypeError; } var out; out", "true"),
        ("const p = new Proxy([1, 2, 3], {}); Array.isArray(p) + ':' + p.length + ':' + p.map(x => x * 2).join('')", "true:3:246"),
        ("var log = []; const alvo = { a: 1 }; const p = new Proxy(alvo, { set(t, k, v) { log.push(k); t[k] = v * 2; return true; } }); p.b = 5; log.join() + alvo.b", "b10"),
        ("const p = new Proxy({}, { get: (t, k) => k === Symbol.iterator ? function* () { yield 1; yield 2; } : undefined }); [...p].join()", "1,2"),
        ("var out = 'sem erro'; try { Object.setPrototypeOf(Object.preventExtensions({}), null); } catch (e) { out = e instanceof TypeError; } out", "true"),
    ]);
}

#[test]
fn corrotinas_casos_de_canto() {
    check(&[
        ("const o = { x: 4, *g() { const f = () => this.x; yield f(); } }; o.g().next().value", "4"),
        ("var out; class A { constructor() { this.v = 3; } async m() { const f = async () => this.v * 2; return await f(); } } new A().m().then(v => out = v); 0", "6"),
        ("var out; class B { base() { return 'b'; } } class C extends B { async m() { await null; return super.base() + 'c'; } } new C().m().then(v => out = v); 0", "bc"),
        ("var out = []; async function f() { try { await Promise.reject('x'); } finally { out.push('fin'); } } f().catch(e => out.push('pegou ' + e)); 0", "fin,pegou x"),
        ("var out = []; async function f() { for (let i = 0; i < 3; i++) { const v = await new Promise(r => r(i)); out.push(() => v); } } f().then(() => out = out.map(g => g()).join()); 0", "0,1,2"),
        ("function* g() { let x = 0; while (true) { const cmd = yield x; if (cmd === 'stop') return 'parou'; x++; } } const it = g(); it.next(); it.next(); const r = it.next('stop'); r.value + r.done", "paroutrue"),
        ("function* g() { yield 1; return 2; } const a = []; for (const x of g()) a.push(x); a.join()", "1"),
        ("function* g() { const r = yield* (function* () { return 'só retorno'; })(); yield r; } [...g()].join()", "só retorno"),
        ("var out = 0; function* g() { try { yield 1; } finally { out++; } } const it = g(); it.next(); it.return(); it.return(); out", "1"),
        ("function* g() { try { yield 1; } finally { yield 'no finally'; } } const it = g(); it.next(); const a = it.return('r'); const b = it.next(); [a.value, a.done, b.value, b.done].join()", "no finally,false,r,true"),
        ("var out; async function* g() { let i = 0; while (i < 3) yield i++; } async function f() { const r = []; for await (const x of g()) r.push(x); return r.join(); } f().then(v => out = v); 0", "0,1,2"),
        ("var out; const it = { [Symbol.asyncIterator]() { let i = 0; return { next: () => Promise.resolve({ value: i, done: i++ > 2 }) }; } }; (async () => { const r = []; for await (const x of it) r.push(x); out = r.join(); })(); 0", "0,1,2"),
        ("function* g() { yield* g2(); } function* g2() { yield 'x'; } const it = g(); it.next(); it.next().done", "true"),
        ("var log = []; function* g() { log.push('corpo'); yield; } const it = g(); log.push('criou'); it.next(); log.join()", "criou,corpo"),
        ("var log = []; function* g(a = log.push('param')) { log.push('corpo'); } g(); log.join()", "param"),
        ("[...function* () { for (const [k, v] of Object.entries({ a: 1, b: 2 })) yield k + v; }()].join()", "a1,b2"),
        ("var out; async function f() { return { then(r) { r('thenable'); } }; } f().then(v => out = v); 0", "thenable"),
        ("var out; Promise.all([1, 2, 3].map(async x => { await null; return x * 2; })).then(v => out = v.join()); 0", "2,4,6"),
    ]);
}
