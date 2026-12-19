//! C28 (N3a): bibliotecas de verdade nos dois motores (bytecode e árvore), lado a lado. As bibliotecas não vêm no
//! repositório: `JS_LIBS=<pasta com os pacotes do npm extraídos>` (veja `tools/vectors/js-libs.sh`).
//!
//!   JS_LIBS=... cargo test --release -p jscore --test bibliotecas -- --ignored --nocapture
use jscore::rt::Rt;
use jscore::value::Value;
use std::time::Instant;

/// (nome, arquivo dentro de JS_LIBS, programa que usa a biblioteca)
const CASOS: &[(&str, &str, &str)] = &[
    ("lodash", "lodash-4.17.21/package/lodash.min.js", "[_.chunk([1,2,3,4,5],2).length, _.sortBy([{a:3},{a:1},{a:2}],'a').map(o=>o.a).join(''), _.template('oi <%= n %>!')({n:'Fer'}), JSON.stringify(_.groupBy([1.2,1.5,2.1],Math.floor)), _.uniq([1,2,1,3]).length, _.debounce.length, _.merge({a:{b:1}},{a:{c:2}}).a.c, _.camelCase('foo bar-baz')].join('|')"),
    ("underscore", "underscore-1.13.6/package/underscore-umd-min.js", "[_.map([1,2,3],x=>x*3).join(), _.template('<%- t %>')({t:'<b>'}), _.range(5).length, _.pluck([{n:1},{n:2}],'n').join(), _.isEqual({a:[1]},{a:[1]})].join('|')"),
    ("moment", "moment-2.30.1/package/min/moment.min.js", "[moment('2024-01-15').add(3,'days').format('YYYY-MM-DD'), moment('2024-03-01').diff(moment('2024-01-01'),'days'), moment.utc('2020-02-29T12:00:00Z').format('dddd HH:mm')].join('|')"),
    ("dayjs", "dayjs-1.11.10/package/dayjs.min.js", "[dayjs('2024-01-31').add(1,'month').format('YYYY-MM-DD'), dayjs('2024-05-05').day(), dayjs('2023-12-25').isBefore('2024-01-01')].join('|')"),
    ("handlebars", "handlebars-4.7.8/package/dist/handlebars.min.js", "Handlebars.compile('Oi {{nome}}! {{#each itens}}[{{this}}]{{/each}} {{#if ok}}sim{{else}}não{{/if}}')({nome:'Fer',itens:[1,2],ok:true})"),
    ("immutable", "immutable-4.3.4/package/dist/immutable.min.js", "const m = Immutable.Map({a:1}).set('b',2); const l = Immutable.List([1,2,3]).push(4).map(x=>x*2); JSON.stringify(m.toJS()) + '|' + l.toArray().join() + '|' + Immutable.is(Immutable.Map({x:1}), Immutable.Map({x:1}))"),
    ("rxjs", "rxjs-7.8.1/package/dist/bundles/rxjs.umd.min.js", "let r = []; rxjs.of(1,2,3,4).pipe(rxjs.filter(x=>x%2===0), rxjs.map(x=>x*10)).subscribe(v=>r.push(v)); rxjs.from([5,6]).pipe(rxjs.reduce((a,b)=>a+b,0)).subscribe(v=>r.push(v)); r.join()"),
    ("d3", "d3-7.8.5/package/dist/d3.min.js", "[d3.scaleLinear().domain([0,10]).range([0,100])(5), d3.sum([1,2,3]), d3.format('.2f')(Math.PI), d3.extent([5,1,9]).join(), d3.range(0,1,0.25).length, d3.interpolate('red','blue')(0.5)].join('|')"),
    ("jquery", "jquery-3.7.1/package/dist/jquery.min.js", "const d = $('<div class=\"a\"><span>x</span><span>y</span></div>'); [d.find('span').length, d.find('span').last().text(), d.hasClass('a'), $.extend({a:1},{b:2}).b, $.map([1,2],x=>x+1).join(), typeof $.ajax].join('|')"),
    ("preact", "preact-10.19.3/package/dist/preact.min.js", "const { h, render } = preact; const el = document.createElement('div'); render(h('ul', null, [1,2,3].map(i => h('li', { key: i }, 'item ' + i))), el); el.innerHTML"),
    ("react", "react-18.2.0/package/umd/react.production.min.js", "const e = React.createElement('p', { id: 'x' }, 'oi', React.createElement('b', null, '!')); [e.type, e.props.id, React.Children.count(e.props.children), typeof React.useState].join('|')"),
    ("vue", "vue-3.4.15/package/dist/vue.global.prod.js", "const { reactive, computed, effect } = Vue; const s = reactive({ n: 1 }); const d = computed(() => s.n * 2); let log = []; effect(() => log.push(s.n)); s.n = 5; [d.value, log.join()].join('|')"),
    ("alpine", "alpinejs-3.13.3/package/dist/cdn.min.js", "typeof Alpine + '|' + typeof Alpine.data"),
    ("chart.js", "chart.js-4.4.1/package/dist/chart.umd.js", "typeof Chart + '|' + typeof Chart.register"),
];

fn rodar(lib: &str, uso: &str, vm: bool) -> (String, f64) { rodar_m(lib, uso, vm, false) }
fn rodar_m(lib: &str, uso: &str, vm: bool, eager: bool) -> (String, f64) {
    let mut rt = Rt::new();
    rt.vm = vm;
    rt.vm_eager = eager;
    rt.step_limit = 2_000_000_000;
    let t0 = Instant::now();
    let a = rt.run_script(lib);
    let r = match a {
        Err(e) => format!("ERRO ao carregar: {e}"),
        Ok(_) => match rt.run_script(uso) {
            Ok(v) => if let Value::Str(s) = &v { s.to_string() } else { rt.to_string_lossy(&v) },
            Err(e) => format!("ERRO {e}"),
        },
    };
    (r, t0.elapsed().as_secs_f64() * 1e3)
}

#[test]
#[ignore]
fn bibliotecas_nos_dois_motores() {
    let Ok(dir) = std::env::var("JS_LIBS") else { println!("JS_LIBS não definido: nada a testar"); return };
    let mut diferentes = Vec::new();
    for (nome, arq, uso) in CASOS {
        let Ok(lib) = std::fs::read_to_string(format!("{dir}/{arq}")) else { println!("  {nome:<11} (arquivo ausente)"); continue };
        let (a, ta) = jscore::stack::on_big_stack(|| rodar(&lib, uso, false));
        let (b, tb) = jscore::stack::on_big_stack(|| rodar(&lib, uso, true));
        // e tudo traduzido na primeira vez (cobre o compilador na biblioteca inteira)
        let (c, _) = jscore::stack::on_big_stack(|| rodar_m(&lib, uso, true, true));
        let mark = if a == b && a == c { "igual" } else { diferentes.push(*nome); "DIFERENTE" };
        if a != c { println!("              tudo traduzido: {}", c.chars().take(200).collect::<String>()); }
        println!("  {nome:<11} {mark:<9} árvore {ta:>7.1} ms  bytecode {tb:>7.1} ms  {}", if a.chars().count() > 90 { a.chars().take(90).collect::<String>() + "…" } else { a.clone() });
        if a != b { println!("              bytecode: {}", if b.chars().count() > 200 { b.chars().take(200).collect::<String>() } else { b.clone() }); }
    }
    assert!(diferentes.is_empty(), "resultados diferentes em {diferentes:?}");
}
