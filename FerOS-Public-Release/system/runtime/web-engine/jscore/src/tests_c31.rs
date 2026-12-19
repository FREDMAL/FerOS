//! C31 (N3b, 2ª parte): `Symbol` completo, `BigInt`, `ArrayBuffer`/arrays tipados/`DataView` de verdade, `WeakRef`,
//! módulos ES e `Intl` mínimo. Cada caso roda nos dois modos (bytecode e árvore); as respostas esperadas são as do Node 22.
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

/// C31: módulos: os arquivos ficam em `https://t/`, já lidos (sem rede); `expr` recebe o namespace do principal.
fn modules_with(files: &[(&str, &str)], main: &str, expr: &str, vm: bool) -> String {
    let mut rt = Rt::new();
    rt.vm = vm;
    rt.vm_eager = vm;
    rt.host.url = "https://t/index.html".into();
    for (f, src) in files { if let Err(e) = crate::module::parse_and_register(&mut rt, &alloc::format!("https://t/{f}"), src) { return alloc::format!("ERRO SyntaxError ({e})"); } }
    let code = alloc::format!("var out; __fer_import('https://t/{main}').then((ns) => {{ const f = {expr}; return f(ns); }}).then((v) => {{ out = String(v); }}, (e) => {{ out = 'ERRO ' + (e && e.name); }});");
    if let Err(e) = rt.run_script(&code) { return alloc::format!("ERRO {e}"); }
    rt.run_jobs();
    match rt.run_script("out") { Ok(Value::Str(s)) => s.to_string(), Ok(v) => rt.to_string_lossy(&v), Err(e) => e }
}
fn check_modules(cases: &[(&[(&str, &str)], &str, &str, &str)]) {
    let mut fails = Vec::new();
    for (files, main, expr, want) in cases {
        for vm in [true, false] {
            let got = modules_with(files, main, expr, vm);
            if got != *want { fails.push(alloc::format!("{main} / {expr}\n   esperado: {want}\n   obtido:   {got} ({})", if vm { "bytecode" } else { "árvore" })); }
        }
    }
    assert!(fails.is_empty(), "{} falhas:\n{}", fails.len(), fails.join("\n"));
}

#[test]
fn simbolos_bem_conhecidos() {
    check(&[
        ("const s = Symbol(); [s.description === undefined, Symbol('').description === '', String(s), Symbol('x').toString(), typeof s].join()", "true,true,Symbol(),Symbol(x),symbol"),
        ("[Symbol.for('a') === Symbol.for('a'), Symbol.keyFor(Symbol.for('k')), Symbol.keyFor(Symbol('k')), Symbol.for('a').description].join()", "true,k,,a"),
        ("try { new Symbol(); } catch (e) { out = e instanceof TypeError; } var out; out", "true"),
        ("const o = { [Symbol.toPrimitive](h) { return h === 'number' ? 42 : h === 'string' ? 'str' : 'def'; } }; [+o, `${o}`, o + '', o * 2, o == 'def', String(o)].join()", "42,str,def,84,true,str"),
        ("const d = new Date(0); [typeof (d + 1), typeof (d - 1), d - 0, typeof d[Symbol.toPrimitive]('default')].join()", "string,number,0,string"),
        ("class Even { static [Symbol.hasInstance](n) { return n % 2 === 0; } } [2 instanceof Even, 3 instanceof Even].join()", "true,false"),
        ("const F = function(){}; Object.defineProperty(F, Symbol.hasInstance, { value: () => true }); [1 instanceof F, ({}) instanceof F].join()", "true,true"),
        ("[Object.prototype.toString.call({ [Symbol.toStringTag]: 'Meu' }), Object.prototype.toString.call(new Map()), Object.prototype.toString.call(Promise.resolve()), Object.prototype.toString.call(Math), Object.prototype.toString.call(JSON), String(Symbol.iterator)].join()", "[object Meu],[object Map],[object Promise],[object Math],[object JSON],Symbol(Symbol.iterator)"),
        ("class X { get [Symbol.toStringTag]() { return 'Xis'; } } String(new X())", "[object Xis]"),
        ("const a = [1, 2]; const b = { length: 2, 0: 'x', 1: 'y', [Symbol.isConcatSpreadable]: true }; const c = [3]; c[Symbol.isConcatSpreadable] = false; JSON.stringify([0].concat(a, b, c))", "[0,1,2,\"x\",\"y\",[3]]"),
        ("const sp = { [Symbol.split](s, lim) { return s.toUpperCase() + lim; } }; 'abc'.split(sp, 2)", "ABC2"),
        ("const r = { [Symbol.replace](s, x) { return s + '|' + x; } }; ['ab'.replace(r, 'Z'), 'q'.replaceAll(r, 'W')].join()", "ab|Z,q|W"),
        ("const m = { [Symbol.match](s) { return ['m:' + s]; }, [Symbol.search](s) { return 7; } }; ['xy'.match(m)[0], 'xy'.search(m)].join()", "m:xy,7"),
        ("[typeof RegExp.prototype[Symbol.split], 'a1b2c'.split(/\\d/).join(), RegExp.prototype[Symbol.replace].call(/b/g, 'abcb', '-'), /x/[Symbol.search]('aax')].join()", "function,a,b,c,a-c-,2"),
        ("[Array[Symbol.species] === Array, Map[Symbol.species] === Map, Promise[Symbol.species] === Promise].join()", "true,true,true"),
        ("[Array.prototype[Symbol.unscopables].includes, Object.getPrototypeOf(Array.prototype[Symbol.unscopables])].join()", "true,"),
        ("[Symbol.toPrimitive.toString(), Symbol.hasInstance.description, typeof Symbol.matchAll].join()", "Symbol(Symbol.toPrimitive),Symbol.hasInstance,symbol"),
        ("const o = Object(Symbol('w')); [typeof o, o.valueOf().description, o == o.valueOf()].join()", "object,w,true"),
        ("try { `${Symbol('t')}`; } catch (e) { out = e.constructor.name; } var out; out", "TypeError"),
        ("[1, 2, 3].concat(4, [5, [6]]).length + ',' + Array.prototype.concat.call(1, 2).length", "6,2"),
        ("const o = { valueOf() { return 1; }, toString() { return 'two'; } }; [o + 1, `${o}`, o == 1, [o] + ''].join()", "2,two,true,two"),
    ]);
}

