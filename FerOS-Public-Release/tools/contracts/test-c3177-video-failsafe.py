#!/usr/bin/env python3
"""C3.177 — contratos estaticos: o no de saida de video nunca segura nem descarta o video indefinidamente, o "pular"
nao perde superficies e os dois lados gravam diagnostico. Nao substituem o teste no Surface Go."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
pres, svc, gvid = rd("system/services/media-svc/src/present.rs"), rd("system/services/media-svc/src/main.rs"), rd("apps/shell/src/video.rs")
mkf = (R / "Makefile").read_text()
checks = {
    "nenhum quadro espera mais que MAX_HOLD_US no no": "const MAX_HOLD_US: u64 = 400_000;" in pres and "r > now + MAX_HOLD_US + GUI_LEAD_US" in pres and "CLOCK_BAD.fetch_add" in pres,
    "descartes seguidos suspendem o descarte": "MAX_DROPS_IN_A_ROW" in pres and "looper.policy = LatePolicy::Present;" in pres and "RELAXED.fetch_add" in pres,
    "erro na porta nao derruba a thread de saida": "PORT_ERRORS.fetch_add" in pres and "Err(_) => break" not in pres,
    "pular devolve as superficies da fila (mesmo grupo)": "pub fn flush_pool(" in pres and "p.flush_pool(Some(t), false)" in svc,
    "abrir/fechar/trocar de motor ainda isolam o grupo antigo": "pub fn flush(&mut self, seek_to: Option<f64>) { self.flush_pool(seek_to, true) }" in pres,
    "media-svc grava /downloads/fermedia-diag.txt": '"/downloads/fermedia-diag.txt"' in svc and "fn write_diag(" in svc and "svc.write_diag(false);" in svc,
    "eventos: conferencia da GPU e troca para software": "RECUSADA na conferencia" in svc.replace("RECUSADO", "RECUSADA") and "passou para o decodificador por SOFTWARE" in svc,
    "GUI grava /downloads/video-diag.txt": '"/downloads/video-diag.txt"' in gvid and "r.diag_recv += 1" in gvid,
    "Makefile roda este contrato": "test-c3177-video-failsafe.py" in mkf,
}
ok = 0
for name, good in checks.items():
    print(("PASS " if good else "FAIL ") + name); ok += bool(good)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
