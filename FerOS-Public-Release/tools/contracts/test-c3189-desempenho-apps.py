#!/usr/bin/env python3
"""C3.189 — contratos estaticos do desempenho com apps separados: os apps rodam abaixo da interface (5 visivel, 1
escondido), descansam escondidos, desenham no maximo a cada 16 ms, a interface copia um quadro por app por volta e o
Monitor separa o trabalho do laco do desenho. Nao substituem o aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
web, files, photos, vids = (rd(f"{a}/src/main.rs") for a in ("apps/browser", "apps/files", "apps/photos", "apps/media-player"))
sh, gui, mkf, build = rd("apps/shared/remote.rs"), rd("apps/shell/src/main.rs"), rd("Makefile"), rd("tools/build/build-userland.sh")
apps = (web, files, photos, vids)
checks = {
    "prioridade: 5 visivel, 1 escondido (interface fica com 15)": all("set_thread_priority(0, if visible { 5 } else { 1 })" in s for s in (web, files, sh)),
    "todo app baixa a prioridade ao comecar e ao mudar de visivel": all("prio(true);" in s and "prio(v); }" in s for s in apps),
    "Imagens: a thread de decodificar roda na prioridade 1": "spawn_with_stack(256 * 1024, || { let _ = fer_rt::kernel_kit::set_thread_priority(0, 1); run_job(); 0 })" in photos,
    # C3.190: o descanso de 50 ms virou pausa de verdade (espera mensagem no kernel)
    "escondido: laco descansa (C3.190: pausa esperando mensagem)": all("if !visible" in s and "sys::recv(&mut m) >= 0" in s for s in apps),
    "no maximo um quadro a cada 16 ms (salvo quadro forcado)": all("force || (app.needs_redraw() && sys::time_ms().saturating_sub(last_frame) >= FRAME_MS)" in s for s in apps),
    "Arquivos: miniaturas so com a janela visivel": "if visible && !app.busy() && now >= thumb_next" in files,
    "Navegador: scripts e timers a cada 200 ms escondido": "if visible || now.saturating_sub(last) >= 200 {" in web,
    "interface: avisos de quadro juntados (uma copia por app por volta)": "fn merge_frame(slot: &mut Option<PendingFrame>" in gui and gui.count("merge_frame(&mut app_frames[") == 3 and "if let Some(p) = app_frames[0].take() { web_frame(" in gui,
    "Monitor: Desenho mede so o desenho": "acc.update += lap!();\n            let t = sys::time_ms();" in gui,
    "versao C3.189 ou posterior": "version=0.24.0-C3.189" in build or "version=0.24.0-C3.19" in build or "version=0.25.0-C14" in build,
    "Makefile roda este contrato": "test-c3189-desempenho-apps.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