#[test]
fn bigint() {
    check(&[
        ("[typeof 1n, typeof BigInt(5), 10n + 20n, 2n ** 64n, -(2n ** 63n), 0x1fn, 0o17n, 0b101n, 1_000n].join()", "bigint,bigint,30,18446744073709551616,-9223372036854775808,31,15,5,1000"),
        ("[7n / 2n, -7n / 2n, 7n % 3n, -7n % 3n, 7n % -3n].join()", "3,-3,1,-1,1"),
        ("(123456789012345678901234567890n * 987654321098765432109876543210n).toString()", "121932631137021795226185032733622923332237463801111263526900"),
        ("[(2n ** 100n).toString(16), (255n).toString(2), (-255n).toString(36), BigInt.asIntN(8, 255n), BigInt.asUintN(64, -1n), BigInt.asIntN(64, 2n ** 63n)].join()", "10000000000000000000000000,11111111,-73,-1,18446744073709551615,-9223372036854775808"),
        ("[-1n & 0xffn, 5n | -8n, 6n ^ -3n, ~5n, 1n << 70n, -256n >> 4n, -255n >> 4n, 1024n >> -2n].join()", "255,-3,-5,-6,1180591620717411303424,-16,-16,4096"),
        ("[1n == 1, 1n === 1, 2n > 1, 1n < 1.5, 3n >= 3, 10n == '10', '0x10' == 16n, 1n == true, 0n == '', 2n > '1', NaN < 1n].join()", "true,false,true,true,true,true,true,true,true,true,false"),
        ("[BigInt('  123  '), BigInt('0xff'), BigInt(true), BigInt(42), BigInt(-0), BigInt(Number.MAX_SAFE_INTEGER) + 2n].join()", "123,255,1,42,0,9007199254740993"),
        ("var r = []; for (const f of [() => BigInt(1.5), () => BigInt('1.5'), () => 1n + 1, () => +1n, () => 1n / 0n, () => 2n ** -1n, () => 1n >>> 0n, () => JSON.stringify({a: 1n}), () => new BigInt(1), () => Math.max(1n)]) { try { f(); r.push('ok'); } catch (e) { r.push(e.constructor.name); } } r.join()", "RangeError,SyntaxError,TypeError,TypeError,RangeError,RangeError,TypeError,TypeError,TypeError,TypeError"),
        ("[Number(2n ** 53n + 1n), Number(-5n), parseInt('12n'), String(10n), 10n + '', `${-3n}`, [1n, 2n].join('-')].join()", "9007199254740992,-5,12,10,10,-3,1-2"),
        ("let x = 5n; x++; x += 10n; x *= 2n; x--; let y = x; [x, y--, y, -x, !0n, !1n, 0n ? 'a' : 'b'].join()", "31,31,30,-31,true,false,b"),
        ("const o = { 1n: 'um' }; [o[1], o['1'], new Map([[1n, 'a']]).get(1n), new Set([1n, 1n, 2n]).size, [3n, 1n, 2n].sort().join(), Object.is(0n, -0n), [0n].includes(-0n)].join()", "um,um,a,2,1,2,3,true,true"),
        ("[BigInt.prototype.toString.call(Object(9n)), Object(3n) + 1n, typeof Object(3n), Object.prototype.toString.call(1n), (5n).valueOf() === 5n].join()", "9,4,object,[object BigInt],true"),
        ("BigInt.prototype.toJSON = function () { return this.toString() + 'n'; }; JSON.stringify({ a: 12n, b: [1n] })", "{\"a\":\"12n\",\"b\":[\"1n\"]}"),
        ("let f = 1n; for (let i = 1n; i <= 30n; i++) f *= i; f.toString()", "265252859812191058636308480000000"),
        ("function fib(n) { let a = 0n, b = 1n; for (let i = 0; i < n; i++) [a, b] = [b, a + b]; return a; } fib(150).toString()", "9969216677189303386214405760200"),
        ("[(2n ** 128n) / 3n, (10n ** 40n) % 97n, (3n ** 200n) / (7n ** 50n)].join()", "113427455640312821154458202477256070485,91,147689269781346654697366079240021362541982658661987020"),
        ("[1n < 2, 2 > 1n, 9007199254740993n > 9007199254740992, 9007199254740993n == 9007199254740992, 1n < Infinity, -1n > -Infinity].join()", "true,true,true,false,true,true"),
        ("[(123n).toLocaleString('en-US'), (1234567n).toLocaleString('pt-BR')].join(' ')", "123 1.234.567"),
    ]);
}

