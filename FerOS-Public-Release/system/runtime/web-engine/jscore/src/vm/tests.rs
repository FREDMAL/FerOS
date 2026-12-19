//! C28 (N3a): o bytecode contra o interpretador de árvore e contra o valor certo, nos pontos onde a tradução tem
//! regras próprias (variáveis em registrador ou no heap, saídas por `finally`, cadeias com `?.`, caches).
use crate::rt::Rt;
use crate::value::Value;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

fn run_with(src: &str, vm: bool) -> String {
    let mut rt = Rt::new();
    rt.vm = vm;
    rt.vm_eager = vm;
    match rt.run_script(src) {
        Ok(v) => if let Value::Str(s) = &v { s.to_string() } else { rt.to_string_lossy(&v) },
        Err(e) => alloc::format!("ERRO {e}"),
    }
}

fn check(cases: &[(&str, &str)]) {
    let mut fails = Vec::new();
    for (src, want) in cases {
        let vm = run_with(src, true);
        let tree = run_with(src, false);
        if vm != *want || tree != *want { fails.push(alloc::format!("{src}\n   esperado: {want}\n   bytecode: {vm}\n   árvore:   {tree}")); }
    }
    assert!(fails.is_empty(), "{} falhas:\n{}", fails.len(), fails.join("\n"));
}

#[test]
fn variaveis_e_closures() {
    check(&[
        // closures em laço: cada volta tem o seu `let`; `var` é um só
        ("const f = []; for (let i = 0; i < 3; i++) f.push(() => i); f.map(g => g()).join()", "0,1,2"),
        ("const f = []; for (var i = 0; i < 3; i++) f.push(() => i); f.map(g => g()).join()", "3,3,3"),
        ("const f = []; for (const x of [5, 6]) f.push(() => x); f.map(g => g()).join()", "5,6"),
        ("const f = []; for (let i = 0; i < 3; i++) { let j = i * 2; f.push(() => j); } f.map(g => g()).join()", "0,2,4"),
        ("function c() { let n = 0; return { inc: () => ++n, get: () => n }; } const a = c(); a.inc(); a.inc(); const b = c(); b.inc(); a.get() + '' + b.get()", "21"),
        ("function f(x) { return function () { return x * 2; }; } f(21)()", "42"),
        ("function f() { var a = 1; function g() { a++; return h(); } function h() { return a; } return g(); } f()", "2"),
        ("function f(a, b = a + 1, ...r) { return a + b + r.length; } f(1) + ',' + f(1, 5, 7, 8)", "3,8"),
        ("function f() { return arguments.length + arguments[1]; } f(1, 2, 3)", "5"),
        ("function f() { const g = () => arguments[0]; return g(9); } f(4)", "4"),
        ("let x = 1; { let x = 2; { let x = 3; } } x", "1"),
        ("function f() { if (true) { var v = 5; } return v; } f()", "5"),
        ("function f() { return typeof g; function g() {} } f()", "function"),
        ("var fact = function me(n) { return n < 2 ? 1 : n * me(n - 1); }; fact(5)", "120"),
        ("const o = { n: 0, inc() { this.n++; return this; } }; o.inc().inc().n", "2"),
        ("function F() { this.a = 1; } F.prototype.get = function () { return this.a; }; new F().get()", "1"),
        ("const add = (a) => (b) => (c) => a + b + c; add(1)(2)(3)", "6"),
        ("let s = 0; for (let i = 0; i < 10; i++) { if (i % 2) continue; s += i; } s", "20"),
        ("function f(n) { let r = 0; while (n--) r += n; return r; } f(5)", "10"),
        ("let i = 0; do { i += 3; } while (i < 10); i", "12"),
        ("function f() { let a = 1, b = 2; [a, b] = [b, a]; return a * 10 + b; } f()", "21"),
        ("const { a, b: { c = 4 } = {}, ...rest } = { a: 1, d: 5, e: 6 }; a + c + Object.keys(rest).join('')", "5de"),
        ("const [p, , q = 9, ...r] = [1, 2, undefined, 4, 5]; p + q + r.length", "12"),
        ("function f({ x, y = 2 }, [z]) { return x + y + z; } f({ x: 1 }, [3])", "6"),
        ("let t = 0; for (const [k, v] of Object.entries({ a: 1, b: 2 })) t += v; t", "3"),
        ("const r = []; for (const k in { a: 1, b: 2 }) r.push(k); r.join()", "a,b"),
        ("let n = 0; const o = { get v() { return ++n; } }; o.v + o.v", "3"),
        ("const o = { set v(x) { this.w = x * 2; } }; o.v = 4; o.w", "8"),
        ("const k = 'dyn'; const o = { [k + 1]: 5, ['x']() { return 7; } }; o.dyn1 + o.x()", "12"),
        ("const o = { __proto__: { z: 3 } }; o.z", "3"),
        ("const a = [1, ...[2, 3], , 5]; a.length + ':' + a.join('-')", "5:1-2-3--5"),
        ("const o = { ...{ a: 1 }, b: 2, ...'xy' }; Object.keys(o).join()", "0,1,a,b"),
        ("function g(...a) { return a.join('|'); } g(...[1, 2], 3, ...'ab')", "1|2|3|a|b"),
        ("let x = 5; x ??= 7; let y = null; y ??= 8; let z = 0; z ||= 9; let w = 1; w &&= 3; [x, y, z, w].join()", "5,8,9,3"),
        ("const o = { a: { b: null } }; [o?.a?.b?.c, o.x?.y.z, o.a.b ?? 'n', o.f?.(1)].join()", ",,n,"),
        ("const o = { a: 1 }; o.a += 2; o['a'] *= 3; o.a++; ++o.a; o.a", "11"),
        ("const a = [1, 2]; let i = 0; a[i++] += 10; a.join() + i", "11,21"),
        ("let x = 1; const r = x + (x = 5) + x; r", "11"),
        ("let a = 1; a = a + (a = 3) * a; a", "10"),
        ("const f = function () {}; const g = () => {}; f.name + g.name", "fg"),
        ("const o = { m() {}, n: function () {} }; o.m.name + o.n.name", "mn"),
        ("`a${1 + 1}b${'c'}`", "a2bc"),
        ("function t(s, ...v) { return s.raw.join('/') + v.join(); } t`x${1}y${2}z`", "x/y/z1,2"),
        ("typeof naoExiste + typeof Math + typeof (() => 1)", "undefinedobjectfunction"),
        ("const o = { a: 1 }; delete o.a; 'a' in o", "false"),
        ("[1, 2, 3] instanceof Array && !({} instanceof Array)", "true"),
        ("void 0 === undefined", "true"),
        ("let s = ''; for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) { if (j === 1) continue; if (i === 2) break; s += i + '' + j + ' '; } s.trim()", "00 02 10 12"),
    ]);
}

