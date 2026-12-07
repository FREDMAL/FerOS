#!/usr/bin/env python3
"""C3.183 — contratos estaticos: o JavaScript das paginas nunca segura a interface (prazo em tempo real, carga em
fatias, digitacao agrupada), a interface que cai volta sozinha e diz por que, e "Fechar todos" sem animacao."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
rt, page, bjs, br, win = rd("system/runtime/web-engine/jscore/src/rt.rs"), rd("system/runtime/web-engine/jscore/src/page.rs"), rd("sdk/fer-core/src/shell/browser/js.rs"), rd("sdk/fer-core/src/shell/browser.rs"), rd("sdk/fer-core/src/shell/win.rs")
gui, nx, kern, proc_, mkf = rd("apps/shell/src/main.rs"), rd("system/runtime/fer-rt/src/rt.rs"), rd("kernel/src/runtime/mod.rs"), rd("kernel/src/proc/task.rs"), rd("Makefile")
checks = {
    "jscore: relogio injetado e prazo por fase": "pub fn set_clock(f: fn() -> u64)" in rt and "pub fn phase(&mut self, steps: u64, ms: u64)" in rt and "c() >= self.deadline" in rt,
    "prazos: tecla 50 ms, timers 12 ms por quadro, script 1,5 s": "pub const TYPE_MS: u64 = 50;" in page and "pub const TIMER_MS: u64 = 12;" in page and "pub const SCRIPT_MS: u64 = 1500;" in page and "self.phase(EVENT_STEPS, TYPE_MS)" in page,
    "carga em fatias (Step::Yield) continuada a cada quadro": "Yield," in page and "Step::Yield => { js.resume = true;" in bjs and "self.browser.js_resume()" in br,
    "digitacao agrupada: letra na hora, script na pausa": "fn js_type_later(" in bjs and "fn js_typed_flush(" in bjs and "self.browser.js_type_later(cur, fi)" in br and "TYPE_QUIET" in bjs,
    "a GUI da o relogio aos scripts": "fer_core::set_js_clock(sys::time_ms)" in gui,
    "panico gravado em /downloads/panico.txt sem alocar": "/downloads/panico.txt" in nx and "struct PanicBuf" in nx,
    "kernel recria a interface que caiu (ate 3 vezes) e passa o motivo": "fn respawn_gui(" in kern and "GUI_RESPAWNS: u32 = 3" in kern and "p.ctx.rdi = gui_restart_arg(n, res)" in kern and "pub fn gui_restart_arg(" in proc_,
    "a interface nova le o motivo e avisa": "call nx_save_start_arg" in nx and "fn restart_report(" in gui and "/downloads/gui-reinicio.txt" in gui,
    "Fechar todos some com tudo sem animacao": "self.win.wins.clear();" in win and "fn c3183_close_all_makes_every_window_vanish_at_once_without_animation" in win,
    "Makefile roda este contrato": "test-c3183-trava-navegador.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
