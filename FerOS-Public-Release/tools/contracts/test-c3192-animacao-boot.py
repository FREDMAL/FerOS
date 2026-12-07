#!/usr/bin/env python3
"""C3.192 — contratos estaticos da animacao de boot com tempo proprio: coreografia (orbita de uma volta, choque e fusao,
pulsos que alimentam a barra ate 100%), tocada inteira numa thread da interface enquanto ela carrega por tras, sem pulo,
e o kernel deixando na tela o 1o quadro dela. Nao substituem o aparelho."""
import re
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
anim, fx, gui = rd("sdk/fer-core/src/bootanim.rs"), rd("kernel/src/platform/bootfx.rs"), rd("apps/shell/src/main.rs")
mkf, build = rd("Makefile"), rd("tools/build/build-userland.sh")
f = lambda name: float(re.search(rf"pub const {name}: f32 = ([0-9.]+);", anim).group(1))
loop_at = (gui.index("    loop {\n        som::register") if "    loop {\n        som::register" in gui else gui.index("    loop {\n        // ---- C3.176: entregar/retomar a tela")) if "    loop {\n        som::register" in gui else gui.index("    loop {\n        // ---- C3.176: entregar/retomar a tela")  # C22: som::register saiu (o som e do audio-svc)
before_loop = gui[gui.index("fn main() -> u8 {"):loop_at]
checks = {
    "coreografia em ordem: orbita, mergulho, fusao, pulsos, fim":
        "pub enum Phase { Orbit, Dive, Fusion, Pulses, Waiting, Hold, Fade, Done }" in anim
        and "pub const T_HIT: f32 = T_ORBIT + T_DIVE;" in anim and "pub const T_PULSES: f32 = T_HIT + T_SETTLE;" in anim,
    "uma volta exata na orbita antes do choque": f("T_ORBIT") > 2.0 and "const OMEGA: f32 = 2.0 * PI / (T_ORBIT - RAMP / 2.0);" in anim,
    "os cometas se chocam no centro e somem": "(u * PI / 2.0).cos().max(0.0)" in anim and "if !(0.0..T_HIT).contains(&t) { return None; }" in anim,
    "4 batidas, cada gota leva 15% e o planeta se apaga em 100%":
        "pub const PULSES: usize = 4;" in anim and "const BAR_AT_HIT: f32 = 40.0;" in anim
        and "fn planet_base(k: usize) -> f32 { PLANET_R * (1.0 - k as f32 / PULSES as f32) }" in anim and "fn drop_at(k: usize, phi: f32)" in anim,
    "tempo da cena vem do relogio; quadro lento desacelera, nao pula": "const MAX_STEP: f32 = 1.0 / 15.0;" in anim and "secs.clamp(0.0, MAX_STEP)" in anim,
    "sem pular a animacao": "pub fn skip(" not in anim and "boot.skip()" not in gui,
    "espera a interface na ultima batida sem cortar a batida": "pub const T_WAIT: f32 = T_PULSES + (PULSES - 1) as f32 * PULSE;" in anim
        and "if self.ready && dt >= left {" in anim,
    "testes da animacao": all(t in anim for t in ("fn the_choreography_runs_in_order_and_ends_at_its_own_time()",
        "fn comets_do_exactly_one_lap_and_then_meet_in_the_middle()", "fn the_bar_is_fed_by_the_pulses_and_the_planet_runs_out_at_100()",
        "fn without_the_shell_ready_it_beats_at_85_and_then_finishes_the_last_beat_whole()")),
    "interface: animacao numa thread enquanto carrega por tras":
        "fn boot_anim_main(addr: u64, w: usize, h: usize, pitch_px: usize, fmt: Fmt) -> i64 {" in gui
        and "fer_rt::thread::spawn_with_stack(64 * 1024, move || boot_anim_main(fb_addr, aw, ah, apitch, fmt))" in gui,
    "interface: pronta -> espera a animacao acabar antes de tocar o framebuffer":
        before_loop.index("BOOT_READY.store(true, core::sync::atomic::Ordering::Release);\n    println!(\"[fer] boot: interface pronta")
        < before_loop.index("if let Some(t) = boot_thread { let _ = t.join(); }")
        < before_loop.index("let mut dst: &mut [u32] = unsafe")
        < before_loop.index("fb_write_bench(dst);")
        < before_loop.index("apply_mode(hw, i, &fb"),
    "interface: o dst so nasce depois do join (uma unica definicao antes do laco)": before_loop.count("let mut dst: &mut [u32]") == 1,
    "interface: toques durante a animacao sao descartados": "toques e teclas durante a animacao nao viram cliques" in gui,
    "kernel: desenha so o 1o quadro, na escala da interface, e nao apaga":
        "pub struct Poster {" in fx and "clamp(26_214, 196_608)" in fx and "paint(&fb, &Poster::new(fb.width, fb.height));" in fx
        and "buf.fill(0)" not in fx,
    "kernel: cabecas dos cometas = orbitas da interface no instante 0": "fn comet_heads_match_the_interface_orbits_at_time_zero()" in fx
        and "start: 0.0, dir: 1.0, rx: 80.0, ry: 45.0, tilt: -0.35, size: 4.0" in anim and "start: PI, dir: -1.0, rx: 90.0, ry: 38.0, tilt: 0.45, size: 3.8" in anim,
    "versao C3.192 ou depois": (any(f"version=0.24.0-C3.{v}" in build for v in range(192, 200)) or "version=0.25.0-C14" in build),  # C3.193 subiu a versao
    "Makefile roda este contrato": "test-c3192-animacao-boot.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
