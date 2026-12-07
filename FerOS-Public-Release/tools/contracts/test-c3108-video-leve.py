#!/usr/bin/env python3
"""C3.108: contratos do vídeo mais leve (sem QEMU).

1. Quadros H.264 que ninguém usa de referência e que o relógio já passou não são decodificados (`set_late`).
2. Mais de 1 s atrás: salta para o quadro-chave (`catch_up`).
3. Cores (YUV -> RGB) com SSE2, sem cópia nem alocação de 7 MB por quadro (o shell devolve os pixels do anterior).
4. O vídeo é medido à parte (linha "Vídeo" no Monitor) e não deixa o sistema "pesado" para abrir apps.
"""
import os, sys
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
def rd(p): return open(os.path.join(ROOT, p), encoding="utf-8").read()
mv, gv = rd("system/runtime/media/mp3core/src/video.rs"), rd("apps/shell/src/video.rs")
sv, gfx, perf, win, main = rd("sdk/fer-core/src/shell/video.rs"), rd("sdk/fer-core/src/gfx.rs"), rd("sdk/fer-core/src/shell/perf.rs"), rd("sdk/fer-core/src/shell/win.rs"), rd("apps/shell/src/main.rs")
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg)
    if not ok: fails.append(msg)

check("pub fn set_late(&mut self, secs: f64)" in mv and "fn disposable(&mut self" in mv and "self.disposable(s, i) { self.skipped += 1; continue; }" in mv,
      "decodificador pula quadros descartáveis atrasados")
check("1 => { if ref_idc != 0 { return false; } slice = true; }" in mv and "5 => return false," in mv and "if smp.key" in mv,
      "descartável = só fatias com nal_ref_idc 0 (nunca IDR nem quadro-chave)")
check("pub fn catch_up(&mut self, secs: f64) -> bool" in mv and "self.skip_before = self.samples[k].pts;" in mv, "salto ao quadro-chave quando muito atrasado")
check("_mm_madd_epi16" in mv and "_mm_packus_epi16" in mv and "fn to_rgb_matches_the_formula" in mv, "cores com SSE2, iguais à fórmula (teste)")
check("pub struct RgbWorkspace" in mv and "to_rgb_with_workspace" in mv and "work.ry.resize(dw, 0)" in mv,
      "conversão reutiliza índices e linhas entre quadros, sem alocações temporárias por quadro")
check("rgb: mv::RgbWorkspace" in gv and "mv::to_rgb_with_workspace(&f, w, h, &mut px, &mut c.rgb)" in gv,
      "player mantém a área de trabalho RGB durante toda a reprodução")
check("c.st.set_late(t);" in gv and "c.st.catch_up(t)" in gv and "shell.video_buffer()" in gv and ".clone()" not in gv.split("fn show_next")[1],
      "player da GUI: atraso, salto e sem cópia do quadro")
check("pub fn from_px(" in gfx and "Canvas::from_px(w, h, px)" in sv and "pub fn video_buffer(&mut self)" in sv, "shell guarda o quadro sem alocar e devolve o anterior")
check("pub video_ms: f32" in perf and "\"Vídeo (decodificar + cores)\"" in perf, "Monitor mostra o vídeo numa linha própria")
check(win.count("p.cycle_ms - p.sleep_ms - p.video_ms") == 2, "vídeo tocando não deixa o sistema \"pesado\"")
check("acc.video += tsc().wrapping_sub(tv)" in main and "acc.update.saturating_sub(acc.video)" in main, "laço principal mede o vídeo à parte")
print("FALHAS:" if fails else "C3.108 vídeo leve: tudo ok", *fails, sep="\n  ")
sys.exit(1 if fails else 0)
