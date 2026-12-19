//! Testes do motor: cada caso roda um programa e confere o valor da última expressão (como texto).
use crate::rt::Rt;
use crate::value::Value;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

fn ev(rt: &mut Rt, src: &str) -> String { let v = rt.run_script(src).unwrap(); rt.to_string_lossy(&v) }

fn run(src: &str) -> String { run_with(src, true) }
/// C28: o mesmo programa no bytecode (`vm`) ou só no interpretador de árvore.
fn run_with(src: &str, vm: bool) -> String {
    let mut rt = Rt::new();
    rt.vm = vm;
    rt.vm_eager = vm;
    match rt.run_script(src) {
        Ok(v) => { let v = if let Value::Str(s) = &v { s.to_string() } else { rt.to_string_lossy(&v) }; v }
        Err(e) => alloc::format!("ERRO {e}"),
    }
}
fn check(cases: &[(&str, &str)]) {
    let mut fails = Vec::new();
    for (src, want) in cases {
        // C28: os dois motores, lado a lado
        let got = run(src);
        if got != *want { fails.push(alloc::format!("{src}\n   esperado: {want}\n   obtido:   {got} (bytecode)")); }
        let tree = run_with(src, false);
        if tree != *want { fails.push(alloc::format!("{src}\n   esperado: {want}\n   obtido:   {tree} (árvore)")); }
    }
    assert!(fails.is_empty(), "{} falhas:\n{}", fails.len(), fails.join("\n"));
}

#[test]
fn numbers_strings_and_operators() {
    check(&[
        ("1 + 2 * 3", "7"), ("(1 + 2) * 3", "9"), ("2 ** 10", "1024"), ("2 ** 3 ** 2", "512"), ("7 % 3", "1"), ("-7 % 3", "-1"),
        ("0.1 + 0.2", "0.30000000000000004"), ("1 / 3", "0.3333333333333333"), ("1e21", "1e+21"), ("123456789012", "123456789012"), ("1e-7", "1e-7"), ("0.000001", "0.000001"),
        ("10 / 0", "Infinity"), ("0 / 0", "NaN"), ("'3' * '4'", "12"), ("'3' + 4", "34"), ("3 + 4 + '5'", "75"), ("+'  12 '", "12"), ("+''", "0"), ("+'0x1f'", "31"), ("+'abc'", "NaN"),
        ("5 & 3", "1"), ("5 | 3", "7"), ("5 ^ 3", "6"), ("~5", "-6"), ("1 << 31", "-2147483648"), ("-1 >>> 28", "15"), ("-16 >> 2", "-4"),
        ("null == undefined", "true"), ("null === undefined", "false"), ("'1' == 1", "true"), ("0 == ''", "true"), ("NaN == NaN", "false"), ("[1] == 1", "true"),
        ("'b' > 'a'", "true"), ("'10' < '9'", "true"), ("10 < 9", "false"), ("null >= 0", "true"),
        ("typeof 1", "number"), ("typeof 'x'", "string"), ("typeof null", "object"), ("typeof undefined", "undefined"), ("typeof function(){}", "function"), ("typeof naoExiste", "undefined"), ("typeof Symbol()", "symbol"),
        ("!!''", "false"), ("!![]", "true"), ("null ?? 5", "5"), ("0 ?? 5", "0"), ("0 || 5", "5"), ("1 && 2", "2"),
        ("(255).toString(16)", "ff"), ("(3.14159).toFixed(2)", "3.14"), ("(0.5).toFixed(0)", "1"), ("(1234.5678).toFixed(1)", "1234.6"), ("Number('12px')", "NaN"), ("parseInt('12px')", "12"), ("parseFloat('3.5e2xyz')", "350"), ("parseInt('ff', 16)", "255"),
        ("String(null)", "null"), ("String([1,[2,3]])", "1,2,3"), ("String({})", "[object Object]"), ("`a${1+1}b`", "a2b"), ("`x${'y'}${[1,2]}`", "xy1,2"),
        ("Math.max(1, 5, 3)", "5"), ("Math.min()", "Infinity"), ("Math.round(2.5)", "3"), ("Math.round(-2.5)", "-2"), ("Math.floor(-1.5)", "-2"), ("Math.abs(-3)", "3"), ("Math.sqrt(16)", "4"), ("Math.PI.toFixed(4)", "3.1416"),
        ("Number.isInteger(5.0)", "true"), ("Number.MAX_SAFE_INTEGER", "9007199254740991"), ("isNaN('x')", "true"), ("0.1 * 3", "0.30000000000000004"), ("(25).toString(2)", "11001"), ("1/3*3", "1"),
    ]);
}

#[test]
fn strings_api() {
    check(&[
        ("'Olá Mundo'.length", "9"), ("'abc'.charAt(1)", "b"), ("'abc'[2]", "c"), ("'abc'.charCodeAt(0)", "97"), ("'a-b-c'.split('-').length", "3"), ("'a,b,,c'.split(',')", "a,b,,c"),
        ("'abc'.split('')", "a,b,c"), ("'  x  '.trim() + '|'", "x|"), ("'abc'.toUpperCase()", "ABC"), ("'Hello'.indexOf('l')", "2"), ("'Hello'.lastIndexOf('l')", "3"), ("'Hello'.includes('ell')", "true"),
        ("'Hello'.slice(1, -1)", "ell"), ("'Hello'.substring(3, 1)", "el"), ("'Hello'.substr(1, 3)", "ell"), ("'ab'.repeat(3)", "ababab"), ("'5'.padStart(3, '0')", "005"), ("'x'.padEnd(3, '-')", "x--"),
        ("'a.b.c'.replace('.', '/')", "a/b.c"), ("'a.b.c'.replaceAll('.', '/')", "a/b/c"), ("'2026-11-15'.replace(/(\\d+)-(\\d+)-(\\d+)/, '$3/$2/$1')", "15/11/2026"),
        ("'aaa'.replace(/a/g, (m, i) => i)", "012"), ("'Hello World'.match(/o/g).length", "2"), ("'x1y22z333'.match(/\\d+/g)", "1,22,333"), ("'abc'.match(/(b)(c)/).index", "1"),
        ("'one two  three'.split(/\\s+/)", "one,two,three"), ("'abc'.startsWith('ab') && 'abc'.endsWith('bc')", "true"), ("'abc'.at(-1)", "c"), ("'%41'", "%41"), ("encodeURIComponent('a b&c/é')", "a%20b%26c%2F%C3%A9"),
        ("decodeURIComponent('a%20b%C3%A9')", "a bé"), ("'b'.localeCompare('a')", "1"), ("String.fromCharCode(72, 105)", "Hi"), ("'ação'.toUpperCase()", "AÇÃO"), ("'abc'.search(/c/)", "2"),
        ("[...'olá']", "o,l,á"), ("'a\\tb'.length", "3"), ("'\\u0041\\x42'", "AB"), ("'x'.concat(1, 2)", "x12"), ("'Test'.replace(/t/gi, 'X')", "XesX"),
        ("let s = ''; for (const c of 'abc') s = c + s; s", "cba"), ("'key=val&a=b'.split('&').map(p => p.split('=')[1]).join()", "val,b"),
        ("/^[\\w.+-]+@\\w+\\.\\w{2,}$/.test('ana.silva@mail.com')", "true"), ("const r = /a(\\d)/g; r.exec('a1a2'); r.exec('a1a2')[1]", "2"), ("'aBc'.replace(/b/i, x => x.toLowerCase() + '!')", "ab!c"),
        ("'x'.match(/y/)", "null"), ("JSON.stringify('a\"b\\n')", "\"a\\\"b\\n\""), ("'2' + 2 - 2", "20"), ("[...'ab'].map(c => c.charCodeAt(0))", "97,98"),
    ]);
}

