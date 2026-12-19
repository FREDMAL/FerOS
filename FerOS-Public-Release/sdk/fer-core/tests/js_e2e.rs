//! Ponta a ponta do JavaScript (como a GUI faz, mas no host): o navegador recebe uma página com scripts (um deles
//! externo, baixado pelo modo `MODE_SCRIPT`), o motor monta o DOM, os scripts e os timers mudam a página e o CSS (com
//! seletores de descendente/atributo e `@media`) decide o que aparece.
//! Com `FER_SNAP_DIR` grava a tela (`navegador-javascript.png`).
use netcore::proto as np;
use fer_core::keymap::Key;
use fer_core::shell::Shell;

fn done(id: u32, status: u16, size: u32) -> np::Done { np::Done { id, status, error: 0, size, name: String::new() } }

const PAGE: &str = r#"<!DOCTYPE html><html class="no-js"><head><title>Carregando…</title>
<style>
  body { background: #f4f6fb; color: #1d2433 }
  .js .aviso-sem-js { display: none }
  header h1 { color: #3949ab }
  #lista li.feita { color: #8a93a6; text-decoration: line-through }
  #lista li[data-prio="alta"] { color: #c62828; font-weight: bold }
  .oculto { display: none }
  @media (min-width: 800px) { .so-celular { display: none } }
  @media (max-width: 600px) { .so-pc { display: none } }
  footer > p { color: #546e7a; font-style: italic }
</style>
<script>document.documentElement.className = 'js';</script>
<script src="/app/tarefas.js"></script>
</head><body>
<header><h1>Tarefas do dia</h1></header>
<p class="aviso-sem-js">Este site precisa de JavaScript.</p>
<p id="resumo">…</p>
<ul id="lista"></ul>
<p id="segredo" class="oculto">Este parágrafo apareceu depois de 1 segundo (setTimeout + classList).</p>
<p class="so-pc">Visto na tela grande (@media min-width).</p><p class="so-celular">Só no celular.</p>
<p>Relógio da página: <b id="tempo">0</b> s · visitas (localStorage): <b id="visitas">?</b></p>
<footer><p>Feito com o motor JavaScript do Fer.</p></footer>
<script>
  const tarefas = Tarefas.carregar();
  const ul = document.getElementById('lista');
  for (const t of tarefas) {
    const li = document.createElement('li');
    li.textContent = `${t.feita ? '[feita]' : '[pendente]'} ${t.titulo}`;
    if (t.feita) li.classList.add('feita');
    if (t.prio) li.dataset.prio = t.prio;
    ul.appendChild(li);
  }
  const pend = tarefas.filter(t => !t.feita).length;
  document.getElementById('resumo').textContent = `${pend} de ${tarefas.length} tarefas pendentes — gerado por JavaScript`;
  document.title = 'Tarefas (' + pend + ')';
  const v = Number(localStorage.getItem('visitas') || 0) + 1;
  localStorage.setItem('visitas', v);
  document.getElementById('visitas').textContent = v;
  let s = 0;
  setInterval(() => { document.getElementById('tempo').textContent = ++s; }, 1000);
  setTimeout(() => document.getElementById('segredo').classList.remove('oculto'), 1000);
</script>
</body></html>"#;

const LIB: &str = r#"
var Tarefas = (function () {
  class Lista {
    static carregar() {
      return [
        { titulo: 'Testar o Wi-Fi no Surface', feita: true },
        { titulo: 'Abrir um site com JavaScript', feita: true },
        { titulo: 'Corrigir o que quebrar', prio: 'alta' },
        { titulo: 'Assistir um vídeo em AV1' },
      ].map((t, i) => ({ id: i + 1, feita: false, ...t }));
    }
  }
  return Lista;
})();
"#;

#[test]
fn a_page_with_scripts_timers_and_css_selectors_renders_in_the_browser() {
    let (w, h) = (1024usize, 768usize);
    let mut s = Shell::new(w, h);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    for c in "naveg".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    for _ in 0..200 { s.update(1.0 / 60.0); s.render(); }
    s.net_state(2, [10, 0, 2, 15], [1; 6], true);
    if let Some(g) = s.take_net_request() { s.net_done(&np::Done { id: g.id, status: 0, error: np::E_TLS, size: 0, name: String::new() }, None); }
    for c in "http://10.0.2.2/app/".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    let r = s.take_net_request().expect("pedido da página");
    assert_eq!(r.mode, np::MODE_PAGE);
    let d = done(r.id, 200, PAGE.len() as u32);
    assert!(s.net_wants_body(&d));
    s.net_done(&d, Some(PAGE.as_bytes()));
    let rs = s.take_net_request().expect("pedido do script externo");
    assert_eq!((rs.mode, rs.url.as_str()), (np::MODE_SCRIPT, "http://10.0.2.2/app/tarefas.js"));
    let d = done(rs.id, 200, LIB.len() as u32);
    assert!(s.net_wants_script(&d));
    s.net_done(&d, Some(LIB.as_bytes()));
    assert!(s.take_net_request().is_none());
    s.render();
    let before = s.render().px.clone();
    // 1,5 s de laço da GUI: o setTimeout mostra o parágrafo escondido e o relógio anda
    for _ in 0..90 { s.update(1.0 / 60.0); s.render(); }
    let px = s.render().px.clone();
    let changed = before.iter().zip(&px).filter(|(a, b)| a != b).count();
    assert!(changed > 500, "os timers mudaram a página ({changed} pixels)");
    // tarefa de prioridade alta em vermelho (seletor de atributo) e o título em índigo (descendente)
    let red = px.iter().filter(|&&p| { let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255); r > 150 && g < 80 && b < 80 }).count();
    let indigo = px.iter().filter(|&&p| { let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255); b > 140 && r < 100 && g < 100 }).count();
    assert!(red > 100 && indigo > 100, "red {red} indigo {indigo}");
    assert!(s.take_js_console().is_none(), "nenhum erro de script");
    if let Ok(dir) = std::env::var("FER_SNAP_DIR") {
        let mut d = Vec::with_capacity(w * h * 3);
        for p in &px { d.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        let f = std::fs::File::create(std::path::Path::new(&dir).join("navegador-javascript.png")).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&d).unwrap();
    }
}

/// C24 (N2½): `requestAnimationFrame` preso ao quadro. Roda só nas voltas que desenham, uma vez por quadro, com a hora
/// do quadro; enquanto a página pede, a interface pede quadros (`is_animating`); quando para, a interface volta a dormir.
#[test]
fn request_animation_frame_runs_once_per_planned_frame_with_the_frame_time() {
    const RAF: &str = r#"<!DOCTYPE html><html><body><p id=o>0</p><script>
        let n = 0, t0 = -1, ultimo = -1, iguais = 0;
        function q(t) {
            if (t0 < 0) t0 = t;
            if (t === ultimo) iguais++;
            ultimo = t;
            n++;
            document.getElementById('o').textContent = n;
            if (n < 30) requestAnimationFrame(q); else console.log('fim ' + n + ' ' + Math.round(t - t0) + ' ' + iguais);
        }
        requestAnimationFrame(q);
    </script></body></html>"#;
    let mut s = Shell::new(1024, 768);
    s.set_unix_time(1_793_795_415);
    s.key(Key::Enter);
    for _ in 0..400 { s.update(1.0 / 60.0); }
    for c in "naveg".chars() { s.key(Key::Char(c)); }
    s.update(0.3);
    s.key(Key::Enter);
    for _ in 0..200 { s.update(1.0 / 60.0); s.render(); }
    s.net_state(2, [10, 0, 2, 15], [1; 6], true);
    if let Some(g) = s.take_net_request() { s.net_done(&np::Done { id: g.id, status: 0, error: np::E_TLS, size: 0, name: String::new() }, None); }
    for c in "http://10.0.2.2/raf/".chars() { s.key(Key::Char(c)); }
    s.key(Key::Enter);
    let r = s.take_net_request().expect("pedido da página");
    let d = done(r.id, 200, RAF.len() as u32);
    assert!(s.net_wants_body(&d));
    s.net_done(&d, Some(RAF.as_bytes()));
    s.render();
    assert!(s.is_animating(), "a página pediu quadros");
    // voltas sem quadro (o Compasso ainda não chegou ao início do próximo): o rAF não anda
    s.set_frame_planned(false);
    for _ in 0..20 { s.update(0.002); }
    assert!(s.take_js_console().is_none_or(|c| !c.contains("fim")));
    // 30 quadros de 1/60 s: os 30 rAF rodam, um por quadro, cada um com a hora do seu
    s.set_frame_planned(true);
    for _ in 0..30 { s.update(1.0 / 60.0); s.render(); }
    let log = s.take_js_console().unwrap_or_default();
    let fim = log.lines().find(|l| l.contains("fim ")).unwrap_or_else(|| panic!("o rAF não terminou: {log}"));
    let v: Vec<i64> = fim.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    assert_eq!(v[0], 30);
    // 29 intervalos de 16,7 ms entre o primeiro e o último quadro (+ os 40 ms das voltas sem quadro, que não contam)
    assert!((v[1] - 483).abs() <= 2, "duração {} ms", v[1]);
    assert_eq!(v[2], 0, "nenhum quadro repetiu a hora");
    for _ in 0..3 { s.update(1.0 / 60.0); }
    assert!(!s.is_animating(), "sem pedido, a interface volta a dormir");
}
