#!/usr/bin/env python3
"""C3.120 — contratos estaticos do boot rapido (nao substituem medir o boot no Surface Go)."""
import re
from pathlib import Path

R = Path(__file__).resolve().parents[2]
kmain = (R / "kernel/src/init/mod.rs").read_text()
bootfx = (R / "kernel/src/platform/bootfx.rs").read_text()
selftest = (R / "kernel/src/diag/selftest.rs").read_text()
mm = (R / "kernel/src/mem/kernel_space.rs").read_text()
inp = (R / "kernel/src/io/input.rs").read_text()
gui = (R / "apps/shell/src/main.rs").read_text()
gpu = (R / "apps/shell/src/gpu.rs").read_text()
shell = (R / "sdk/fer-core/src/shell.rs").read_text()

loop_at = (gui.index("    loop {\n        som::register") if "    loop {\n        som::register" in gui else gui.index("    loop {\n        // ---- C3.176: entregar/retomar a tela"))
before_first_frame = gui[gui.index("fn main() -> u8 {"):loop_at]
# C3.192: o kernel nao anima mais; desenha so o 1o quadro da animacao da interface, uma vez, e nao apaga no fim.

checks = {
    # kernel
    "bootfx: o kernel nunca segura o boot (progress nao desenha; um unico quadro na partida)":
        "pub fn progress(pct: u32)" in bootfx and "paint(&fb, &Poster::new(fb.width, fb.height));" in bootfx
        and "fn frame()" not in bootfx and "FADE_FRAMES" not in bootfx
        and not re.search(r"bootfx::progress\(\d+, \d+\)", kmain) and "progress(56 + (self.total * 40 / 70).min(40));" in selftest,
    "bootfx: SFENCE depois de pintar (framebuffer WC)": 'asm!("sfence"' in bootfx,
    "kernel mapeia o framebuffer alto como WC quando ha PAT": "paging::FB_WC.load" in mm and "{ 1 << 12 } else { paging::PWT | paging::PCD }" in mm,
    "PAT/FB_WC programados antes da paginacao do kernel":
        kmain.index("paging::FB_WC.store") < kmain.index("kernel_space::init_kernel_paging"),
    "8042 ausente (0xFF) nao gasta o laco de espera": "pub const fn controller_absent(status: u8) -> bool { status == 0xFF }" in inp
        and "if super::controller_absent(inb(STATUS)) { return false; }" in inp,
    # GUI: nada de espera fixa nem sonda de diagnostico antes do primeiro quadro
    "GPU: sem dormir 250 ms por padrao; um quadro com teto de 40 ms":
        "gpucore::wait_frame(&mut regs, 40," in gpu and 'ticking && has("medir_taxa=1")' in gpu and "vsync_ok: ticking" in gpu,
    "teste de escrita no framebuffer so na primeira partida ou por pedido":
        'load_text("/downloads/video-escrita.txt").is_none()' in gui and "medir_escrita=1" in gui,
    "papel de parede desenhado uma vez (Shell::with_wallpaper)":
        "pub fn with_wallpaper(w: usize, h: usize, wall: usize) -> Shell" in shell and "Shell::with_wallpaper(iw0, ih0, wp)" in gui
        and "shell.set_wallpaper(wp)" not in before_first_frame,
    "ACPI/Wi-Fi/audio fora do caminho do primeiro quadro":
        all(x not in before_first_frame for x in ("acpi::probe()", "ath::probe()", "audio::probe()", "ath::ce_dma_preflight()")),
    "relatorios do mapa de memoria fora do caminho do primeiro quadro":
        "boot_reports()" not in before_first_frame and "1 => boot_map = boot_reports()," in gui,
    "net-svc lancado depois do primeiro quadro": "Net::start(" not in before_first_frame and ("_ => net = Some(Net::start(&mut shell))," in gui or "_ => { let n = Net::start(&mut shell); if let Some(pid) = n.pid { net_sup.started(pid); } net = Some(n); }" in gui)
        # C3.132: a mesma chamada, agora medida no registro fino de travadas
        and ("if let Some(n) = net.as_mut() { n.poll(&mut shell, now); }" in gui or 'if let Some(n) = net.as_mut() { stall::timed!(stalls, "rede: mensagens", n.poll(&mut shell, now)); }' in gui
             # C22.6: o mesmo, levando o Wi-Fi guardado (ligar e reconectar sozinho)
             or 'if let Some(n) = net.as_mut() { stall::timed!(stalls, "rede: mensagens", n.poll(&mut shell, now, &mut wifi_auto)); }' in gui),
    "boot tardio tem saida mesmo sem quadro (teto de 2 s)": "(!first || sys::time_ms().saturating_sub(t_boot) > 2000)" in gui,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
