#!/usr/bin/env python3
"""C3.194 — contratos estaticos: os degradês escuros (barra cinza das janelas, painel que desce de cima) saem com
pontilhado ordenado em vez de um tom por linha, que formava listras finas cinza/azuladas; e a barra de volume e o
alarme nao dizem mais "sem driver de som". Nao substituem o aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
gfx, qs, clock = rd("sdk/fer-core/src/gfx.rs"), rd("sdk/fer-core/src/shell/qs.rs"), rd("sdk/fer-core/src/shell/clock.rs")
win, mkf, build = rd("sdk/fer-core/src/shell/win.rs"), rd("Makefile"), rd("tools/build/build-userland.sh")
checks = {
    "pontilhado: matriz de Bayer 4x4": "const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];" in gfx,
    "pontilhado: tom fracionario por linha e escolha por pixel": "fn grad_row(a: Color, b: Color, t: f32) -> [f32; 4]" in gfx
        and "pub fn grad_px(row: &[f32; 4], x: i32, y: i32) -> Color" in gfx,
    "rrect: degrade pixel a pixel (sem fill de uma cor por linha)": "let col_at = |x: i32| -> Color { match &grow { Some(g) => grad_px(g, x, y), None => solid } };" in gfx
        # C22.9: o pontilhado continua por pixel; as 4 cores da linha (o Bayer repete a cada 4) sao calculadas uma vez
        and "let pat = [grad_px(g, 0, y), grad_px(g, 1, y), grad_px(g, 2, y), grad_px(g, 3, y)];" in gfx
        and "pat[(ia as usize + k) & 3]" in gfx,
    "formas (circulos etc.) tambem pontilham": "(Some(g), _) => grad_px(g, x, y)" in gfx,
    "cor solida continua no caminho rapido": "span.fill(solid);" in gfx,
    "teste: sem degraus nem linhas tingidas": "fn c3194_dark_vertical_gradient_has_no_bands_or_tinted_rows()" in gfx,
    "barra das janelas e painel ainda usam o degrade": "Paint::VGrad(rgb(0x14, 0x14, 0x18), rgb(0x1c, 0x1c, 0x22))" in win
        and "Paint::VGrad(rgb(0x14, 0x14, 0x1a), rgb(0x0a, 0x0a, 0x0e))" in qs,
    "volume sem '(sem driver de som)'": 'format!("Volume {}%{}", ' in qs and "sem driver de som" not in qs,
    "alarme sem '(sem driver de som)'": "sem driver de som" not in clock,
    "versao C3.194 ou depois": (any(f"version=0.24.0-C3.{v}" in build for v in range(194, 200)) or "version=0.25.0-C14" in build),
    "Makefile roda este contrato": "test-c3194-degrade-sem-listras.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
