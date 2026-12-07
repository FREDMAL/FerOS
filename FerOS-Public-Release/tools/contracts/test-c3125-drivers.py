#!/usr/bin/env python3
"""C3.125 — contratos estaticos: botao de volume, desligar/reiniciar por ACPI e relogio de audio guiando a reproducao."""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
U = R 
K = R / "kernel/src"
power = (K / "platform/power.rs").read_text()
kern = (K / "runtime/mod.rs").read_text()
sysc = (K / "syscall/mod.rs").read_text()
kmain = (K / "init/mod.rs").read_text()
eng = (U / "system/drivers/bus/amlcore/src/engine.rs").read_text()
botoes = (U / "system/services/acpi-svc/src/botoes.rs").read_text()  # C21: no acpi-svc
gmain = (U / "apps/shell/src/main.rs").read_text()
som = (U / "apps/shell/src/som.rs").read_text() + (U / "system/services/audio-svc/src/main.rs").read_text()  # C22
nsys = (U / "system/runtime/fer-rt/src/sys.rs").read_text()
hda = (U / "system/drivers/audio/hdacore/src/driver.rs").read_text()
music = (U / "sdk/fer-core/src/shell/music.rs").read_text()
svideo = (U / "sdk/fer-core/src/shell/video.rs").read_text()

checks = {
    "modulo de energia ligado no kernel": "pub mod power;" in (Path(__file__).resolve().parents[2] / "kernel/src/platform/mod.rs").read_text() and "pub fn parse_fadt_power(" in power and "pub fn find_s5(" in power,
    "FADT lida: PM1a/PM1b, SMI_CMD, RESET_REG, SLEEP_CONTROL": "crate::platform::power::parse_fadt_power(&b[..got])" in kern and "FLAG_HW_REDUCED" in power and "sleep_ctrl" in power,
    "\\_S5_ do DSDT como reserva": "crate::platform::power::S5_DSDT.store(" in kern,
    "desligar escreve SLP_TYP|SLP_EN (ou SLEEP_CONTROL)": "pub fn acpi_power_off() -> !" in kern and "pm1_sleep_value" in kern and "sleep_ctrl_value" in kern,
    "reiniciar por RESET_REG e 0xCF9 antes do 8042": "pub fn acpi_reboot() -> !" in kern and "arch::outb(0xCF9, 0x06);" in kern and "arch::outb(0xCF9, 0x0E);" in kern,
    "syscall usa os caminhos ACPI": "if op == 1 { acpi_power_off() } else { acpi_reboot() }" in kern and "crate::platform::power::S5_HINT.store(" in sysc,
    "GUI avalia \\_S5_ e roda \\_PTS(5) antes de desligar": "pub fn prepare_s5(&mut self) -> Option<(u8, u8)>" in eng and ("botoes.prepare_s5()" in gmain or "acpi.prepare_s5()" in gmain) and "pub fn power_s5(" in nsys,
    # C3.135.1: o modo ACPI nao e mais desfeito sem pinos de volume (isso matava o botao de energia); so o diagnostico fica
    "volume: diagnostico dos pinos do GPIO, sem desfazer o modo ACPI": "pub fn volume_pins_ok(&self) -> bool" in eng and "e.volume_pins_ok()" in botoes and "e.set_acpi_mode(false)" not in botoes,
    "diagnostico de por onde o volume chega": "volume chega por: {}" in botoes and "janela GPIO dos botoes" in kern,
    "relogio de audio do HDA (posicao - fila no anel)": "pub fn queued_secs(&self) -> f32" in hda and "pub fn audio_clock(&self) -> Option<f32>" in som,
    "musica e video seguem o relogio de audio": "shell.music_audio_clock(t)" in gmain and "pub fn music_audio_clock(&mut self, t: f32)" in music and "return Some(self.music_pos());" in svideo,
    "testes novos": "c3125_track_clock_follows_the_audio_that_really_played_but_not_a_pending_seek" in music
        and "c3125_audio_clock_is_the_mixer_position_minus_what_is_still_queued_in_the_ring" in (U / "system/drivers/audio/hdacore/src/driver_tests.rs").read_text(),
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