#[test]
fn arrays_tipados_e_dataview() {
    check(&[
        ("const f = new Float32Array([1.5, -2]); const u = new Uint8Array(f.buffer); [u.length, Array.from(u).join(' '), f.byteLength, u.buffer === f.buffer].join()", "8,0 0 192 63 0 0 0 192,8,true"),
        ("const b = new ArrayBuffer(8); const v = new DataView(b); v.setUint16(0, 0x1234); v.setUint16(2, 0x1234, true); v.setFloat32(4, 1.5); [Array.from(new Uint8Array(b)).join(','), v.getUint16(0), v.getUint16(2), v.getUint16(2, true), v.getFloat32(4)].join(' ')", "18,52,52,18,63,192,0,0 4660 13330 4660 1.5"),
        ("const i = new Int32Array(2); i[0] = 2 ** 31; i[1] = -1; const u = new Uint32Array(i.buffer); [i[0], u[0], u[1], new Int8Array([200, -200, 1.9])[0], new Uint8ClampedArray([300, -5, 1.5, 2.5, 254.5])].join(' ')", "-2147483648 2147483648 4294967295 -56 255,0,2,2,254"),
        ("const a = new Uint8Array([1, 2, 3, 4, 5]); const s = a.subarray(1, 4); s[0] = 99; [a.join(), s.length, s.byteOffset, a.slice(-2).join(), a.slice(1, 3).buffer === a.buffer].join(' ')", "1,99,3,4,5 3 1 4,5 false"),
        ("const a = new Uint16Array(4); a.set([1, 2], 1); a.set(new Uint8Array([7]), 3); [a.join(), (() => { try { a.set([1, 2], 3); } catch (e) { return e.constructor.name; } })()].join(' ')", "0,1,2,7 RangeError"),
        ("const a = new Float64Array([3, -1, NaN, 10, 2, -0, 0]); a.sort(); [Array.from(a).map(x => Object.is(x, -0) ? '-0' : String(x)).join(), new Int8Array([5, 1, 4]).sort((x, y) => y - x).join()].join(' ')", "-1,-0,0,2,3,10,NaN 5,4,1"),
        ("const a = new Int16Array([1, 2, 3, 4]); [a.map(x => x * 1000).join(), a.filter(x => x % 2).join(), a.reduce((s, x) => s + x), a.indexOf(3), a.includes(5), a.find(x => x > 2), a.findLast(x => x < 4), a.every(x => x > 0), a.at(-1), a.join('-')].join(' ')", "1000,2000,3000,4000 1,3 10 2 false 3 3 true 4 1-2-3-4"),
        ("const a = new Uint8Array([1, 2, 3]); [[...a].join(), Array.from(a.entries()).join(';'), [...a.keys()].join(), Object.keys(a).join(), JSON.stringify(a), Array.isArray(a), a instanceof Uint8Array, Object.prototype.toString.call(a)].join(' ')", "1,2,3 0,1;1,2;2,3 0,1,2 0,1,2 {\"0\":1,\"1\":2,\"2\":3} false true [object Uint8Array]"),
        ("const a = new Uint8Array(4); [a[10], a[-1], '2' in a, '7' in a, (a[10] = 5, a[10]), Object.keys(a).length, a.length, delete a[0]].join()", ",,true,false,,4,4,false"),
        ("const T = Object.getPrototypeOf(Uint8Array); [T.name, typeof T.from, Uint8Array.BYTES_PER_ELEMENT, Float64Array.BYTES_PER_ELEMENT, new Uint8Array(3).BYTES_PER_ELEMENT, Object.getPrototypeOf(Int8Array.prototype) === T.prototype, Uint8Array.from([1, 2], x => x * 3).join(), Int16Array.of(1, -2).join()].join(' ')", "TypedArray function 1 8 1 true 3,6 1,-2"),
        ("var r = []; for (const f of [() => new Uint8Array(-1), () => Uint8Array(2), () => new Uint16Array(new ArrayBuffer(3)), () => new Uint32Array(new ArrayBuffer(8), 2), () => new DataView(new ArrayBuffer(2)).getUint32(0), () => new BigInt64Array([1]), () => new TypedArray()]) { try { f(); r.push('ok'); } catch (e) { r.push(e.constructor.name); } } var TypedArray = Object.getPrototypeOf(Int8Array); r.join()", "RangeError,TypeError,RangeError,RangeError,RangeError,TypeError,TypeError"),
        ("const b = new BigInt64Array(2); b[0] = -5n; b[1] = 2n ** 63n; const u = new BigUint64Array(b.buffer); [b[0], b[1], u[0], typeof b[0], new DataView(b.buffer).getBigInt64(0, true)].join(' ')", "-5 -9223372036854775808 18446744073709551611 bigint -5"),
        ("const a = new Uint8Array([1, 2, 3, 4, 5]); a.copyWithin(0, 3); a.fill(9, 3); [a.join(), a.reverse().join(), a.toReversed().join(), a.with(0, 7).join(), a.join()].join(' ')", "4,5,3,9,9 9,9,3,5,4 4,5,3,9,9 7,9,3,5,4 9,9,3,5,4"),
        ("const buf = new ArrayBuffer(16); const s = buf.slice(4, 8); [buf.byteLength, s.byteLength, ArrayBuffer.isView(new DataView(buf)), ArrayBuffer.isView(buf), new Uint8Array(buf, 4, 2).length, new Float32Array(buf, 8).length].join()", "16,4,true,false,2,2"),
        ("const e = new TextEncoder().encode('ação'); [e.length, e.constructor.name, new TextDecoder().decode(e), new TextDecoder().decode(e.buffer), new TextDecoder().decode(new DataView(e.buffer, 0, 2))].join()", "6,Uint8Array,ação,ação,a�"),
        ("const t = new Uint8Array(4); const r = new TextEncoder().encodeInto('aé!', t); [r.read, r.written, t.join()].join(' ')", "3 4 97,195,169,33"),
        ("class Bytes extends Uint8Array { soma() { return this.reduce((a, b) => a + b, 0); } } const x = new Bytes([1, 2, 3]); [x.soma(), x.length, x instanceof Uint8Array, x.map(v => v * 2) instanceof Bytes].join()", "6,3,true,true"),
        ("const f = new Float32Array(1); f[0] = 0.1; const d = new Float64Array(1); d[0] = 0.1; [f[0], d[0], String(new Uint8Array([1, 2]))].join(' ')", "0.10000000149011612 0.1 1,2"),
        ("let s = 0; const a = new Float64Array(1000); for (let i = 0; i < a.length; i++) a[i] = i * 0.5; for (const x of a) s += x; s", "249750"),
        ("const dv = new DataView(new ArrayBuffer(12), 2, 8); dv.setInt32(0, -2, true); dv.setUint8(7, 255); [dv.byteOffset, dv.byteLength, dv.getInt32(0, true), dv.getUint32(0), dv.getInt8(7), new Uint8Array(dv.buffer)[9]].join()", "2,8,-2,4278190079,-1,255"),
    ]);
}

