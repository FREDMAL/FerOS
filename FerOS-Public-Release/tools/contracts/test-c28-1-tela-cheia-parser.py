#!/usr/bin/env python3
"""C28.1 — contratos estaticos: tela cheia no Videos e parser do JavaScript mais rapido."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
S = R / "sdk/fer-core/src/shell"
J = R / "system/runtime/web-engine/jscore/src"
fs, vids, shell, win = (S / "vids/fs.rs").read_text(), (S / "vids.rs").read_text(), (R / "sdk/fer-core/src/shell.rs").read_text(), (S / "win.rs").read_text()
lx, ps, tests = (J / "lexer.rs").read_text(), (J / "parser.rs").read_text(), (J / "tests.rs").read_text()
checks = {
    "animacao no modelo pedido": "pub struct FullscreenAnim" in fs and "fn ease_out_cubic" in fs and "fn lerp" in fs and "2.4" in fs and "1.35" in fs,
    "retangulo e cantos interpolados": "pub fn video_rect(" in fs and "pub fn corner_radius(" in fs,
    "botao de tela cheia no player": "full_icon" in vids and "vids_fs_set(" in vids,
    "entra sozinha depois de 1 minuto": "pub const AUTO_FULL_SECS: f32 = 60.0;" in vids and "fs_auto_off" in vids and "fs_idle" in vids,
    "ligada ao quadro e ao desenho": "self.vids_fs_update(dt)" in shell and "self.draw_vids_fullscreen()" in shell and "self.vids.fs.moving()" in shell,
    "toque em tela cheia vai para o player": "self.vids.fs.on()" in win,
    "teste da tela cheia": "c28_tela_cheia_pelo_botao_e_sozinha_depois_de_um_minuto" in vids,
    "lexico sem lista nem String no meio": "fn punct(" in lx and "fn intern(" in lx and "pontuacao_igual_a_lista" in lx,
    "parser olha a frente sem reler": "fn peek(&mut self)" in ps and "ahead: Option<Token>" in ps,
    "varredura antes de tentar seta": "pub fn arrow_after_paren(" in lx and "arrow_after_paren(self.lx.pos)" in ps,
    "testes do parser novo": "c28_setas_com_pre_varredura" in tests and "c28_lexico_rapido_igual_ao_antigo" in tests,
    "documentado": "## C28.1" in (R / "docs/STATUS-C28.md").read_text() and "C28.1" in (R / "README.md").read_text(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
