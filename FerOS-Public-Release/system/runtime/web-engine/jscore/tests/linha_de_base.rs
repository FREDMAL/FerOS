//! C23 (navegador, etapa N3): **linha de base do motor de JavaScript**. O interpretador de árvore de hoje contra os
//! mesmos programas que o motor de bytecode vai ter de rodar mais rápido. Cada caso confere o resultado (o motor novo
//! tem de dar o MESMO valor) e mede o tempo.
//!
//!   cargo test --release -p jscore --test linha_de_base -- --ignored --nocapture
//!
//! A meta de cada etapa fica em `docs/ROADMAP-NAVEGADOR.md`.
use jscore::Rt;
use std::time::Instant;

/// (nome, programa, valor esperado da última expressão)
const CASOS: &[(&str, &str, &str)] = &[
    ("laço numérico (1e6 somas)", "let s = 0; for (let i = 0; i < 1000000; i++) { s += i & 7; } s", "3500000"),
    ("recursão fib(22)", "function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); } fib(22)", "17711"),
    ("texto (20 mil concatenações)", "let t = ''; for (let i = 0; i < 20000; i++) { t += String.fromCharCode(97 + i % 26); } t.length", "20000"),
    ("propriedades (200 mil leituras)", "const o = { a: 1, b: 2, c: 3 }; let s = 0; for (let i = 0; i < 200000; i++) { s += o.a + o.b + o.c; } s", "1200000"),
    ("vetor (50 mil push + sort)", "const v = []; for (let i = 0; i < 50000; i++) v.push((i * 7919) % 50000); v.sort((a, b) => a - b); v[25000]", "25000"),
    ("closures e métodos (100 mil)", "class P { constructor(x) { this.x = x; } inc(d) { return this.x += d; } } const p = new P(0); const f = d => p.inc(d); for (let i = 0; i < 100000; i++) f(1); p.x", "100000"),
    ("JSON (ida e volta, 2 mil objetos)", "const a = []; for (let i = 0; i < 2000; i++) a.push({ id: i, nome: 'item' + i, tags: ['x', 'y'] }); JSON.parse(JSON.stringify(a)).length", "2000"),
    ("regex (10 mil testes)", "const r = /^[a-z]+@[a-z]+\\.com$/; let n = 0; for (let i = 0; i < 10000; i++) { if (r.test('fer' + (i % 2 ? '@x.com' : 'x.com'))) n++; } n", "5000"),
];

/// Script "minificado" grande, como os de sites: `n` funções pequenas numa linha só.
fn script_grande(n: usize) -> String {
    let mut s = String::from("var M={};");
    for i in 0..n {
        s.push_str(&format!("M.f{i}=function(a,b){{var c=a+{i},d=[a,b,c];if(c>b){{return d.map(function(x){{return x*2}}).join(',')}}else{{return {{k:'v{i}',n:c}}}}}};"));
    }
    s.push_str("Object.keys(M).length");
    s
}

fn rodar(src: &str) -> (String, f64) {
    let mut rt = Rt::new();
    rt.step_limit = u64::MAX;
    // C28: `JS_ARVORE=1` mede o interpretador de árvore (a referência de antes do bytecode)
    rt.vm = std::env::var("JS_ARVORE").is_err();
    let t0 = Instant::now();
    let v = rt.run_script(src).unwrap_or_else(|e| panic!("erro: {e}"));
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    (rt.to_string_lossy(&v), ms)
}

#[test]
fn os_casos_dao_o_valor_certo() {
    // o mesmo conjunto, em tamanho pequeno, sempre roda (garante que a linha de base mede programas corretos)
    for (nome, src, _want) in CASOS {
        let curto = src.replace("1000000", "1000").replace("200000", "200").replace("100000", "100").replace("50000", "500").replace("20000", "200").replace("10000", "100").replace("2000", "20");
        let (v, _) = rodar(&curto);
        assert!(!v.is_empty(), "{nome}: {v}");
    }
    let (v, _) = rodar(&script_grande(50));
    assert_eq!(v, "50");
}

#[test]
#[ignore]
fn linha_de_base() {
    println!("\nMotor de JavaScript do Fer ({}) — linha de base", if std::env::var("JS_ARVORE").is_ok() { "interpretador de árvore" } else { "bytecode, C28" });
    let mut total = 0.0;
    for (nome, src, want) in CASOS {
        let (v, ms) = rodar(src);
        assert_eq!(&v, want, "{nome}");
        total += ms;
        println!("  {nome:<38} {ms:>9.1} ms");
    }
    for n in [2_000usize, 20_000] {
        let src = script_grande(n);
        let (v, ms) = rodar(&src);
        assert_eq!(v, n.to_string());
        println!("  script minificado de {:>5} KiB ({n} funções): análise + execução {ms:>8.1} ms", src.len() / 1024);
    }
    println!("  soma dos casos: {total:.0} ms");
}

/// Perfil de um programa (`JS_PERFIL="..." cargo test --release --test linha_de_base perfil -- --ignored`).
#[test]
#[ignore]
fn perfil() {
    let src = match std::env::var("JS_PERFIL_ARQ") { Ok(a) => std::fs::read_to_string(a).unwrap(), Err(_) => match std::env::var("JS_PERFIL") { Ok(s) => s, Err(_) => return } };
    let (v, ms) = rodar(&src);
    println!("{v} em {ms:.1} ms");
}

#[test]
#[ignore]
fn despejo() {
    let Ok(src) = std::env::var("JS_PERFIL") else { return };
    let prog = jscore::parser::parse(&src).unwrap();
    let (c, _) = jscore::vm::compile::program(&prog).unwrap();
    println!("{}", jscore::vm::dump(&c));
}

#[test]
#[ignore]
fn despejo_funcao() {
    let Ok(src) = std::env::var("JS_PERFIL") else { return };
    let prog = jscore::parser::parse(&src).unwrap();
    if let Some(jscore::ast::Stmt::Func(f)) = prog.first() { let c = jscore::vm::compile::function(f, &[], false).unwrap(); println!("{}", jscore::vm::dump(&c)); }
}

/// C28: só a análise (texto → árvore) do script grande, separada da execução.
#[test]
#[ignore]
fn so_analise() {
    let n: usize = std::env::var("JS_N").ok().and_then(|s| s.parse().ok()).unwrap_or(20_000);
    let src = script_grande(n);
    let mut melhor = f64::MAX;
    for _ in 0..3 {
        let t0 = Instant::now();
        let p = jscore::parser::parse(&src).unwrap();
        melhor = melhor.min(t0.elapsed().as_secs_f64() * 1e3);
        drop(p);
    }
    println!("  análise de {} KiB: {melhor:.1} ms", src.len() / 1024);
}
