#!/usr/bin/env python3
"""C3.180 — contratos estaticos: janela da GGTT aceita o lixo do firmware (a GPU volta a decodificar), leitura do
pendrive em fatias, salto do decodificador por software e travadas com o nome da tela. Nao substituem o aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
gen9, avc, gvid, svc, gmain = rd("system/runtime/media/fermedia/src/gen9/mod.rs"), rd("system/runtime/media/fermedia/src/gen9/hwavc.rs"), rd("apps/shell/src/video.rs"), rd("system/services/media-svc/src/main.rs"), rd("apps/shell/src/main.rs")
mkf = (R / "Makefile").read_text()
checks = {
    "janela da GGTT: lixo do firmware nao e 'em uso'; mapeamento real (contiguo) e": "pub const BUSY_RUN: usize = 16;" in gen9 and "run >= BUSY_RUN" in gen9 and "if rd64(p, i) != saved { return Err(HwError::GgttBusy); }" not in gen9,
    "teste: lixo aleatorio aceito, buffer contiguo recusado": "lixo aleatorio na GGTT: a janela e nossa" in avc,
    "GUI le o bloco pedido pelo motor em fatias": "const READ_SLICE: usize = 256 * 1024;" in gvid and "fn serve_read(" in gvid and ("r.serve_read(eng, usb);" in gvid or "r.serve_read(eng, usb, io_deadline);" in gvid),
    "fechar no meio de uma leitura responde ao motor": "fn abort_read(" in gvid and "r.abort_read(&self.engine)" in gvid,
    "software atras do som salta ao quadro-chave": "st.catch_up(c)" in svc and "v.cpu_last_pts" in svc,
    "travadas do desenho dizem a tela": 'alloc::format!("shell.render ({:?})", a)' in gmain,
    "Makefile roda este contrato": "test-c3180-gpu-window-usb-slices.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
