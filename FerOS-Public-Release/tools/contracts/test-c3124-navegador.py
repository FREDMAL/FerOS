#!/usr/bin/env python3
"""C3.124 — contratos estaticos: layout da pagina em fatias e video desacoplado da interface (fila de prontos)."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
U = R 
browser = (U / "sdk/fer-core/src/shell/browser.rs").read_text()
mv = (U / "system/runtime/media/mp3core/src/video.rs").read_text()
gvideo = (U / "apps/shell/src/video.rs").read_text()

checks = {
    "layout por bloco (wrap_block) e o de uma vez so nos testes": "fn wrap_block(" in browser and "#[cfg(test)]\nfn wrap_doc(" in browser,
    "layout em fatias com orcamento por quadro": "fn step(&mut self, fonts: &mut Fonts, u: f32, width: f32, doc: &Doc, imgs: &[ImgState], budget: usize) -> bool" in browser
        and "const LAYOUT_SLICE_WORK: usize = 2500;" in browser,
    "so linhas finais na tela (flex do fim espera no tail)": "tail: Vec<VLine>" in browser and "apply_flex_layout(&mut fin, width, u);" in browser,
    "layout novo feito por tras do antigo completo": "pending: RefCell<Option<Wrap>>" in browser and "if cache.is_none() { *cache = pend.take(); }" in browser,
    "quadros continuam enquanto o layout anda": ("!c.complete) || t.pending.borrow().is_some() { self.dirty = true; }" in browser or "!c.complete) || t.pending.borrow().is_some() || webview::stale(t) { self.dirty = true; }" in browser),  # C3.193: e o motor de CSS
    "equivalencia testada com o layout de uma vez": "c3124_layout_in_slices_is_identical_to_the_one_shot_layout" in browser,
    "pintura so das linhas visiveis": "wr.ys.partition_point(|&y0| y0 <= scroll)" in browser and "if yy > bottom + 8.0 * u { break; }" in browser,
    "fila de quadros prontos com teto fixo": "pub const READY_MAX: usize = 3;" in mv and "pub struct ReadyQueue<F>" in mv and "pub fn take_due(" in mv,
    "GUI usa a fila: decodificar e mostrar separados": "ready: mv::ReadyQueue<YuvFrame>" in gvideo and "c.ready.take_due(t, |f| st.recycle(f))" in gvideo,
    "sem decodificar nesta volta, o quadro da hora ainda sai da fila": ("Self::show_next(c, shell, usb, t as f64, decode);" in gvideo or "Self::show_next(c, shell, usb, t as f64, decode, live);" in gvideo
        # C22.9: o quadro da hora sai da fila na volta do vblank (`select`), decodificando ou não
        or "Self::show_next(c, shell, usb, tp, decode, live, select)" in gvideo) and "if decode && !c.ended && c.ready.wants_more()" in gvideo,
    "memoria da fila entra na checagem de abertura": "(mv::READY_MAX as u64 + 1) * (meta.width as u64 * meta.height as u64 * 3 / 2)" in gvideo,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