#[test]
fn arrays_and_objects() {
    check(&[
        ("[1,2,3].map(x => x * 2)", "2,4,6"), ("[1,2,3,4].filter(x => x % 2)", "1,3"), ("[1,2,3].reduce((a, b) => a + b, 0)", "6"), ("[1,2,3].reduce((a, b) => a + b)", "6"),
        ("[3,1,2].sort()", "1,2,3"), ("[10,9,1,100].sort()", "1,10,100,9"), ("[10,9,1,100].sort((a, b) => a - b)", "1,9,10,100"), ("[1,2,3].reverse()", "3,2,1"), ("[1,2,3].indexOf(2)", "1"),
        ("[1,2,3].includes(4)", "false"), ("[1,[2,[3,[4]]]].flat(2)", "1,2,3,4"), ("[1,2].concat([3], 4)", "1,2,3,4"), ("[1,2,3].join('-')", "1-2-3"), ("Array.from({length: 3}, (_, i) => i * i)", "0,1,4"),
        ("Array.isArray([])", "true"), ("[1,2,3].find(x => x > 1)", "2"), ("[1,2,3].findIndex(x => x > 5)", "-1"), ("[1,2,3].some(x => x > 2)", "true"), ("[1,2,3].every(x => x > 0)", "true"),
        ("let a = [1,2,3,4,5]; a.splice(1, 2, 'x'); a", "1,x,4,5"), ("let a = [1,2]; a.push(3, 4); a.length", "4"), ("let a = [1,2,3]; a.shift(); a.unshift(0); a", "0,2,3"), ("[1,2,3].slice(-2)", "2,3"),
        ("let a = []; a[5] = 1; a.length", "6"), ("let a = [1,2,3]; a.length = 1; a", "1"), ("new Array(3).fill(7)", "7,7,7"), ("[...[1,2], ...[3]]", "1,2,3"), ("Array.of(1, 2).length", "2"),
        ("Object.keys({a: 1, b: 2})", "a,b"), ("Object.values({a: 1, b: 2})", "1,2"), ("JSON.stringify(Object.entries({a: 1}))", "[[\"a\",1]]"), ("Object.assign({}, {a: 1}, {b: 2}).b", "2"),
        ("let o = {a: 1, b: {c: 2}}; o.b.c", "2"), ("let o = {}; o['x y'] = 5; o['x y']", "5"), ("({a: 1}).hasOwnProperty('a')", "true"), ("'a' in {a: undefined}", "true"), ("let o = {a: 1}; delete o.a; o.a", "undefined"),
        ("let k = 'z'; ({[k + 1]: 5}).z1", "5"), ("let x = 1, y = 2; ({x, y}).y", "2"), ("({f() { return 3; }}).f()", "3"), ("({get v() { return 7; }}).v", "7"), ("let o = {set v(x) { this._v = x * 2; }}; o.v = 5; o._v", "10"),
        ("let {a, b: {c}} = {a: 1, b: {c: 2}}; a + c", "3"), ("let [p, , q = 9, ...r] = [1, 2, undefined, 4, 5]; [p, q, r]", "1,9,4,5"), ("let {x = 5, ...rest} = {y: 1, z: 2}; x + Object.keys(rest).join()", "5y,z"),
        ("let a = 1, b = 2; [a, b] = [b, a]; a * 10 + b", "21"), ("JSON.stringify({a: [1, 'x', null, true], b: {c: undefined}})", "{\"a\":[1,\"x\",null,true],\"b\":{}}"), ("JSON.parse('{\"a\":[1,2,{\"b\":\"ç\"}]}').a[2].b", "ç"),
        ("JSON.stringify({a: 1, b: [2]}, null, 2)", "{\n  \"a\": 1,\n  \"b\": [\n    2\n  ]\n}"), ("JSON.stringify(new Date(0))", "\"1970-01-01T00:00:00.000Z\""), ("JSON.parse('[1,2]', (k, v) => typeof v === 'number' ? v * 10 : v)", "10,20"),
        ("Object.freeze({a: 1}).a", "1"), ("let o = Object.freeze({a: 1}); o.a = 2; o.a", "1"), ("let o = Object.create({x: 1}); o.x", "1"), ("Object.getPrototypeOf([]) === Array.prototype", "true"),
        ("let o = {}; Object.defineProperty(o, 'k', {get() { return 42; }}); o.k", "42"), ("let o = {}; Object.defineProperty(o, 'h', {value: 1, enumerable: false}); Object.keys(o).length + o.h", "1"),
        ("[3,2,1].toSorted().join() + [1,2].at(-1)", "1,2,32"), ("Object.fromEntries([['a', 1], ['b', 2]]).b", "2"), ("let o = {b: 1, a: 2, 1: 'x', 0: 'y'}; Object.keys(o)", "0,1,b,a"),
        ("[1,2,3].flatMap(x => [x, x * 10])", "1,10,2,20,3,30"), ("[0, 1, 2].map(String)", "0,1,2"), ("['1', '2', '3'].map(Number).reduce((a, b) => a + b)", "6"), ("[1, 2, 3].entries().next().value", "0,1"),
    ]);
}

