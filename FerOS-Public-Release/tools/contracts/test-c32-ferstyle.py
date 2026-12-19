#!/usr/bin/env python3
"""C32 — contratos estaticos: estilo FerStyle selecionavel (paleta, fonte, cantos, icones, controles), Fer padrao."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
C = R / "sdk/fer-core"
rd = lambda p: (C / p).read_text()
theme, gfx, settings, kit, icons, prefs, wp, remote = rd("src/theme.rs"), rd("src/gfx.rs"), rd("src/shell/settings.rs"), rd("src/shell/stylekit.rs"), rd("src/icons.rs"), rd("src/prefs.rs"), rd("src/webproto.rs"), rd("src/shell/webremote.rs")
shell, win, web = rd("src/shell.rs"), rd("src/shell/win.rs"), rd("src/shell/browser/webview.rs")
main = (R / "apps/shell/src/main.rs").read_text()
apps = {a: (R / f"apps/{a}/src/main.rs").read_text() for a in ["files", "photos", "media-player", "browser"]}
checks = {
    "dois estilos, Fer e o padrao": "pub const FER: u8 = 0;" in theme and "pub const FERSTYLE: u8 = 1;" in theme and "AtomicU8::new(FER)" in theme,
    "paleta do especime": all(h in theme for h in ["0x00, 0x7a, 0xff", "0xff, 0x3b, 0x30", "0xff, 0x2d, 0x55", "0x9c, 0x27, 0xb0", "0xff, 0xcc, 0x00", "0x4a, 0x4a, 0x4a", "0x8a, 0x8a, 0x8a", "0xcf, 0xcf, 0xcf"]),
    "mapa de cores e cantos": "pub fn map(c: Color) -> Color" in theme and "pub fn radius(" in theme,
    "Canvas passa cor e raio pelo estilo (e raw fica de fora)": "pub raw: bool" in gfx and "pub fn tc(&self, c: Color)" in gfx and gfx.count("self.tr(rad") >= 5,
    "fonte FerStyle Sans embutida nos 4 pesos": all(f'FerStyleSans-{w}.ttf' in gfx and (C / f"assets/FerStyleSans-{w}.ttf").exists() for w in ["Light", "Regular", "Medium", "Bold"]) and "fn file(&self, w: Weight)" in gfx,
    "licenca da fonte": (C / "assets/LICENSE-FerStyleSans-UFL.txt").exists() and "FerStyle Sans" in rd("assets/README.md") and (R / "tools/generators/make-ferstyle-font.py").exists(),
    "pagina Estilo nas Configuracoes": '"Estilo"' in settings and "pub(super) const STYLE_PAGE: usize = 4;" in settings and "fn draw_style_tile(" in settings and "Hit::Style(k)" in settings,
    "teclado escolhe o estilo": "Key::Left | Key::Right if self.settings.page == STYLE_PAGE" in settings,
    "controles proprios do FerStyle": all(f in kit for f in ["fn ferstyle_toggle(", "fn style_slider(", "fn glow_knob(", "fn round_button(", "fn rainbow_line("]),
    "icones em ladrilhos com gradiente e borda": "pub fn ferstyle_colors(id: AppId)" in icons and "theme::rainbow" in icons,
    "janela com botoes redondos e arco-iris": "super::round_button(" in win and "super::rainbow_line(" in win,
    "pagina da web fica fora do estilo": "cv.raw = true;" in web and "fonts.raw = true;" in web,
    "preferencias guardam o estilo": "pub estilo: u8" in prefs and "estilo={}" in prefs and 'Some(("estilo", x))' in prefs,
    "laco principal aplica no boot": "shell.set_style(p.estilo)" in main and "take_style_change()" in main,
    "apps de processo proprio recebem o estilo": "pub const EV_STYLE: u8 = 7;" in wp and "EV_STYLE" in remote and all("EV_STYLE" in s and "set_style(arg as u8)" in s for s in apps.values()),
    "Shell::set_style limpa os icones guardados": "pub fn set_style(&mut self, s: u8)" in shell and "self.sprites.clear();" in shell,
    "testes": "fn c32_mapa_de_cores" in theme and "fn c32_pagina_estilo_troca_pelo_toque_e_pelo_teclado" in settings and (C / "tests/ferstyle.rs").exists() and "14e_settings_estilo" in rd("tests/golden.txt"),
    "QEMU": (R / "tools/qemu/test-ferstyle.py").exists(),
    "documentado": (R / "docs/STATUS-C32.md").exists() and "C32 estilo FerStyle" in (R / "README.md").read_text(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