#[test]
fn weakref_e_colecoes_fracas() {
    check(&[
        ("const o = { a: 1 }; const r = new WeakRef(o); [r.deref() === o, r.deref().a, Object.prototype.toString.call(r), typeof WeakRef.prototype.deref].join()", "true,1,[object WeakRef],function"),
        ("var r = []; for (const f of [() => new WeakRef(1), () => new WeakRef(Symbol.for('x')), () => new WeakRef(Symbol('ok')), () => WeakRef({}), () => new FinalizationRegistry(), () => new WeakMap().set(1, 2), () => new WeakSet().add('s'), () => new WeakMap([[{}, 1]]), () => new WeakMap([[1, 1]])]) { try { f(); r.push('ok'); } catch (e) { r.push(e.constructor.name); } } r.join()", "TypeError,TypeError,ok,TypeError,TypeError,TypeError,TypeError,ok,TypeError"),
        ("const fr = new FinalizationRegistry(v => {}); const t = {}, tok = {}; fr.register({}, 'x', tok); [fr.unregister(tok), fr.unregister(tok), fr.register(t, 1), (() => { try { fr.register(t, t); } catch (e) { return e.constructor.name; } })(), Object.prototype.toString.call(fr)].join()", "true,false,,TypeError,[object FinalizationRegistry]"),
        ("const wm = new WeakMap(); const k = {}; wm.set(k, 5); [wm.get(k), wm.has(k), wm.has({}), 'size' in wm, typeof wm.forEach, wm.delete(k), wm.has(k), Object.prototype.toString.call(wm)].join()", "5,true,false,false,undefined,true,false,[object WeakMap]"),
        ("const ws = new WeakSet(); const k = {}; ws.add(k); [ws.has(k), ws.delete(k), ws.has(k), typeof ws[Symbol.iterator], 'size' in ws, Object.prototype.toString.call(ws)].join()", "true,true,false,undefined,false,[object WeakSet]"),
        ("const m = new Map([[1, 'a']]); [m.size, [...m].length, typeof m.forEach].join()", "1,1,function"),
    ]);
}