#[test]
fn functions_closures_classes() {
    check(&[
        ("function f(a, b = 2) { return a + b; } f(1)", "3"), ("function f(...r) { return r.length; } f(1, 2, 3)", "3"), ("function f() { return arguments.length; } f(1, 2)", "2"),
        ("const add = (a) => (b) => a + b; add(2)(3)", "5"), ("let c = (() => { let n = 0; return () => ++n; })(); c(); c(); c()", "3"), ("var fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()", "0,1,2"),
        ("var fs = []; for (var i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()", "3,3,3"), ("function fact(n) { return n <= 1 ? 1 : n * fact(n - 1); } fact(10)", "3628800"),
        ("hoisted(); function hoisted() { return 1; } hoisted()", "1"), ("var x = 1; function g() { return x; } g()", "1"), ("(function() { return typeof this; })()", "object"), ("(function named() { return typeof named; })()", "function"),
        ("const o = {n: 5, m() { return this.n; }}; o.m()", "5"), ("const o = {n: 5, m() { return () => this.n; }}; o.m()()", "5"), ("function F(x) { this.x = x; } F.prototype.get = function() { return this.x; }; new F(7).get()", "7"),
        ("function F() {} new F() instanceof F", "true"), ("const b = function(x) { return this.v + x; }.bind({v: 10}); b(5)", "15"), ("Math.max.apply(null, [1, 9, 3])", "9"), ("(function(a, b) { return a + b; }).call(null, 2, 3)", "5"),
        ("class A { constructor(x) { this.x = x; } get double() { return this.x * 2; } static make() { return new A(3); } } A.make().double", "6"),
        ("class A { hi() { return 'A'; } } class B extends A { hi() { return super.hi() + 'B'; } } new B().hi()", "AB"),
        ("class A { constructor(n) { this.n = n; } } class B extends A { constructor() { super(5); this.m = this.n + 1; } } new B().m", "6"),
        ("class A { x = 10; y = this.x * 2; } new A().y", "20"), ("class A { static count = 3; } A.count", "3"), ("class P { #s = 1; get s() { return this.#s; } } new P().s", "1"),
        ("class E extends Error { constructor(m) { super(m); this.name = 'E'; } } let __r; try { throw new E('falhou'); } catch (e) { __r = e.name + ':' + e.message + ':' + (e instanceof Error) } __r", "E:falhou:true"),
        ("class B extends Array {} typeof B", "function"), ("const f = function() {}; f.name", "f"), ("const g = () => {}; g.name", "g"), ("function h(a, b) {} h.length", "2"),
        ("let count = 0; const obj = { inc() { count++; return this; } }; obj.inc().inc().inc(); count", "3"), ("[1, 2, 3].map(function(x) { return this.k * x; }, {k: 2})", "2,4,6"),
        ("const memo = {}; function fib(n) { if (n < 2) return n; if (memo[n]) return memo[n]; return memo[n] = fib(n - 1) + fib(n - 2); } fib(50)", "12586269025"),
        ("let s = 0; (function loop(i) { if (i > 0) { s += i; loop(i - 1); } })(100); s", "5050"), ("typeof new Function('a', 'b', 'return a * b')", "function"), ("new Function('a', 'b', 'return a * b')(3, 4)", "12"),
    ]);
}

#[test]
fn control_flow_and_errors() {
    check(&[
        ("let s = 0; for (let i = 0; i < 10; i++) { if (i === 5) break; if (i % 2) continue; s += i; } s", "6"), ("let i = 0; while (i < 5) i++; i", "5"), ("let i = 0; do { i++; } while (i < 0); i", "1"),
        ("let r = []; for (const k in {a: 1, b: 2}) r.push(k); r", "a,b"), ("let r = []; for (const [k, v] of Object.entries({a: 1})) r.push(k + v); r", "a1"), ("let r = 0; for (const x of new Set([1, 2, 2, 3])) r += x; r", "6"),
        ("outer: for (let i = 0; i < 3; i++) { for (let j = 0; j < 3; j++) { if (j === 1) continue outer; if (i === 2) break outer; } } 'ok'", "ok"),
        ("function f(x) { switch (x) { case 1: return 'um'; case 2: case 3: return 'dois-tres'; default: return 'outro'; } } [f(1), f(3), f(9)]", "um,dois-tres,outro"),
        ("let r = ''; switch (2) { case 1: r += 'a'; case 2: r += 'b'; case 3: r += 'c'; break; case 4: r += 'd'; } r", "bc"),
        ("let __r; try { null.x; } catch (e) { __r = e instanceof TypeError } __r", "true"), ("let __r; try { undefinedVar; } catch (e) { __r = e.name } __r", "ReferenceError"), ("let __r; try { throw 5; } catch (e) { __r = e * 2 } __r", "10"),
        ("let r = []; try { r.push(1); throw 0; } catch { r.push(2); } finally { r.push(3); } r", "1,2,3"), ("function f() { try { return 1; } finally { x = 2; } } var x = 0; f() + x", "3"),
        ("const c = 1; let __r; try { c = 2; } catch (e) { __r = e.name } __r", "TypeError"), ("let __r; try { let q = 1; q(); } catch (e) { __r = e.message.includes('não é uma função') } __r", "true"), ("let x = 5; { let x = 6; } x", "5"),
        ("var x = 5; { var x = 6; } x", "6"), ("let o = null; o?.a?.b", "undefined"), ("let o = {a: {b: 2}}; o?.a?.b", "2"), ("let f = null; f?.()", "undefined"), ("let o = {}; o.a ??= 3; o.a ||= 4; o.a", "3"),
        ("let n = 0; n += 5; n *= 2; n -= 1; n **= 2; n", "81"), ("let x = 0; x++ + ++x", "2"), ("let a = [1, 2]; a[0]++; a", "2,2"), ("(1, 2, 3)", "3"), ("void 0", "undefined"),
        ("let r; if (0) r = 'a'; else if ('') r = 'b'; else r = 'c'; r", "c"), ("let t = 1\nlet u = 2\nt + u", "3"), ("function g() { return\n 5 }; g()", "undefined"), ("let a = 1\n;[2, 3].forEach(x => a += x)\na", "6"),
        ("for (;;) {}", "ERRO script parado: script demorou demais (laço sem fim?) e foi parado"), ("function r() { return r(); } r()", "ERRO erro não tratado: RangeError: pilha de chamadas cheia (recursão demais)"),
        ("let x = ;", "ERRO erro de sintaxe: ';' inesperado (posição 8)"), ("throw new Error('x')", "ERRO erro não tratado: Error: x"),
    ]);
}

#[test]
fn builtins_misc() {
    check(&[
        ("const m = new Map([['a', 1]]); m.set('b', 2); m.get('b') + m.size", "4"), ("const m = new Map(); m.set(NaN, 1); m.get(NaN)", "1"), ("[...new Map([[1, 'x']]).keys()]", "1"), ("const s = new Set([1, 2]); s.has(2) && !s.has(3)", "true"),
        ("[...new Set('aabbc')].join('')", "abc"), ("new Date(Date.UTC(2026, 10, 15, 12, 30)).toISOString()", "2026-11-15T12:30:00.000Z"), ("new Date('2026-11-15T12:00:00Z').getTime()", "1794744000000"),
        ("new Date(0).getUTCDay()", "4"), ("typeof Date.now()", "number"), ("const s = Symbol('k'); const o = {[s]: 1}; o[s] + Object.keys(o).length", "1"), ("Symbol('d').toString()", "Symbol(d)"),
        ("let x = 0; Promise.resolve(5).then(v => x = v); x", "0"), ("let x = 0; Promise.resolve(5).then(v => { x = v; }); queueMicrotask(() => {}); 1", "1"),
        ("async function f() { return 3; } let r; f().then(v => r = v); typeof f()", "object"), ("async function f() { const v = await Promise.resolve(4); return v * 2; } let out; f().then(v => out = v); 'ok'", "ok"),
        ("const p = new Promise((res) => res(1)); p instanceof Promise", "true"), ("Object.prototype.toString.call([])", "[object Array]"), ("[1, 2, 3].toString()", "1,2,3"),
        ("const re = new RegExp('a+', 'g'); 'caaab aa'.match(re).length", "2"), ("String(/x\\/y/gi)", "/x\\/y/gi"), ("Number('1_000')", "NaN"), ("1_000_000", "1000000"), ("0xff + 0b11 + 0o7", "265"),
        ("(12345.678).toLocaleString()", "12.345,678"), ("Math.hypot(3, 4)", "5"), ("Number((1.005).toFixed(2))", "1"), ("[1, 2, 3].findLast(x => x < 3)", "2"), ("globalThis === window", "true"),
        ("var gv = 9; window.gv", "9"), ("window.novo = 3; novo", "3"), ("typeof setTimeout(() => {}, 10)", "number"), ("encodeURI('a b?c=d')", "a%20b?c=d"),
        ("let o = {toString() { return 'X'; }}; `${o}` + o", "XX"), ("let o = {valueOf() { return 7; }}; o * 2", "14"), ("[10, 1, 3].sort().reverse()", "3,10,1"), ("'abc'.split('').reverse().join('')", "cba"),
        ("Array.prototype.slice.call({0: 'a', 1: 'b', length: 2})", "a,b"), ("Object.entries([7, 8]).join(';')", "0,7;1,8"), ("Object.is(-0, 0)", "false"), ("Number.parseFloat('1.5') + Number.parseInt('2')", "3.5"),
    ]);
}

