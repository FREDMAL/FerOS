#!/usr/bin/env python3
"""C3.193 — contratos estaticos: carrossel sem fim entre janelas; o navegador em processo proprio recebe as respostas do
net-svc (direito de resposta no IPC do kernel e numeros de pedido proprios); e o motor de CSS de verdade (arvore,
cascata, layout em caixas) desenhando as paginas. Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
win, ipc, sysc = rd("sdk/fer-core/src/shell/win.rs"), rd("kernel/src/ipc/messages.rs"), rd("kernel/src/syscall/mod.rs")
web_app, nsys = rd("apps/browser/src/main.rs"), rd("system/runtime/fer-rt/src/sys.rs")
w = lambda f: rd(f"system/runtime/netcore/src/web/{f}")
dom, css, style, layout, wmod, wtests = w("dom.rs"), w("css.rs"), w("style.rs"), w("layout.rs"), w("mod.rs"), w("tests.rs")
browser, view, js = rd("sdk/fer-core/src/shell/browser.rs"), rd("sdk/fer-core/src/shell/browser/webview.rs"), rd("sdk/fer-core/src/shell/browser/js.rs")
lib, mkf, build = rd("system/runtime/netcore/src/lib.rs"), rd("Makefile"), rd("tools/build/build-userland.sh")
checks = {
    # carrossel
    "carrossel: depois da ultima vem a primeira (e o contrario)": "let neighbor_index = if finger_dir > 0 { (index + n - 1) % n } else { (index + 1) % n };" in win
        and "if order.len() < 2 { return None; }" in win,
    "carrossel: o dedo volta e a vizinha do outro lado entra": "let flip = self.win.swipe.as_ref().is_some_and(|s| !s.released && dx != 0.0 && dx.signum() != s.direction as f32);" in win,
    "carrossel: teste": "fn c3193_swipe_wraps_around_like_a_carousel_in_both_directions()" in win,
    # navegador conectando
    "kernel: quem recebe pode responder a quem puxou a conversa": "contacted_by: u32," in ipc and "e.contacted_by |= send_bit(msg.from);" in ipc
        and "if !may_send(send_mask, msg.to) && !self.may_reply(msg.from, msg.to)" in ipc
        and "if !may_send(send_mask, to) && !ipc.may_reply(ipc_id, to) { return Err(denied); }" in sysc,
    "kernel: o direito de resposta some com o endereco": "for o in s.endpoints.iter_mut() { o.contacted_by &= !send_bit(id); }" in ipc
        and "fn c3193_the_receiver_may_reply_to_whoever_started_the_conversation()" in ipc,
    "navegador: numeros de pedido numa faixa propria": "fn id_base_for(pid: u32) -> u32 { 0x4000_0000 + (pid % 0x3FFF) * 0x1_0000 }" in web_app
        and "if d.id < self.id_base || d.id >= self.id_base + 0x1_0000 { return; }" in web_app and "pub fn getpid() -> u64" in nsys,
    # motor de CSS
    "motor: modulo web no netcore": "pub mod web;" in lib and all(m in wmod for m in ("pub mod css;", "pub mod dom;", "pub mod layout;", "pub mod style;")),
    "arvore: html/head/body sempre e fechamentos implicitos": "el(\"html\", 0, alloc::vec![2, 3]), el(\"head\", 1, Vec::new()), el(\"body\", 1, Vec::new())" in dom
        and "pub fn stylesheet_links(bytes: &[u8]) -> Vec<String>" in dom,
    "css: seletores, especificidade, @media pela janela, cores e calc()": all(x in css for x in ("pub fn parse_selector(s: &str) -> Option<Selector>", "pub fn specificity(s: &Selector) -> u32",
        "pub fn media_matches(q: &str, vp: Viewport) -> bool", "pub fn parse_color(v: &str) -> Option<Rgba>", "fn calc(s: &str) -> Option<Len>")),
    "css: indice de regras por id/classe/tag/atributo/classe do pai": "by_attr: BTreeMap<String, Vec<u32>>," in css and "by_parent_class: BTreeMap<String, Vec<u32>>," in css,
    "estilo: cascata com !important, style= e variaveis var()": "pub struct Vars { parent: Option<Rc<Vars>>, own: Vec<(String, String)> }" in style
        and "fn substitute(v: &str, vars: &Option<Rc<Vars>>, depth: u32) -> String" in style and "pub const UA_CSS: &str" in style,
    "layout: bloco, linha, flex, grid, tabela, flutuantes e posicionadas": all(x in layout for x in ("pub fn block(&mut self", "fn lines(&mut self", "fn flex(&mut self",
        "fn flex_col(&mut self", "fn grid(&mut self", "fn table_row(&mut self", "fn place_abs(&mut self"))
        and ("fn float_row(&mut self" in layout or "fn place_float(&mut self" in layout),  # C3.195: flutuantes com texto contornando
    "layout: bloco dentro de link ocupa a linha e a caixa inteira e tocavel": "Frag::BlockBreak" in layout and "if link != 0 { self.page.items.push(Item::Hit { r: R::new(d.m[3], 0.0, b.w, b.h), link }); }" in layout,
    "testes do motor (pagina realista, flex, grid, formularios)": all(t in wtests for t in ("fn a_realistic_header_with_nav_and_cards()", "fn flex_row_justify_between_and_align_center()",
        "fn grid_columns_with_fr_gap_and_span()", "fn forms_produce_fields_and_buttons()")),
    "navegador: desenha pelo motor e liga toques ao Doc": "Load::Page { doc, status, cut } if st.css_engine && webview::usable(t) && webview::draw(cv, fonts, u, l, st, t, doc, *status, *cut) => {}" in browser
        and "fn map_fields(page: &web::Page, doc: &Doc) -> Vec<Option<usize>>" in view,
    "navegador: folhas externas baixadas e aplicadas": "pub(super) fn next_css(&mut self) -> bool" in view and "pub(super) fn css_done(&mut self" in view
        and "while self.has_slot() && self.next_css() {}" in browser and "if self.css_done(d, body) { return; }" in browser,
    "navegador: o DOM dos scripts tambem passa pelo motor": "t.src = Some(alloc::rc::Rc::new(src.into_bytes()));" in js,
    "navegador: ligado no processo proprio, css=0 desliga": "app.shell.set_css_engine(!css_off);" in web_app and "css_engine: false }" in browser,
    "testes do navegador com o motor": all(t in browser for t in ("fn c3193_css_engine_draws_boxes_follows_links_types_in_fields_and_loads_external_css()",
        "fn c3193_external_stylesheet_arriving_restyles_the_page()", "fn c3193_engine_draws_the_script_dom_and_script_buttons_work()")),
    "versao C3.193 ou depois": (any(f"version=0.24.0-C3.{v}" in build for v in range(193, 200)) or "version=0.25.0-C14" in build),  # C3.194 subiu a versao
    "Makefile roda este contrato": "test-c3193-carrossel-navegador-css.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