#[test]
fn intl_minimo() {
    check(&[
        ("[(1234567.891).toLocaleString('en-US'), (1234567.891).toLocaleString('pt-BR'), (0.5).toLocaleString('pt-BR'), (-1234.5).toLocaleString('en-US'), (1e21).toLocaleString('pt-BR'), NaN.toLocaleString('en-US'), (12).toLocaleString('pt-BR', { minimumFractionDigits: 2 }), (1.005).toLocaleString('en-US', { maximumFractionDigits: 2 })].join(' | ')", "1,234,567.891 | 1.234.567,891 | 0,5 | -1,234.5 | 1.000.000.000.000.000.000.000 | NaN | 12,00 | 1.01"),
        ("const c = (l, o, x) => new Intl.NumberFormat(l, o).format(x); [c('pt-BR', { style: 'currency', currency: 'BRL' }, 1234.5), c('en-US', { style: 'currency', currency: 'USD' }, -1234.5), c('pt-BR', { style: 'currency', currency: 'USD' }, 9.99), c('en-US', { style: 'currency', currency: 'EUR' }, 1234.5), c('pt-BR', { style: 'currency', currency: 'EUR' }, 1234.5), c('en-US', { style: 'currency', currency: 'JPY' }, 1234.5), c('pt-BR', { style: 'currency', currency: 'BRL', currencyDisplay: 'code' }, 1)].join(' | ')", "R$ 1.234,50 | -$1,234.50 | US$ 9,99 | €1,234.50 | € 1.234,50 | ¥1,235 | BRL 1,00"),
        ("const c = (l, o, x) => new Intl.NumberFormat(l, o).format(x); [c('en-US', { style: 'percent' }, 0.256), c('pt-BR', { style: 'percent', maximumFractionDigits: 1 }, 0.256), c('en-US', { maximumFractionDigits: 0 }, 2.5), c('pt-BR', { minimumIntegerDigits: 3 }, 7), c('en-US', { useGrouping: false }, 12345.678), c('en-US', { maximumSignificantDigits: 3 }, 123456), c('pt-BR', { signDisplay: 'always' }, 5), c('en-US', { style: 'unit', unit: 'kilometer-per-hour' }, 50)].join(' | ')", "26% | 25,6% | 3 | 007 | 12345.678 | 123,000 | +5 | 50 km/h"),
        ("const c = (l, o, x) => new Intl.NumberFormat(l, o).format(x); [c('en-US', { notation: 'compact' }, 1234), c('pt-BR', { notation: 'compact' }, 1234), c('en-US', { notation: 'compact' }, 1500000), c('pt-BR', { notation: 'compact' }, 1500000), c('en-US', { notation: 'compact', compactDisplay: 'long' }, 2500000), c('pt-BR', { notation: 'compact', compactDisplay: 'long' }, 2500000), c('en-US', { notation: 'compact' }, 999), c('en-US', { notation: 'compact' }, 123456)].join(' | ')", "1.2K | 1,2 mil | 1.5M | 1,5 mi | 2.5 million | 2,5 milhões | 999 | 123K"),
        ("[new Intl.NumberFormat('en-US').formatToParts(-1234.5).map(p => p.type + ':' + p.value).join(','), JSON.stringify(new Intl.NumberFormat('pt-BR').resolvedOptions()), [1, 2, 3].map(new Intl.NumberFormat('pt-BR', { minimumFractionDigits: 1 }).format).join(' ')].join(' | ')", "minusSign:-,integer:1,group:,,integer:234,decimal:.,fraction:5 | {\"locale\":\"pt-BR\",\"numberingSystem\":\"latn\",\"style\":\"decimal\",\"minimumIntegerDigits\":1,\"minimumFractionDigits\":0,\"maximumFractionDigits\":3,\"useGrouping\":\"auto\",\"notation\":\"standard\",\"signDisplay\":\"auto\",\"roundingIncrement\":1,\"roundingMode\":\"halfExpand\",\"roundingPriority\":\"auto\",\"trailingZeroDisplay\":\"auto\"} | 1,0 2,0 3,0"),
        ("const d = new Date(Date.UTC(2026, 11, 25, 15, 4, 5)); const o = { timeZone: 'UTC' }; [d.toLocaleDateString('en-US', o), d.toLocaleTimeString('en-US', o), d.toLocaleString('en-US', o), d.toLocaleDateString('pt-BR', o), d.toLocaleTimeString('pt-BR', o), d.toLocaleString('pt-BR', o)].join(' | ')", "12/25/2026 | 3:04:05 PM | 12/25/2026, 3:04:05 PM | 25/12/2026 | 15:04:05 | 25/12/2026, 15:04:05"),
        ("const d = new Date(Date.UTC(2026, 11, 25, 15, 4, 5)); const f = (l, o) => new Intl.DateTimeFormat(l, Object.assign({ timeZone: 'UTC' }, o)).format(d); ['full', 'long', 'medium', 'short'].map(s => f('en-US', { dateStyle: s }) + ' / ' + f('pt-BR', { dateStyle: s })).join(' | ')", "Friday, December 25, 2026 / sexta-feira, 25 de dezembro de 2026 | December 25, 2026 / 25 de dezembro de 2026 | Dec 25, 2026 / 25 de dez. de 2026 | 12/25/26 / 25/12/2026"),
        ("const d = new Date(Date.UTC(2026, 11, 25, 15, 4, 5)); const f = (l, o) => new Intl.DateTimeFormat(l, Object.assign({ timeZone: 'UTC' }, o)).format(d); [...['full', 'long', 'medium', 'short'].map(s => f('en-US', { timeStyle: s }) + ' / ' + f('pt-BR', { timeStyle: s })), f('en-US', { dateStyle: 'long', timeStyle: 'short' }), f('pt-BR', { dateStyle: 'long', timeStyle: 'short' }), f('en-US', { dateStyle: 'short', timeStyle: 'short' }), f('pt-BR', { dateStyle: 'short', timeStyle: 'short' })].join(' | ')", "3:04:05 PM Coordinated Universal Time / 15:04:05 Horário Universal Coordenado | 3:04:05 PM UTC / 15:04:05 UTC | 3:04:05 PM / 15:04:05 | 3:04 PM / 15:04 | December 25, 2026 at 3:04 PM | 25 de dezembro de 2026 às 15:04 | 12/25/26, 3:04 PM | 25/12/2026, 15:04"),
        ("const d = new Date(Date.UTC(2026, 0, 5, 9, 4, 5)); const f = (l, o) => new Intl.DateTimeFormat(l, Object.assign({ timeZone: 'UTC' }, o)).format(d); const sets = [{ weekday: 'long' }, { weekday: 'short' }, { month: 'long' }, { month: 'short' }, { month: 'long', year: 'numeric' }, { month: 'short', day: 'numeric' }, { day: '2-digit', month: '2-digit', year: 'numeric' }, { year: 'numeric', month: 'long', day: 'numeric' }, { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' }, { weekday: 'short', month: 'short', day: 'numeric' }, { hour: '2-digit', minute: '2-digit' }, { hour: 'numeric', minute: '2-digit', hour12: false }, { hour: 'numeric' }, { year: 'numeric' }, { month: 'numeric', day: 'numeric' }, { year: 'numeric', month: 'numeric' }, { month: 'short', year: 'numeric' }]; sets.map(o => f('en-US', o) + ' / ' + f('pt-BR', o)).join(' | ')", "Monday / segunda-feira | Mon / seg. | January / janeiro | Jan / jan. | January 2026 / janeiro de 2026 | Jan 5 / 5 de jan. | 01/05/2026 / 05/01/2026 | January 5, 2026 / 5 de janeiro de 2026 | Monday, January 5, 2026 / segunda-feira, 5 de janeiro de 2026 | Mon, Jan 5 / seg., 5 de jan. | 09:04 AM / 09:04 | 09:04 / 9:04 | 9 AM / 09 | 2026 / 2026 | 1/5 / 05/01 | 1/2026 / 01/2026 | Jan 2026 / jan. de 2026"),
        ("const d = new Date(Date.UTC(2026, 0, 5, 0, 4, 5)); [new Intl.DateTimeFormat('en-US', { hour: 'numeric', minute: 'numeric', hour12: false, timeZone: 'UTC' }).format(d), new Intl.DateTimeFormat('en-US', { hour: 'numeric', timeZone: 'UTC' }).format(d), new Intl.DateTimeFormat('pt-BR', { timeZone: 'America/Sao_Paulo', timeStyle: 'long' }).format(d), new Intl.DateTimeFormat('en-US', { timeZone: 'America/Sao_Paulo', timeStyle: 'long' }).format(d), new Intl.DateTimeFormat('pt-BR', { timeZone: 'UTC' }).formatToParts(d).map(p => p.type).join(',')].join(' | ')", "00:04 | 12 AM | 21:04:05 BRT | 9:04:05 PM GMT-3 | day,literal,month,literal,year"),
        ("const r = new Intl.DateTimeFormat('pt-BR', { timeZone: 'UTC' }).resolvedOptions(); const r2 = new Intl.DateTimeFormat('en-US', { hour: 'numeric', timeZone: 'UTC' }).resolvedOptions(); [JSON.stringify(r), JSON.stringify(r2)].join(' | ')", "{\"locale\":\"pt-BR\",\"calendar\":\"gregory\",\"numberingSystem\":\"latn\",\"timeZone\":\"UTC\",\"year\":\"numeric\",\"month\":\"2-digit\",\"day\":\"2-digit\"} | {\"locale\":\"en-US\",\"calendar\":\"gregory\",\"numberingSystem\":\"latn\",\"timeZone\":\"UTC\",\"hourCycle\":\"h12\",\"hour12\":true,\"hour\":\"numeric\"}"),
        ("[['b', 'a', 'á', 'A', 'B', 'é', 'e', '10', '9', 'Z', 'z'].sort(new Intl.Collator('pt-BR').compare).join(' '), ['a10', 'a9', 'a1'].sort(new Intl.Collator('en', { numeric: true }).compare).join(' '), new Intl.Collator('pt', { sensitivity: 'base' }).compare('a', 'Á'), new Intl.Collator('pt', { sensitivity: 'accent' }).compare('a', 'A'), new Intl.Collator('en').compare('a', 'A'), 'ação'.localeCompare('acao', 'pt-BR'), 'a'.localeCompare('b'), 'résumé'.localeCompare('resume', 'en', { sensitivity: 'base' }), ['Ana', 'álvaro', 'Bruno', 'andré'].sort((x, y) => x.localeCompare(y, 'pt-BR')).join()].join(' | ')", "10 9 a A á b B e é z Z | a1 a9 a10 | 0 | 0 | -1 | 1 | -1 | 0 | álvaro,Ana,andré,Bruno"),
        ("[[0, 1, 1.5, 2, 21].map(n => new Intl.PluralRules('en-US').select(n)).join(), [0, 1, 1.5, 2, 21].map(n => new Intl.PluralRules('pt-BR').select(n)).join(), [1, 2, 3, 4, 11, 21, 22, 23, 101].map(n => new Intl.PluralRules('en-US', { type: 'ordinal' }).select(n)).join(), new Intl.PluralRules('pt-BR', { type: 'ordinal' }).select(2), new Intl.PluralRules('en').resolvedOptions().pluralCategories.join()].join(' | ')", "other,one,other,other,other | one,one,one,other,other | one,two,few,other,other,one,two,few,one | other | one,other"),
        ("const f = (l, o) => new Intl.RelativeTimeFormat(l, o); [[-1, 'day'], [1, 'day'], [0, 'day'], [-2, 'day'], [3, 'hour'], [-1, 'month'], [1, 'year'], [-5, 'minute'], [10, 'second'], [-1, 'week'], [2, 'days'], [-1000, 'year']].map(([v, u]) => f('en-US').format(v, u) + ' / ' + f('pt-BR').format(v, u)).join(' | ')", "1 day ago / há 1 dia | in 1 day / em 1 dia | in 0 days / em 0 dia | 2 days ago / há 2 dias | in 3 hours / em 3 horas | 1 month ago / há 1 mês | in 1 year / em 1 ano | 5 minutes ago / há 5 minutos | in 10 seconds / em 10 segundos | 1 week ago / há 1 semana | in 2 days / em 2 dias | 1,000 years ago / há 1.000 anos"),
        ("const f = (l) => new Intl.RelativeTimeFormat(l, { numeric: 'auto' }); [[-1, 'day'], [1, 'day'], [0, 'day'], [-1, 'year'], [0, 'second'], [1, 'month'], [-1, 'week'], [3, 'day']].map(([v, u]) => f('en-US').format(v, u) + ' / ' + f('pt-BR').format(v, u)).join(' | ')", "yesterday / ontem | tomorrow / amanhã | today / hoje | last year / ano passado | now / agora | next month / próximo mês | last week / semana passada | in 3 days / em 3 dias"),
        ("[new Intl.ListFormat('en-US').format(['a', 'b', 'c']), new Intl.ListFormat('pt-BR').format(['a', 'b', 'c']), new Intl.ListFormat('en-US', { type: 'disjunction' }).format(['a', 'b', 'c']), new Intl.ListFormat('pt-BR', { type: 'disjunction' }).format(['a', 'b']), new Intl.ListFormat('pt-BR').format(['só']), new Intl.ListFormat('en').format([])].join(' | ')", "a, b, and c | a, b e c | a, b, or c | a ou b | só | "),
        ("[Intl.getCanonicalLocales('PT-br').join(), Intl.getCanonicalLocales(['en-us', 'pt-BR']).join(), Intl.NumberFormat.supportedLocalesOf(['pt-BR', 'xx']).join(), typeof Intl, Object.prototype.toString.call(Intl), Object.prototype.toString.call(new Intl.NumberFormat('en')), (() => { try { new Intl.NumberFormat('en', { style: 'currency' }); } catch (e) { return e.constructor.name; } })(), (() => { try { Intl.getCanonicalLocales('a_b!'); } catch (e) { return e.constructor.name; } })()].join(' | ')", "pt-BR | en-US,pt-BR | pt-BR | object | [object Intl] | [object Intl.NumberFormat] | TypeError | RangeError"),
        ("[(123456789n).toLocaleString('en-US'), (123456789n).toLocaleString('pt-BR'), new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(12345678901234567890n), [1234.5, 2].toLocaleString('en-US'), new Intl.NumberFormat('pt-BR').format('1234.5')].join(' | ')", "123,456,789 | 123.456.789 | $12,345,678,901,234,567,890.00 | 1,234.5,2 | 1.234,5"),
    ]);
}