#[test]
fn controle_excecoes_e_finally() {
    check(&[
        ("function f() { try { return 1; } finally { return 2; } } f()", "2"),
        ("let l = []; function f() { try { l.push('t'); return 'r'; } finally { l.push('f'); } } f() + l.join()", "rt,f"),
        ("function f() { for (let i = 0; i < 5; i++) { try { if (i === 2) break; } finally { log.push(i); } } return log.join(); } var log = []; f()", "0,1,2"),
        ("let n = 0; for (let i = 0; i < 4; i++) { try { if (i % 2) continue; n += 10; } finally { n++; } } n", "24"),
        ("function f() { try { throw new Error('x'); } catch (e) { return e.message; } finally { g = 1; } } var g = 0; f() + g", "x1"),
        ("function f() { try { try { throw 1; } finally { a.push('in'); } } catch (e) { a.push('c' + e); } return a.join(); } var a = []; f()", "in,c1"),
        ("function f() { outer: for (let i = 0; i < 3; i++) { try { for (let j = 0; j < 3; j++) { if (j === 1) continue outer; if (i === 2) break outer; r.push(i + '' + j); } } finally { r.push('f' + i); } } return r.join(); } var r = []; f()", "00,f0,10,f1,f2"),
        ("function f() { try { return 'a'; } finally { try { x.push(1); } finally { x.push(2); } } } var x = []; f() + x.join()", "a1,2"),
        ("let e2; try { null.x; } catch (e) { e2 = e instanceof TypeError; } e2", "true"),
        ("let m; try { naoDefinido; } catch (e) { m = e.name; } m", "ReferenceError"),
        ("let m; try { const c = 1; c = 2; } catch (e) { m = e.name; } m", "TypeError"),
        ("function f() { try { throw 5; } catch { return 'sem param'; } } f()", "sem param"),
        ("let s = ''; try { s += 'a'; throw 1; s += 'b'; } catch (e) { s += 'c'; } finally { s += 'd'; } s", "acd"),
        ("function f(x) { switch (x) { case 1: return 'um'; case 2: case 3: return 'dois-tres'; default: return 'outro'; } } [1, 2, 3, 4].map(f).join()", "um,dois-tres,dois-tres,outro"),
        ("let s = ''; switch (2) { case 1: s += 1; case 2: s += 2; case 3: s += 3; break; case 4: s += 4; } s", "23"),
        ("let s = ''; for (const x of [1, 2, 3]) { switch (x) { case 2: continue; } s += x; } s", "13"),
        ("bloco: { if (true) break bloco; naoChega(); } 'ok'", "ok"),
        ("let i = 0; while (true) { if (++i > 5) break; } i", "6"),
        ("function f() { let a = []; for (let i = 0; i < 3; i++) { try { a.push(() => i); } finally {} } return a.map(g => g()).join(); } f()", "0,1,2"),
        ("let r = 0; for (let i = 0; i < 3; i++) { try { throw i; } catch (e) { r += e; } } r", "3"),
        ("function f(){ throw new RangeError('fora'); } let m; try { f(); } catch (e) { m = e.message + e.name; } m", "foraRangeError"),
    ]);
}

