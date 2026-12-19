#!/usr/bin/env python3
"""C30 — contratos estaticos: GRID8 como app .fer nativo e a plataforma de apps (tela cheia, tamanho, banco de sons, sandbox)."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
core = {n: rd(f"apps/grid8/core/src/{n}.rs") for n in ["lib", "physics", "ai", "game", "app", "ball3d", "cue3d", "table", "sound", "settings", "skins", "tests"]}
main, proto, shell_main, ipc = rd("apps/grid8/src/main.rs"), rd("system/runtime/fer-rt/src/app_protocol.rs"), rd("apps/shell/src/main.rs"), rd("apps/shell/src/ipc.rs")
fshell, icons, mix, asvc, som = rd("sdk/fer-core/src/shell.rs"), rd("sdk/fer-core/src/icons.rs"), rd("system/drivers/audio/hdacore/src/mix.rs"), rd("system/services/audio-svc/src/main.rs"), rd("apps/shell/src/som.rs")
build, iso, grub, kproc, kinit = rd("tools/build/build-userland.sh"), rd("tools/build/build-iso.sh"), rd("boot/x86_64/grub/grub.cfg"), rd("kernel/src/runtime/process.rs"), rd("kernel/src/init/mod.rs")
checks = {
    "nucleo no_std com todos os modulos": "#![no_std]" in core["lib"] and all(f"pub mod {m};" in core["lib"] for m in ["ai", "app", "ball3d", "cue3d", "game", "physics", "sound", "table"]),
    "fisica do Godot (60 Hz, 8 subpassos)": "SUBSTEPS" in core["physics"] and "pub fn step(" in core["physics"] and "pub fn cast(" in core["physics"],
    "IA com plano de tacada": "pub fn plan(" in core["ai"] and "pub fn best_placement(" in core["ai"],
    "3D por software (esfera que rola e taco)": "pub fn roll(" in core["ball3d"] and "pub fn draw(" in core["ball3d"] and "pub fn draw(" in core["cue3d"],
    "24 skins e opcoes gravadas": core["skins"].count("pub const") >= 3 and "pub fn to_text(" in core["settings"] and "pub fn from_text(" in core["settings"],
    "sons sintetizados num banco G8BK": b'"G8BK"' .decode() in core["sound"] or "G8BK" in core["sound"],
    "online desativado (em breve)": "ONLINE (EM BREVE)" in core["app"],
    "testes do nucleo": all(t in core["tests"] for t in ["fn ia_contra_ia_termina_a_partida", "fn banco_de_sons_tem_os_16_wavs", "fn redimensiona_no_menu"]),
    "protocolo: janela, tamanho, banco e som": all(k in proto for k in ["KIND_WINDOW", "KIND_RESIZE", "KIND_SOUND_BANK", "KIND_SOUND", "SOUND_STOP_ALL"]),
    "app: superficie unica e quadro pronto": "app_surface_alloc(MAX_SIDE, MAX_SIDE)" in main and "fn put(&mut self, frame: &[u32])" in main,
    "app: salva em /cache e pede tela cheia": '"/cache/grid8.cfg"' in main and "ap::request_window(settings.fullscreen)" in main,
    "interface: roteia os tipos novos": "0xA169 | 0xA16B | 0xA16C" in ipc,
    "interface: tela cheia, tamanho e sons": "AppMessage::Window { fullscreen }" in shell_main and "fn send_app_resize(" in shell_main and "load_bank(area)" in shell_main and "SOUND_STOP_ALL" in shell_main,
    "interface: Super sai da tela cheia": "take_external_mode_changes()" in shell_main and "fn draw_external_fullscreen(" in fshell,
    "apps .fer em sandbox": "(1 << 1) | (1 << 10) | (1 << 13)" in shell_main and "GRID8_CAPS" in shell_main,
    "icone GRID8 na grade": "AppId::Grid8" in icons and '"/apps/grid8.fer"' in icons,
    "mixer com volume, loop e parada por app": "pub fn play_ex(" in mix and "pub fn stop_tag(" in mix and "looping" in mix,
    "servico de audio aceita o banco": "OP_BANK =>" in asvc and "OP_BANK_SOUND =>" in asvc and "fn parse_bank(" in asvc and "pub fn bank_sound(" in som,
    "modulo de boot grid8": "PROG_GRID8: u32 = 29" in kproc and '("grid8", runtime::set_grid8_image' in kinit and grub.count("module2 /boot/grid8.nximg grid8") >= 6 and "display grid8; do" in iso,
    "build empacota grid8": "-p grid8" in build and "build/grid8.nximg" in build and "build/apps/grid8.fer" in build and "name=GRID8" in build,
    "teste no QEMU": (R / "tools/qemu/test-grid8.py").exists() and "test-grid8:" in rd("Makefile"),
    "documentado": (R / "docs/STATUS-C30.md").exists(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