#[test]
fn modulos_es() {
    check_modules(&[
        (&[("main.js", "import { soma, PI } from './mat.js';\nimport dobro from './dobro.js';\nexport const r = soma(1, 2) + dobro(PI);"), ("mat.js", "export function soma(a, b) { return a + b; }\nexport const PI = 3;"), ("dobro.js", "export default function (x) { return x * 2; }")], "main.js", "(ns) => ns.r", "9"),
        (&[("main.js", "import * as m from './m.js';\nexport const keys = Object.keys(m).join();\nexport const tag = Object.prototype.toString.call(m);\nexport { m };"), ("m.js", "export const b = 2, a = 1;\nexport default 'd';\nexport function z() {}")], "main.js", "(ns) => [ns.keys, ns.tag, ns.m.default, typeof ns.m.z, Object.isExtensible(ns.m), Object.getPrototypeOf(ns.m)].join('|')", "a,b,default,z|[object Module]|d|function|false|"),
        (&[("main.js", "import { n, inc } from './c.js';\nconst a = n; inc(); inc();\nexport const r = [a, n];"), ("c.js", "export let n = 0;\nexport function inc() { n++; }")], "main.js", "(ns) => ns.r.join()", "0,2"),
        (&[("main.js", "export * from './a.js';\nexport { x as y, default as d } from './b.js';\nexport * as bns from './b.js';"), ("a.js", "export const p = 'p', q = 'q';"), ("b.js", "export const x = 'x';\nexport default 'bd';")], "main.js", "(ns) => [Object.keys(ns).join(), ns.p, ns.y, ns.d, ns.bns.x].join('|')", "bns,d,p,q,y|p|x|bd|x"),
        (&[("main.js", "import { a } from './a.js';\nexport const r = a();"), ("a.js", "import { b } from './b.js';\nexport function a() { return 'a' + b(); }"), ("b.js", "import { a } from './a.js';\nexport function b() { return typeof a; }")], "main.js", "(ns) => ns.r", "afunction"),
        (&[("main.js", "import './efeito.js';\nimport './efeito.js';\nexport const r = globalThis.cont;"), ("efeito.js", "globalThis.cont = (globalThis.cont || 0) + 1;")], "main.js", "(ns) => ns.r", "1"),
        (&[("main.js", "var x = 1; let y = 2; function f() {}\nexport const r = [typeof globalThis.x, typeof globalThis.f, typeof this, (function () { return typeof this; })()].join();")], "main.js", "(ns) => ns.r", "undefined,undefined,undefined,undefined"),
        (&[("main.js", "import { nao } from './a.js';\nexport const r = 1;"), ("a.js", "export const sim = 1;")], "main.js", "(ns) => ns.r", "ERRO SyntaxError"),
        (&[("main.js", "import { v } from './a.js';\ntry { v = 2; } catch (e) { globalThis.err = e.constructor.name; }\nexport const r = globalThis.err + v;"), ("a.js", "export const v = 1;")], "main.js", "(ns) => ns.r", "TypeError1"),
        (&[("main.js", "export const r = import('./lazy.js').then((m) => m.default + m.x);"), ("lazy.js", "export default 40;\nexport const x = 2;")], "main.js", "(ns) => ns.r", "42"),
        (&[("main.js", "export class Ponto { constructor(x) { this.x = x; } dobro() { return new Ponto(this.x * 2); } }\nexport default class { nome() { return 'anon'; } }\nexport const p = new Ponto(4).dobro().x;")], "main.js", "(ns) => [ns.p, new ns.default().nome(), ns.default.name, ns.Ponto.name].join()", "8,anon,default,Ponto"),
        (&[("main.js", "import def, { a as b, 'com espaço' as c } from './a.js';\nexport { def as 'novo nome' };\nexport const r = [def, b, c].join();"), ("a.js", "const a = 'A', s = 'S';\nexport { a, s as 'com espaço' };\nexport default 'D';")], "main.js", "(ns) => ns.r + '|' + ns['novo nome']", "D,A,S|D"),
        (&[("main.js", "import { inc, get } from './m.js';\nexport const r = (() => { let s = 0; for (let i = 0; i < 1000; i++) { inc(); s += get(); } return s; })();"), ("m.js", "let n = 0;\nexport const inc = () => { n++; };\nexport function get() { return n; }")], "main.js", "(ns) => ns.r", "500500"),
        (&[("main.js", "export const u = import.meta.url;\nexport const res = import.meta.resolve('./x/y.js');")], "main.js", "(ns) => [ns.u.endsWith('/main.js'), ns.res.endsWith('/x/y.js')].join()", "true,true"),
        (&[("main.js", "import { a } from './a.js';\nexport const r = a;"), ("a.js", "throw new RangeError('falhou');\nexport const a = 1;")], "main.js", "(ns) => ns.r", "ERRO RangeError"),
        (&[("main.js", "export default function () { return 'x'; }\nexport const nome = (await Promise.resolve('tla'));")], "main.js", "(ns) => [ns.default.name, ns.default(), ns.nome].join()", "default,x,tla"),
    ]);
}


