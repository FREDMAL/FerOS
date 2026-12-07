#!/usr/bin/env python3
"""C3.123 — contratos estaticos da preempcao por timer e do ritmo da GUI. Nao substituem `make test-qemu` nem o aparelho."""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
K = R / "kernel/src"
sched = (K / "sched/engine.rs").read_text()
kernel = (K / "runtime/mod.rs").read_text()
process = (K / "proc/task.rs").read_text()
kmain = (K / "init/mod.rs").read_text()
grub = (R / "boot/x86_64/grub/grub.cfg").read_text()
U = R 
pacer = (U / "sdk/fer-core/src/pacer.rs").read_text()
gmain = (U / "apps/shell/src/main.rs").read_text()
gvideo = (U / "apps/shell/src/video.rs").read_text()
browser = (U / "sdk/fer-core/src/shell/browser.rs").read_text()

irq = kernel[kernel.index("pub extern \"C\" fn exception_dispatch"):]
irq = irq[:irq.index("let name = arch::EXCEPTION_NAMES")]

checks = {
    # C3.130: o relogio passou a 1000 Hz; o quantum continua 20 ms (20 ticks)
    "quantum de 20 ms (20 ticks a 1000 Hz)": "pub const DEFAULT_QUANTUM_TICKS: u8 = 20;" in sched and "pub const TIMER_HZ: u32 = 1000;" in kernel,
    "decisao pura: so Ring 3, so processo do grupo, so quantum vencido": "pub const fn should_preempt(enabled: bool, from_user: bool, group_task_running: bool, quantum_expired: bool)" in sched,
    "IRQ nao toca PROCS/Sched: so guarda o quadro e sai pelo caminho do watchdog":
        "arch::save_user_trap_frame(slot, f as *const TrapFrame)" in irq and "arch::resume_kernel(RAW_PREEMPT)" in irq and "PROCS.get" not in irq and "sched." not in irq,
    "driver de disco nunca e preemptado": "filter(|&s| s == *CUR.get() && s < MAX_PROCS)" in irq and "IRQ_STATE.clear_running();" in kernel,
    "watchdog conta depois de matar, antes de preemptar": irq.index("[WATCHDOG]") < irq.index("RAW_PREEMPT"),
    "retomada e RunFresh a partir do UserCtx (RunSaved continua fechado)":
        "UserCtx::from_trap_frame(unsafe { &*f })" in kernel and "ContextPick::RunSaved(_) => unreachable!" in kernel,
    "codigo de retorno proprio": "pub const RAW_PREEMPT: i64 = -6;" in process,
    "watchdog mede CPU sem ceder a vez, atravessando preempcoes":
        "pub wd_left: u64," in process and "watchdog_deadline(ticks(), wd, wd_left)" in kernel and "p.wd_left = left;" in kernel,  # C3.129: TICKS atomico
    "preempcao nao conta como ping-pong (livelock)": "switches = 0; // quantum expirou" in kernel,
    "serial sem enxurrada de BOOT-PROC": "let verbose = g.entries[i] <= 3;" in kernel,  # C3.129: contador no grupo compartilhado
    "fer.preempt=0 desliga e ha entrada de diagnostico no GRUB": "fer.preempt=0" in kmain and "fer.preempt=0" in grub,
    "GUI: em interacao, trabalho de fundo pesado espera com teto": "pub const MAX_DEFER_MS: u64 = 100;" in pacer and "pub fn may_run(" in pacer,
    "GUI: decodificacao de video passa pelo ritmo": "pacer.may_run(fer_core::pacer::Task::VideoDecode" in gmain and "pub fn service(&mut self, shell: &mut Shell, usb: &mut Usb, decode: bool)" in gvideo,
    "GUI: biblioteca e arquivos passam pelo ritmo": "Task::Library" in gmain and "Task::FsWork" in gmain,
    "GUI: mede latencia entrada -> tela": "pacer.note_input(" in gmain and "pacer.presented(sys::time_ms());" in gmain and "/downloads/responsividade.txt" in gmain,
    "navegador: imagens que chegam juntas custam um layout so": "const RELAYOUT_MIN_S: f32 = 0.15;" in browser and "c3123_images_arriving_together_cost_one_page_layout_not_one_each" in browser,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