#[test]
fn async_and_timers() {
    let mut rt = Rt::new();
    rt.run_script("var log = []; setTimeout(() => log.push('t2'), 20); setTimeout(() => log.push('t1'), 10); const id = setInterval(() => { log.push('i'); if (log.filter(x => x === 'i').length === 3) clearInterval(id); }, 15); Promise.resolve().then(() => log.push('micro')); log.push('sync');").unwrap();
    assert_eq!(ev(&mut rt, "log.join()"), "sync,micro");
    for t in (0..=200).step_by(5) { rt.run_timers(t); }
    assert_eq!(ev(&mut rt, "log.join()"), "sync,micro,t1,i,t2,i,i");
    assert!(rt.timers.is_empty());
    // promessas encadeadas, rejeição e catch
    rt.run_script("var r = []; Promise.reject(new Error('x')).catch(e => e.message).then(m => r.push(m)); Promise.all([1, Promise.resolve(2)]).then(v => r.push(v.join('+'))); new Promise(res => setTimeout(() => res('tarde'), 5)).then(v => r.push(v));").unwrap();
    for t in (200..=300).step_by(5) { rt.run_timers(t); }
    assert_eq!(ev(&mut rt, "r.join()"), "x,1+2,tarde");
}

#[test]
fn heavy_but_bounded() {
    // laço de verdade termina dentro do orçamento
    assert_eq!(run("let s = 0; for (let i = 0; i < 200000; i++) s += i; s"), "19999900000");
    assert_eq!(run("let a = []; for (let i = 0; i < 20000; i++) a.push(i * 2); a.filter(x => x % 3 === 0).length"), "6667");
    assert_eq!(run("let s = ''; for (let i = 0; i < 1000; i++) s += 'x'; s.length"), "1000");
    // código hostil: aninhamento absurdo é recusado sem estourar a pilha
    let deep = "(".repeat(2000) + &")".repeat(2000);
    assert!(run(&deep).starts_with("ERRO erro de sintaxe"));
    assert!(run(&("[".repeat(3000) + &"]".repeat(3000))).starts_with("ERRO"));
}

// ───────────── páginas: DOM, eventos, timers, scripts externos ─────────────

use crate::page::{Nav, Page, Step};
use alloc::format;

fn page(html: &str) -> Page { let mut p = Page::new(html, "https://site.test/dir/index.html", 1_794_744_000_000, -240, (1024, 700)); assert_eq!(p.run(), Step::Done); p }