/// C31: `<script type="module">` numa página: rodam depois dos clássicos, em ordem, baixando o que importam pela
/// rede da página; `nomodule` não roda; `DOMContentLoaded` só depois dos módulos.
#[test]
fn pagina_com_modulos() {
    let html = r#"<html><body><div id="o"></div>
<script>var log = ['clássico 1']; document.addEventListener('DOMContentLoaded', () => log.push('DOMContentLoaded'));</script>
<script type="module">import { f } from './lib/f.js'; log.push('módulo 1: ' + f()); document.getElementById('o').textContent = f();</script>
<script nomodule>log.push('nomodule (não devia)');</script>
<script type="module" src="./m2.js"></script>
<script>log.push('clássico 2');</script>
</body></html>"#;
    let mut p = crate::Page::new(html, "https://site.test/pasta/index.html", 0, 0, (800, 600));
    assert_eq!(p.run(), crate::Step::Done);
    assert!(p.loading(), "a carga espera os módulos");
    // a rede: responde o que a página pedir, até não sobrar nada
    let files = [("https://site.test/pasta/lib/f.js", "import { g } from '../g.js'; export function f() { return 'f' + g; }"),
                 ("https://site.test/pasta/g.js", "export const g = 'G';"),
                 ("https://site.test/pasta/m2.js", "import { f } from './lib/f.js'; log.push('módulo 2: ' + f());")];
    for _ in 0..10 {
        let reqs = p.take_requests();
        if reqs.is_empty() { break; }
        for r in reqs {
            let body = files.iter().find(|(u, _)| *u == r.url).map(|x| x.1).unwrap_or("");
            p.request_done(r.id, if body.is_empty() { 404 } else { 200 }, "text/javascript", body.as_bytes());
        }
    }
    assert!(!p.loading(), "terminou a carga");
    let log = p.rt.run_script("log.join(' | ')").unwrap();
    assert_eq!(p.rt.to_string_lossy(&log), "clássico 1 | clássico 2 | módulo 1: fG | módulo 2: fG | DOMContentLoaded");
    assert!(p.html().contains("fG"));
}
#[test]
fn arrays_com_buracos() {
    check(&[
        ("const a = new Array(3); [a.length, 0 in a, a[0], a.map(x => 1).length, JSON.stringify(a.map(x => 1)), a.filter(() => true).length, Object.keys(a).length, a.join('-')].join('|')", "3|false||3|[null,null,null]|0|0|--"),
        ("let n = 0; [, 1, , 2].forEach(() => n++); const b = []; b[5] = 'x'; [n, b.length, Object.keys(b).join(), b.indexOf(undefined), b.includes(undefined), b.reduce((s, x) => s + x, ''), b.some(x => x === undefined)].join('|')", "2|6|5|-1|true|x|false"),
        ("const s = new Array(3).concat(['a', 'b']).map(x => x + '!'); [s.length, String(s), 1 in s, s[3]].join('|')", "5|,,,a!,b!|false|a!"),
        ("const a = [1, , 3]; const c = a.slice(); delete c[0]; [1 in a, a.hasOwnProperty(1), [...a].length, Array.from(a).join(), c.flat().join(), a.every(x => x), JSON.stringify(a), Object.entries(a).length].join('|')", "false|false|3|1,,3|3|true|[1,null,3]|2"),
        ("const a = [3, , 1]; a.sort(); [a.length, a[0], a[1], String(a[2])].join('|')", "3|1|3|undefined"),
        ("const a = []; a.length = 2; a.push(1); [a.length, a.map(x => x * 2).join(), Object.keys(a).join()].join('|')", "3|,,2|2"),
    ]);
}

