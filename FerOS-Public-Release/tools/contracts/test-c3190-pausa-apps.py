#!/usr/bin/env python3
"""C3.190 — contratos estaticos da pausa: app escondido fica parado esperando mensagem (sem processador), sem pulso
nem "nao esta respondendo", e acorda na hora com `Visible(true)`; video fora da tela nao pede, nao converte e nao
redesenha (o motor para de decodificar por falta de superficie livre; o som continua). Nao substituem o aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
web, files, photos, vids = (rd(f"{a}/src/main.rs") for a in ("apps/browser", "apps/files", "apps/photos", "apps/media-player"))
wr, vid, gui = rd("sdk/fer-core/src/shell/webremote.rs"), rd("sdk/fer-core/src/shell/video.rs"), rd("apps/shell/src/main.rs")
mkf, build = rd("Makefile"), rd("tools/build/build-userland.sh")
apps = (web, files, photos, vids)
checks = {
    "apps escondidos e sem trabalho esperam mensagem no kernel (sem acordar a cada 50 ms)": all("let mut m = [0u8; 72];\n            if sys::recv(&mut m) >= 0 {" in s for s in apps) and not any("HIDDEN_SLEEP_MS" in s for s in apps),
    "Arquivos so pausa sem pedido em andamento": "if !visible && !app.shell.fs_busy() && !rpc.inflight.is_some() && rpc.queue.is_empty() && rpc.stash.is_empty() {" in files,
    "Imagens so pausa sem decodificar nem pedido": "if !visible && !worker.busy() && !rpc.busy() && rpc.stash.is_empty() {" in photos,
    "Videos so pausa sem pedido": "if !visible && !rpc.busy() && rpc.stash.is_empty() {" in vids,
    "Navegador: a mensagem que acorda e tratada na volta seguinte; carregamento continua": "held.take().map(|m| { buf = m; }).is_some()" in web and "if !visible && !app.busy() && net.outbox.is_empty() {" in web,
    "interface: sem pulso para app escondido, prazo recomeca ao voltar": "if fg && now - self.ping_at >= PING_EVERY {" in wr and "if fg { self.pong_at = now; self.ping_at = now - PING_EVERY; }" in wr and "RemoteState::Running => fg && now - self.pong_at > PONG_LATE," in wr,
    "teste: escondido 30 s sem pulso e acorda na hora": "fn c3190_hidden_app_is_paused_without_pings_and_wakes_at_once()" in wr,
    "video fora da tela: escondido quando nenhum desenho o mostra": "self.video.hidden = self.video.path.is_some() && !self.video.drawn.get();" in vid and "self.drawn.set(true);" in vid and "if self.video.hidden { return None; }" in vid,
    "video escondido nao redesenha a interface a cada volta": "if self.video.plane.is_none() && !self.video.hidden { self.dirty = true; }" in vid and "fn c3190_video_not_drawn_is_hidden_and_stops_redrawing()" in vid,
    "registro: video pausado / na tela de novo": "video C3.190: {}" in gui,
    "versao C3.190 ou depois": (any(f"version=0.24.0-C3.{v}" in build for v in range(190, 200)) or "version=0.25.0-C14" in build),  # C3.191 subiu a versao
    "Makefile roda este contrato": "test-c3190-pausa-apps.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