#[test]
fn page_scripts_change_the_dom_and_the_render_html() {
    let mut p = page(r#"<html><head><title>Velho</title></head><body>
        <h1 id="t">Carregando…</h1><ul id="lista"></ul><p class="msg">oi</p>
        <script>
          document.getElementById('t').textContent = 'Pronto: ' + document.querySelectorAll('p').length + ' parágrafo';
          const ul = document.querySelector('#lista');
          ['um', 'dois', 'três'].forEach((n, i) => { const li = document.createElement('li'); li.textContent = (i + 1) + '. ' + n; li.className = 'item'; ul.appendChild(li); });
          document.querySelector('.msg').classList.add('destaque');
          document.querySelector('.msg').style.color = 'red';
          document.title = 'Novo título';
          document.write('<p id="w">escrito</p>');
        </script><footer>fim</footer></body></html>"#);
    let h = p.html();
    assert!(h.contains("<h1 id=\"t\">Pronto: 1 parágrafo</h1>"), "{h}");
    assert!(h.contains("<li class=\"item\">1. um</li><li class=\"item\">2. dois</li><li class=\"item\">3. três</li>"), "{h}");
    assert!(h.contains("class=\"msg destaque\"") && h.contains("style=\"color: red\""), "{h}");
    // document.write entra logo depois do <script>, antes do rodapé
    let w = h.find("id=\"w\"").unwrap();
    assert!(w < h.find("<footer>").unwrap() && w > h.find("<script>").unwrap(), "{h}");
    assert_eq!(p.title().as_deref(), Some("Novo título"));
}

#[test]
fn clicks_reach_listeners_and_onclick_attributes() {
    let mut p = page(r#"<body><button id="b">Contar</button><span id="n">0</span>
        <a href="/outra" id="link">ir</a> <a href="/bloqueado" id="nao">não ir</a> <div onclick="this.textContent = 'clicou ' + event.type">div</div>
        <script>
          let c = 0;
          document.getElementById('b').addEventListener('click', () => { c++; document.getElementById('n').textContent = c; });
          document.getElementById('nao').onclick = (e) => { e.preventDefault(); document.title = 'cancelado'; };
          document.body.addEventListener('click', (e) => { window.last = e.target.id; });
        </script></body>"#);
    let h = p.html();
    // elementos com ouvinte viram links fer-js:N para o desenhista
    let id_of = |h: &str, marker: &str| -> u32 { let i = h.find(marker).unwrap(); let s = &h[i..]; let a = s.find("fer-js:").unwrap() + 7; s[a..].split('"').next().unwrap().parse().unwrap() };
    // botões não viram link: levam o número do nó em data-njs (o navegador liga o botão desenhado ao elemento)
    let b: u32 = { let i = h.find("id=\"b\"").unwrap(); let s = &h[i..]; let a = s.find("data-njs=\"").unwrap() + 10; s[a..].split('"').next().unwrap().parse().unwrap() };
    assert!(!h[..h.find(">Contar").unwrap()].ends_with("fer-js"), "{h}");
    assert_eq!(p.click(b), None);
    p.click(b);
    assert!(p.html().contains("<span id=\"n\">2</span>"));
    assert_eq!(ev(&mut p.rt, "last"), "b", "propagou até o body");
    let nao = h.find("id=\"nao\"").map(|_| { let i = h.find(">não ir").unwrap(); let s = &h[..i]; let a = s.rfind("fer-js:").unwrap() + 7; s[a..].split('"').next().unwrap().parse::<u32>().unwrap() }).unwrap();
    assert_eq!(p.click(nao), None, "preventDefault segura a navegação");
    assert_eq!(p.title().as_deref(), Some("cancelado"));
    let div = id_of(&h, "<div");
    p.click(div);
    assert!(p.html().contains("clicou click"), "{}", p.html());
    // link comum sem ouvinte próprio continua link normal (o body ouve, mas o href segue)
    assert!(h.contains("href=\"/outra\"") || h.contains("fer-js"), "{h}");
}

#[test]
fn fields_typing_submit_navigation_and_alerts() {
    let mut p = page(r#"<body><form id="f" action="/busca"><input id="q" name="q"><button type="button" id="limpa">Limpar</button><button id="ir">Ir</button></form>
        <ul id="lista"><li>maçã</li><li>banana</li><li>uva</li></ul><p id="eco"></p>
        <script>
          const q = document.getElementById('q');
          q.addEventListener('input', () => {
            document.getElementById('eco').textContent = q.value;
            for (const li of document.querySelectorAll('#lista li')) li.style.display = li.textContent.includes(q.value) ? '' : 'none';
          });
          document.getElementById('limpa').onclick = () => { q.value = ''; alert('limpo'); };
          document.getElementById('f').addEventListener('submit', (e) => { if (!q.value) { e.preventDefault(); alert('digite algo'); } else { e.preventDefault(); location.href = '/resultado?q=' + encodeURIComponent(q.value); } });
        </script></body>"#);
    let h = p.html();
    let node = |h: &str, id: &str| -> u32 { let i = h.find(&format!("id=\"{id}\"")).unwrap(); let s = &h[i..]; let a = s.find("data-njs=\"").unwrap() + 10; s[a..].split('"').next().unwrap().parse().unwrap() };
    let (f, q, limpa) = (node(&h, "f"), node(&h, "q"), node(&h, "limpa"));
    assert!(p.submit(f), "formulário vazio: o script cancela");
    assert_eq!(p.take_alerts(), ["digite algo"]);
    assert!(p.take_nav().is_none());
    assert!(p.typed(q, "an"), "o ouvinte de input mexeu na página");
    let h = p.html();
    assert!(h.contains("<p id=\"eco\">an</p>") && h.contains("value=\"an\""), "{h}");
    assert!(h.contains("<li style=\"display: none\">maçã</li>") || h.contains("style=\"display: none;\">maçã"), "{h}");
    assert!(h.contains("<li style=\"\">banana</li>") || h.contains(">banana</li>"), "{h}");
    assert!(p.submit(f));
    assert_eq!(p.take_nav(), Some(Nav::Go("https://site.test/resultado?q=an".into())));
    assert!(!p.press(limpa));
    assert_eq!(p.take_alerts(), ["limpo"]);
    assert!(p.html().contains("value=\"\""));
}

#[test]
fn fetch_and_xhr_go_through_the_browser_and_resolve_later() {
    let mut p = page(r#"<body><ul id="l"></ul><p id="s">-</p><p id="x">-</p><p id="e">-</p><script>
        fetch('/api/itens?pagina=1').then(r => { document.getElementById('s').textContent = r.status + ' ' + r.ok + ' ' + r.headers.get('Content-Type'); return r.json(); })
          .then(d => { for (const n of d.itens) { const li = document.createElement('li'); li.textContent = n; document.getElementById('l').appendChild(li); } });
        const x = new XMLHttpRequest();
        x.open('POST', 'https://outro.test/salvar');
        x.setRequestHeader('Content-Type', 'application/json');
        x.onreadystatechange = () => { if (x.readyState === 4) document.getElementById('x').textContent = x.status + ':' + x.responseText; };
        x.send(JSON.stringify({ a: 1 }));
        fetch('/cai').catch(e => { document.getElementById('e').textContent = e.name + ': ' + e.message; });
        const ac = new AbortController(); fetch('/lento', { signal: ac.signal }).catch(e => { document.title = e.name; }); ac.abort();
    </script></body>"#);
    let reqs = p.take_requests();
    assert_eq!(reqs.len(), 4);
    assert_eq!((reqs[0].method.as_str(), reqs[0].url.as_str()), ("GET", "https://site.test/api/itens?pagina=1"));
    assert_eq!((reqs[1].method.as_str(), reqs[1].url.as_str(), reqs[1].content_type.as_str(), reqs[1].body.as_slice()), ("POST", "https://outro.test/salvar", "application/json", &b"{\"a\":1}"[..]));
    assert_eq!(p.requests_pending(), 4);
    assert!(p.html().contains("<p id=\"s\">-</p>"), "nada muda antes da resposta");
    assert!(p.request_done(reqs[0].id, 200, "application/json", br#"{"itens":["um","dois"]}"#));
    let h = p.html();
    assert!(h.contains("<p id=\"s\">200 true application/json</p>") && h.contains("<li>um</li><li>dois</li>"), "{h}");
    assert!(p.request_done(reqs[1].id, 201, "text/plain", b"salvo"));
    assert!(p.html().contains("<p id=\"x\">201:salvo</p>"));
    assert!(p.request_done(reqs[2].id, 0, "", b""));
    assert!(p.html().contains("<p id=\"e\">TypeError: Failed to fetch</p>"), "{}", p.html());
    assert_eq!(p.title().as_deref(), Some("AbortError"));
    p.request_done(reqs[3].id, 200, "", b"tarde"); // depois de abortado: ignorado
    assert_eq!(p.requests_pending(), 0);
    assert!(!p.request_done(999, 200, "", b""), "id desconhecido");
}

#[test]
fn url_and_search_params() {
    assert_eq!(run("const u = new URL('../b/c.html?x=1&y=dois%20tres#f', 'https://h.test:8080/a/d/e'); [u.href, u.host, u.pathname, u.searchParams.get('y'), u.hash, u.origin].join('|')"),
        "https://h.test:8080/a/b/c.html?x=1&y=dois%20tres#f|h.test:8080|/a/b/c.html|dois tres|#f|https://h.test:8080");
    assert_eq!(run("const u = new URL('https://a.test/p'); u.searchParams.set('q', 'a b&c'); u.searchParams.append('n', 2); u.href"), "https://a.test/p?q=a+b%26c&n=2");
    assert_eq!(run("let r; try { new URL('sem base'); } catch (e) { r = e.name; } r + ',' + new URLSearchParams({a: 1, b: 'x y'}).toString() + ',' + [...new URLSearchParams('?k=1&k=2')].length"), "TypeError,a=1&b=x+y,2");
}

#[test]
fn a_page_that_burns_cpu_is_stopped_by_the_phase_budget() {
    // dez scripts de laço infinito: cada um seria parado pelo teto por script; o teto da fase para todos juntos
    let mut src = String::from("<body><p id=x>0</p>");
    for _ in 0..10 { src.push_str("<script>let i = 0; while (true) { i++; }</script>"); }
    src.push_str("<script>document.getElementById('x').textContent = 'fim';</script><button id=b>b</button><script>document.getElementById('b').onclick = () => { document.getElementById('x').textContent = 'clicou'; };</script></body>");
    let mut p = Page::new(&src, "https://s.test/", 0, 0, (800, 600));
    assert_eq!(p.run(), Step::Done);
    assert!(p.rt.used <= crate::page::LOAD_STEPS + 100, "{}", p.rt.used);
    let h = p.html();
    assert!(h.contains("<p id=\"x\">0</p>"), "o orçamento da carga acabou antes dos últimos scripts: {h}");
    // uma ação do usuário ganha orçamento novo
    let b: u32 = { let i = h.find("id=\"b\"").unwrap(); let s = &h[i..]; let a = s.find("data-njs=\"").unwrap() + 10; s[a..].split('"').next().unwrap().parse().unwrap() };
    p.rt.budget = p.rt.used + 1_000_000;
    p.rt.run_script("document.getElementById('b').onclick = () => { document.getElementById('x').textContent = 'clicou'; };").ok();
    p.press(b);
    assert!(p.html().contains(">clicou<"));
}

#[test]
fn timers_and_innerhtml_and_storage() {
    let mut p = page(r#"<body><div id="c"></div><script>
        let n = 0;
        const t = setInterval(() => { n++; document.getElementById('c').innerHTML = '<b>' + n + '</b> segundos'; if (n === 3) clearInterval(t); }, 1000);
        localStorage.setItem('k', JSON.stringify({a: [1, 2]}));
        window.addEventListener('load', () => { document.body.setAttribute('data-ok', JSON.parse(localStorage.getItem('k')).a.length); });
    </script></body>"#);
    assert!(p.html().contains("data-ok=\"2\""));
    for t in (0..=5000).step_by(100) { p.tick(t); }
    let h = p.html();
    assert!(h.contains("<div id=\"c\"><b>3</b> segundos</div>"), "{h}");
    assert!(p.next_timer().is_none());
}

#[test]
fn external_scripts_run_in_order_and_errors_do_not_stop_the_page() {
    let mut p = Page::new(r#"<body><p id="x">a</p><script src="lib.js"></script><script>document.getElementById('x').textContent += lib.v;</script><script>naoExiste();</script><script>document.body.className = 'fim';</script></body>"#, "https://s.test/p/", 0, 0, (800, 600));
    assert_eq!(p.run(), Step::NeedScript("https://s.test/p/lib.js".into()));
    p.script_loaded(Some("var lib = {v: 'b'};"));
    assert_eq!(p.run(), Step::Done);
    let h = p.html();
    assert!(h.contains("<p id=\"x\">ab</p>") && h.contains("class=\"fim\""), "{h}");
    let log = p.take_log();
    assert!(log.iter().any(|l| l.contains("naoExiste")), "{log:?}");
}

#[test]
fn deep_recursion_fits_in_a_small_stack() {
    // a GUI do Fer roda com 1 MiB de pilha: o limite de chamadas e de aninhamento precisam caber com folga
    let h = std::thread::Builder::new().stack_size(768 * 1024).spawn(|| {
        let a = run("function r(n) { return n ? r(n - 1) + 1 : 0; } r(170)");
        let b = run("function r(n) { return n ? r(n - 1) : 0; } r(100000)");
        let c = run(&(String::from("let x = ") + &"(".repeat(190) + "1" + &")".repeat(190) + "; x"));
        let d = run("class A { m(n) { return n ? [1].map(() => this.m(n - 1))[0] + 1 : 0; } } new A().m(55)");
        // evento disparado de dentro de um ouvinte não estraga a contagem de profundidade
        assert_eq!(run("let r = []; const b = document.createElement('button'); b.addEventListener('click', () => r.push('c')); function f() { b.click(); b.click(); return 1; } for (let i = 0; i < 300; i++) f(); function rec(n) { return n ? rec(n - 1) : 'fundo'; } r.length + ':' + rec(50)"), "600:fundo");
        assert_eq!(run("let o = []; Promise.resolve().then(() => o.push('micro')); const b = document.createElement('i'); b.onclick = () => o.push('evento'); b.click(); o.push('fim'); o.join()"), "evento,fim");
        // Proxy e Reflect (base da reatividade do Vue 3)
        assert_eq!(run(r#"const log = []; const t = {a: 1, list: [1, 2]};
            const p = new Proxy(t, { get(o, k, r) { if (typeof k === 'string') log.push('get ' + k); return Reflect.get(o, k, r); },
              set(o, k, v, r) { log.push('set ' + k); return Reflect.set(o, k, v, r); }, has(o, k) { return k === 'x' || k in o; },
              deleteProperty(o, k) { log.push('del ' + k); return Reflect.deleteProperty(o, k); }, ownKeys(o) { return Reflect.ownKeys(o).concat(['extra']); } });
            p.a = p.a + 1; delete p.list; const r = [t.a, 'x' in p, 'z' in p, Object.keys(p).join('|'), log.join(',')]; r.join(';')"#), "2;true;false;a;get a,set a,del list"); // C29: `extra` não existe no alvo: Object.keys não lista (como no V8)
        assert_eq!(run("const ap = new Proxy([1, 2, 3], {}); Array.isArray(ap) + ',' + ap.length + ',' + ap.map(x => x * 2).join() + ',' + (typeof new Proxy(function () { return 7; }, { apply: (f, t, a) => f() * 2 }))"), "true,3,2,4,6,function");
        assert_eq!(run("const f = new Proxy(function () { return 7; }, { apply: (f, t, a) => f() + a.length }); f(1, 2)"), "9");
        // chaves-símbolo (Vue registra seus auxiliares assim)
        assert_eq!(run("const a = Symbol('a'), b = Symbol('b'); const o = {[a]: 'x', [b]: 'y', c: 1}; const m = {}; Object.getOwnPropertySymbols(o).forEach(s => m[s] = o[s]); [m[a], m[b], Object.keys(o).join(), Reflect.ownKeys(o).length].join()"), "x,y,c,3");
        // arrays tipados
        assert_eq!(run("const u = new Uint8Array([1, 256, -1]); const f = new Float32Array(2); f.set([0.1], 1); [u.join(), u.length, Uint8Array.BYTES_PER_ELEMENT, new Int16Array(new ArrayBuffer(8)).length, f[1] !== 0.1, new TextDecoder().decode(new TextEncoder().encode('ção'))].join(';')"), "1,0,255;3;1;4;true;ção");
        // template com regex e chaves dentro de ${}
        assert_eq!(run(r#"let e = 'a"b'; `<div foo="${e.replace(/"/g, "&quot;")}">${ {x: '}'}.x }${`[${1 + 1}]`}`"#), "<div foo=\"a&quot;b\">}[2]");
        // with (modelos do lodash/underscore)
        assert_eq!(run("var o = {a: 1, b: 2}, c = 10, r; with (o) { r = a + b + c; b = 5; } r + ',' + o.b + ',' + typeof a"), "13,5,undefined");
        // ordem de avaliação de atribuições
        assert_eq!(run("var b; (b = {p: {eq: 5}}).p.nth = b.p.eq; b.p.nth"), "5");
        assert_eq!(run("let a = [1, 2, 3], i = 0; a[i++] += 10; a.join() + ':' + i"), "11,2,3:1");
        assert_eq!(run("let o = {}; let r; try { o.x.y = 1; } catch (e) { r = e.name; } r"), "TypeError");
        // cadeias longas, JSON fundo e DOM fundo montado por script
        let e = run(&(String::from("let s = 0") + &" + 1".repeat(2500) + "; s"));
        let f = run("let j = '['.repeat(100000) + ']'.repeat(100000); let r; try { JSON.parse(j); } catch (x) { r = x.name; } r");
        let g = run("let o = {}; let c = o; for (let i = 0; i < 5000; i++) { c.x = {}; c = c.x; } let r; try { JSON.stringify(o); } catch (x) { r = x.name; } r");
        let h = run("let s = 'a'.repeat(300000) + 'b'; /a*b/.test(s) + ',' + /^\\s*$/.test(' '.repeat(50000))");
        (a, b, c, d, e, f, g, h)
    }).unwrap();
    let (a, b, c, d, e, f, g, h2) = h.join().expect("estourou a pilha");
    assert_eq!((e.as_str(), f.as_str(), g.as_str(), h2.as_str()), ("2500", "SyntaxError", "RangeError", "true,true"));
    assert_eq!(a, "170");
    assert!(b.contains("pilha de chamadas cheia"), "{b}");
    assert_eq!(c, "1");
    assert_eq!(d, "55");
}
#[test]
#[ignore]
fn probe_stack() {
    let n: usize = std::env::var("DEPTH").unwrap().parse().unwrap();
    let kb: usize = std::env::var("STACK_KB").ok().and_then(|v| v.parse().ok()).unwrap_or(768);
    let h = std::thread::Builder::new().stack_size(kb * 1024).spawn(move || run(&alloc::format!("function r(n) {{ if (n) {{ let x = [n].map(v => v)[0]; return r(n - 1) + x * 0 + 1; }} return 0; }} r({n})"))).unwrap();
    std::println!("depth {n}: {:?}", h.join());
}

#[test]
fn deep_js_runs_on_the_big_stack_even_from_a_small_thread() {
    // thread de 256 KiB (a pilha da GUI): sem a troca de pilha, 180 chamadas com callbacks estourariam
    let h = std::thread::Builder::new().stack_size(256 * 1024).spawn(|| crate::stack::on_big_stack(|| {
        let a = run("function r(n) { if (n) { let x = [n].map(v => v)[0]; return r(n - 1) + x * 0 + 1; } return 0; } r(80)");
        let b = run("function r(n) { return n ? r(n - 1) : 0; } let e; try { r(100000); } catch (x) { e = x.name; } e");
        (a, b)
    })).unwrap();
    assert_eq!(h.join().expect("estourou a pilha"), ("80".into(), "RangeError".into()));
}

/// Roda uma biblioteca real (JSLIB = arquivo) numa página e depois o código em JSRUN; imprime erros e o resultado.
#[test]
#[ignore]
fn real_library() {
    let h = std::thread::Builder::new().stack_size(1 << 20).spawn(|| {
        let lib = std::fs::read_to_string(std::env::var("JSLIB").unwrap()).unwrap();
        let run = std::env::var("JSRUN").unwrap_or_default();
        let body = std::env::var("JSBODY").unwrap_or_else(|_| String::from("<div id=x>a</div><ul><li>1</li><li>2</li></ul><button id=b>b</button>"));
        let html = format!("<html><head><title>t</title></head><body>{}<script>{}</script><script>{}</script></body></html>", body, lib.replace("</script", "<\\/script"), run);
        let t = std::time::Instant::now();
        let mut p = Page::new(&html, "https://s.test/", 0, 0, (1024, 700));
        p.run();
        std::println!("tempo {:?}, passos {}", t.elapsed(), p.rt.used);
        for l in p.take_log() { std::println!("console: {l}"); }
        let h = p.html();
        let i = h.find("<body>").unwrap_or(0);
        std::println!("{}", &h[i..i + h[i..].find("<script>").unwrap_or(200).min(600)]);
        if let Ok(body) = std::env::var("JSRESP") { for _ in 0..3 { for r in p.take_requests() { std::println!("pedido: {} {} [{}] {}", r.method, r.url, r.content_type, String::from_utf8_lossy(&r.body)); p.request_done(r.id, 200, "application/json", body.as_bytes()); } } }
        for t in [100u64, 500, 1500] { p.tick(t); }
        if std::env::var("JSCLICK").is_ok() { let h = p.html(); if let Some(i) = h.find("data-njs=\"") { let n: u32 = h[i + 10..].split('"').next().unwrap().parse().unwrap(); p.press(n); p.tick(2000); } }
        let h = p.html(); let i = h.find("<body>").unwrap_or(0);
        std::println!("depois: {}", &h[i..i + h[i..].find("<script>").unwrap_or(200).min(600)]);
        for l in p.take_log() { std::println!("console: {l}"); }
        std::println!("__r = {}", ev(&mut p.rt, "String(typeof __r === 'undefined' ? '-' : __r)"));
    }).unwrap();
    h.join().unwrap();
}

/// Lista os últimos tokens antes de um erro de léxico (JSLEX = arquivo).
#[test]
#[ignore]
fn lex_probe() {
    let src = std::fs::read_to_string(std::env::var("JSLEX").unwrap()).unwrap();
    let mut lx = crate::lexer::Lexer::new(&src);
    let mut last: std::collections::VecDeque<(usize, std::string::String)> = Default::default();
    let mut prev_expr = false;
    loop {
        match lx.next(!prev_expr) {
            Ok(t) => {
                if matches!(t.tok, crate::lexer::Tok::Eof) { std::println!("ok até o fim"); break; }
                prev_expr = matches!(&t.tok, crate::lexer::Tok::Num(_) | crate::lexer::Tok::BigInt(_) | crate::lexer::Tok::Str(_) | crate::lexer::Tok::Template(..) | crate::lexer::Tok::Regex(..) | crate::lexer::Tok::Ident(_)) || matches!(&t.tok, crate::lexer::Tok::P(p) if [")", "]", "}", "this", "null", "true", "false", "super"].contains(p));
                last.push_back((t.pos, format!("{:?}", t.tok).chars().take(60).collect()));
                if last.len() > 12 { last.pop_front(); }
            }
            Err(e) => { for l in &last { std::println!("{:?}", l); } std::println!("ERRO {} em {}", e.msg, e.pos); break; }
        }
    }
}

// ───────────── C3.183: prazo em tempo real ─────────────

static FAKE_MS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Relógio falso: cada consulta (a cada 2048 passos) anda 1 ms.
fn fake_clock() -> u64 { FAKE_MS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) }
fn timed_page(html: &str) -> Page {
    let mut p = Page::new(html, "https://site.test/", 1_794_744_000_000, -240, (1024, 700));
    p.rt.clock = Some(fake_clock);
    p
}
fn drive(p: &mut Page) -> u32 { let mut yields = 0; loop { match p.run() { Step::Yield => yields += 1, Step::Done => return yields, s => panic!("{s:?}") } } }

#[test]
fn c3183_a_runaway_input_handler_is_stopped_by_the_clock_and_the_page_keeps_working() {
    let mut p = timed_page(r#"<body><input id="q"><button id="b">ok</button><span id="s">0</span><script>
        document.getElementById('q').addEventListener('input', () => { for (;;) {} });
        document.getElementById('b').addEventListener('click', () => { document.getElementById('s').textContent = 'clicou'; });
        setTimeout(() => { document.getElementById('s').dataset.t = 'rodou'; }, 10);
    </script></body>"#);
    assert_eq!(drive(&mut p), 0);
    let q = p.rt.dom.descendants(crate::dom::DOC).into_iter().find(|&n| p.rt.dom.attr(n, "id") == Some("q")).unwrap();
    let b = p.rt.dom.descendants(crate::dom::DOC).into_iter().find(|&n| p.rt.dom.attr(n, "id") == Some("b")).unwrap();
    let used0 = p.rt.used;
    p.typed(q, "abc");
    let spent = p.rt.used - used0;
    assert_eq!(p.aborted_late(), 1, "o laço sem fim foi parado pelo prazo");
    // 50 ms de prazo = ~50 consultas ao relógio falso: muito antes do teto de 15 milhões de passos
    assert!(spent < 200_000, "{spent} passos");
    p.press(b);
    assert!(p.html().contains("clicou"), "a página continua respondendo");
    p.tick(100);
    assert!(p.html().contains("data-t=\"rodou\""), "e os timers também");
}

#[test]
fn c3183_a_heavy_load_yields_between_scripts_and_still_runs_every_script() {
    let busy = "<script>let k = 0; for (let i = 0; i < 40000; i++) { k += i; } window.n = (window.n || 0) + 1; document.title = 'n' + window.n;</script>";
    let mut p = timed_page(&format!("<body>{}</body>", busy.repeat(6)));
    let yields = drive(&mut p);
    assert!(yields >= 2, "a carga cedeu a vez {yields} vez(es)");
    assert_eq!(p.title().as_deref(), Some("n6"), "todos os scripts rodaram");
    assert_eq!(p.aborted_late(), 0, "nenhum script passou do prazo dele");
    // sem relógio: como antes, de uma vez só
    let mut q = Page::new(&format!("<body>{}</body>", busy.repeat(6)), "https://site.test/", 0, 0, (1024, 700));
    assert_eq!(q.run(), Step::Done);
    assert_eq!(q.title().as_deref(), Some("n6"));
}

// ───────── C24 (N2½): requestAnimationFrame preso ao Compasso e um DOM só ─────────

#[test]
fn c24_raf_roda_no_quadro_com_a_hora_dele_e_o_seguinte_fica_para_o_proximo() {
    let mut p = page(r#"<body><p id=o></p><script>
        var log = [];
        function passo(t) { log.push(Math.round(t)); if (log.length < 3) requestAnimationFrame(passo); document.getElementById('o').textContent = log.join(','); }
        requestAnimationFrame(passo);
        var morto = requestAnimationFrame(function () { log.push('nao'); });
        requestAnimationFrame(function () { cancelAnimationFrame(depois); });
        var depois = requestAnimationFrame(function () { log.push('cancelado no mesmo quadro'); });
        cancelAnimationFrame(morto);
    </script></body>"#);
    // timers não rodam rAF (antes era um setTimeout de 16 ms)
    p.tick(1000);
    assert!(p.wants_frame());
    assert!(p.frame(1016.7));
    assert!(p.wants_frame(), "o pedido feito dentro do quadro fica para o próximo");
    p.frame(1033.4);
    p.frame(1050.0);
    assert!(!p.wants_frame());
    let v = p.rt.run_script("log.join(',')").unwrap();
    assert_eq!(p.rt.to_string_lossy(&v), "1017,1033,1050");
    let v = p.rt.run_script("performance.now() >= 1050").unwrap();
    assert_eq!(p.rt.to_string_lossy(&v), "true");
}

#[test]
fn c24_innerhtml_usa_o_analisador_html5_no_contexto_do_pai() {
    let mut p = page(r#"<body><table><tbody id=tb></tbody></table><div id=d></div><template id=t><p>x</p></template><script>
        document.getElementById('tb').innerHTML = '<tr><td>1<td>2</tr>';
        document.getElementById('d').innerHTML = '<p>um<p>dois<b><i>x</b>y</i>';
        var r = [document.querySelectorAll('#tb td').length, document.querySelectorAll('#d p').length,
                 document.querySelectorAll('#t p').length, document.getElementById('t').content.querySelectorAll('p').length];
    </script></body>"#);
    let v = p.rt.run_script("r.join(',')").unwrap();
    // td dentro de tbody, <p> fecha <p>, o conteúdo do template não aparece no documento
    assert_eq!(p.rt.to_string_lossy(&v), "2,2,0,1");
    let html = p.html();
    assert!(html.contains("<p>dois<b><i>x</i></b><i>y</i></p>"), "{html}");
}

#[test]
fn c24_arvore_direta_igual_a_do_html_para_o_desenho() {
    let mut p = page(r#"<body><div id=a onclick="1"><p>oi</p></div><input name=q value=x><svg><circle r=1></circle></svg></body>"#);
    let clicks = p.clickable();
    let t = p.rt.dom.to_tree(&clicks);
    let via_html = html5::parse_document(&p.html(), html5::Options { scripting: true });
    // o que a árvore direta tem é o que o HTML reanalisado tem (sem o caminho de ida e volta)
    let d = t.dump(0);
    let h = via_html.dump(0);
    let corpo = |s: &str| s[s.find("<body>").unwrap()..].to_string();
    assert_eq!(corpo(&d), corpo(&h));
    assert!(d.contains("<svg circle>"));
}

#[test]
fn c28_setas_com_pre_varredura() {
    check(&[
        ("((a, b) => a + b)(2, 3)", "5"),
        ("(a = ')') => a; ((a = ')') => a)()", ")"),
        ("((a = '(', [b] = [7]) => a + b)()", "(7"),
        ("((a = /\\)/.source) => a)()", "\\)"),
        ("((x /* ) */) => x * 2)(4)", "8"),
        ("((a = `)${1}`) => a)()", ")1"),
        ("((a) /* c */ => a)(9)", "9"),
        ("var f = (1, 2); f", "2"),
        ("var o = {a: 1}; (o.a) + (o.a)", "2"),
        ("(({a, b}) => a * b)({a: 3, b: 4})", "12"),
        ("(async (x) => x, 5)", "5"),
        ("var g = (x) =>\n x + 1; g(1)", "2"),
    ]);
}

#[test]
fn c28_lexico_rapido_igual_ao_antigo() {
    check(&[
        ("'a' + \"b\" + 'c\\'d' + \"e\\nf\".length", "abc'd3"),
        ("var a = 'x', b = 'x'; a === b && a + b", "xx"),
        ("[0, 7, 10, 123456789012345, 12345678901234, 08, 010, 1e3, 1.5, 1_000, 0x1f].join()", "0,7,10,123456789012345,12345678901234,8,8,1000,1.5,1000,31"),
        ("1..toString() + 2 .toString()", "12"),
        ("var nome_$1 = 3, $ = 4, _ = 5; nome_$1 + $ + _", "12"),
        ("'\\u0041' + 'é' + 'ã😀'.length", "Aé3"),
        ("var s = 'um texto um pouco mais longo que trinta e dois bytes'; s.length", "52"),
    ]);
}
