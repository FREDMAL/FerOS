#!/usr/bin/env python3
"""C3.178 — contratos estaticos do plano de video NV12 por hardware (overlay). Nao substituem o teste no Surface Go."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
ov, gpu, gmain, gvid = rd("system/drivers/display/gpucore/src/overlay.rs"), rd("apps/shell/src/gpu.rs"), rd("apps/shell/src/main.rs"), rd("apps/shell/src/video.rs")
svc, pres, proto, surf, gen9 = rd("system/services/media-svc/src/main.rs"), rd("system/services/media-svc/src/present.rs"), rd("system/runtime/media/fermedia/src/proto.rs"), rd("system/runtime/media/fermedia/src/surface.rs"), rd("system/runtime/media/fermedia/src/gen9/mod.rs")
mkf, docs = (R / "Makefile").read_text(), (R / "docs/legacy/ARCHITECTURE-OVERLAY-C3.178.md").read_text()
checks = {
    "plano puro: DDB dividida, watermarks, escalador NV12, volta exata (testado)": all(s in ov for s in ["pub fn plan<", "PLANE_NV12_BUF_CFG_2A", "PS_SCALER_MODE_NV12", "pub fn restore(", "plan_splits_ddb_without_overlap_keeps_valid_watermarks_and_restores_exactly"]),
    "um quadro novo = uma escrita (PLANE_SURF)": "pub fn flip(&self, surf: u32) -> [(usize, u32); 1]" in ov,
    "recusa o que o hardware nao faz (3x, UV fora de 4 KiB, escalador ocupado, plano 2 ocupado)": "refuses_what_the_hardware_cannot_do" in ov,
    "opt-in overlay=1 e marca de travada": 'has("overlay=1")' in gpu and "OVERLAY_MARK_FILE" in gpu and "OVERLAY_TRYING" in gpu,
    "liga em duas fases logo depois do vblank e confere underrun": "for &(r, v) in &plan.shrink" in gpu and "for &(r, v) in &plan.enable" in gpu and "gpucore::overlay::underrun(&mut self.regs)" in gpu,
    "underrun durante o video desliga": "self.ov_flips % 60 == 0" in gpu,
    # C16: native_apply/native_revert (cartão "Tela cheia 3:2") saíram; restam modo, modeset e volta ao firmware
    "desliga antes de mexer na varredura": gpu.count("self.overlay_hide(); // C3.177") >= 3 and "fn native_apply" not in gpu,
    "GUI usa o plano quando da, software quando nao": "fn try_overlay(" in gmain and "if !try_overlay(&mut video, gp.hw.as_mut(), r, bright, false)" in gmain and "video.blit_plane(dst, pitch_px, r, plane_format(&fb, bright), force);" in gmain,
    "plano desliga quando o video sai da tela": "if last_plane_phys.is_none() || !video.active()" in gmain,
    "quadro substituido so volta ao motor depois do vblank seguinte": "held: Option<RFrame>" in gvid and "r.held.replace(old)" in gvid,
    "quadro leva o endereco GGTT": "pub gtt: u32" in proto and "gtt: f.gtt" in gvid and "OUT_GTT" in pres,
    "superficie no formato de varredura e na GGTT alinhada a 256 KiB": "pub fn nv12_scanout(" in surf and "pub fn align_to(" in gen9 and "g.win.align_to(64);" in svc,
    "superficie descarregada do cache antes do plano ler": "if !v.out_gtt.is_empty() { clflush(" in svc,
    "Makefile roda este contrato": "test-c3178-hw-overlay.py" in mkf,
    "documentacao honesta (nao validado no aparelho)": "Não validado no Surface Go" in docs,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