#[test]
fn classes_e_objetos() {
    check(&[
        ("class A { constructor(x) { this.x = x; } get dobro() { return this.x * 2; } static cria() { return new A(4); } } A.cria().dobro", "8"),
        ("class A { f() { return 'A'; } } class B extends A { f() { return super.f() + 'B'; } } new B().f()", "AB"),
        ("class A { constructor(n) { this.n = n; } } class B extends A { constructor() { super(7); this.m = this.n + 1; } } new B().m", "8"),
        ("class A { x = 3; y = this.x * 2; } new A().y", "6"),
        ("function f() { class C { v() { return k; } } let k = 5; return new C().v(); } f()", "5"),
        ("function f() { const k = 9; return class { g() { return k; } }; } new (f())().g()", "9"),
        ("class A { m() { return () => this.v; } } const a = new A(); a.v = 2; a.m()()", "2"),
        ("class P { constructor(x) { this.x = x; } inc(d) { return this.x += d; } } const p = new P(0); const f = d => p.inc(d); for (let i = 0; i < 100; i++) f(1); p.x", "100"),
        ("const o = {}; for (let i = 0; i < 5; i++) o['k' + i] = i; Object.keys(o).length + o.k3", "8"),
        ("const a = []; for (let i = 0; i < 1000; i++) a.push(i * 2); a[500] + a.length", "2000"),
        ("const objs = [{ v: 1 }, { v: 2, w: 0 }, Object.create({ v: 3 })]; let s = 0; for (let k = 0; k < 3; k++) for (const o of objs) s += o.v; s", "18"),
        ("const o = { v: 1 }; let s = 0; for (let i = 0; i < 3; i++) { s += o.v; if (i === 1) Object.defineProperty(o, 'v', { get() { return 10; } }); } s", "12"),
        ("const proto = { v: 1 }; const o = Object.create(proto); let s = 0; for (let i = 0; i < 3; i++) { s += o.v; if (i === 0) o.v = 5; } s", "11"),
        ("const o = { a: 1 }; Object.freeze(o); o.a = 2; o.a", "1"),
        ("async function f() { return 3; } let r; f().then(v => r = v); r", "undefined"),
        ("async function f() { const x = await Promise.resolve(4); return x + 1; } var out; f().then(v => out = v); 1", "1"),
        ("function* g() { yield 1; } typeof g", "function"),
        ("new.target === undefined", "true"),
        ("function F() { return new.target === F; } new F() instanceof F", "true"),
        ("const o = { f() { return this; } }; const g = o.f; g() === globalThis", "true"),
    ]);
}

#[test]
fn limites() {
    check(&[
        ("for (;;) {}", "ERRO script parado: script demorou demais (laço sem fim?) e foi parado"),
        ("function r() { return r(); } r()", "ERRO erro não tratado: RangeError: pilha de chamadas cheia (recursão demais)"),
        ("let x = 0; while (x < 1e5) x++; x", "100000"),
    ]);
}

/// A pilha do motor é de 4 MiB (`stack::BIG_STACK`): o limite de chamadas (180) com callbacks nativos no meio tem de
/// caber em 1 MiB (folga de 4x), no bytecode como cabia na árvore.
#[test]
fn recursao_funda_cabe_na_pilha() {
    // sem otimização as molduras do Rust são outras (o motor da GUI é sempre compilado otimizado)
    if cfg!(debug_assertions) { return; }
    // 59 níveis × (r + map + seta) = 177 chamadas, perto do teto de 180
    for vm in [true, false] {
        let h = std::thread::Builder::new().stack_size(1 << 20).spawn(move || {
            run_with("function r(n) { return n ? [1].map(() => r(n - 1))[0] + 1 : 0; } r(59)", vm)
        }).unwrap();
        assert_eq!(h.join().unwrap(), "59");
    }
}
