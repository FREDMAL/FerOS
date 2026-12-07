#!/usr/bin/env python3
"""C3.121 — contratos estaticos do plano de video (framebuffer linear + superficies YUV). Nao substitui medir no Surface Go."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
U = R 
yp = (U / "system/runtime/media/mp3core/src/yuvplane.rs").read_text()
mp3lib = (U / "system/runtime/media/mp3core/src/lib.rs").read_text()
pres = (U / "sdk/fer-core/src/present.rs").read_text()
disp = (U / "sdk/fer-core/src/display.rs").read_text()
gfx = (U / "sdk/fer-core/src/gfx.rs").read_text()
shell = (U / "sdk/fer-core/src/shell.rs").read_text()
vid = (U / "sdk/fer-core/src/shell/video.rs").read_text()
win = (U / "sdk/fer-core/src/shell/win.rs").read_text()
browser = (U / "sdk/fer-core/src/shell/browser.rs").read_text()
vids = (U / "sdk/fer-core/src/shell/vids.rs").read_text()
gvideo = (U / "apps/shell/src/video.rs").read_text()
gmain = (U / "apps/shell/src/main.rs").read_text()
ggpu = (U / "apps/shell/src/gpu.rs").read_text()
gpucore = (U / "system/drivers/display/gpucore/src/lib.rs").read_text()

overlay_fn = gpucore[gpucore.index("pub fn overlay_preflight"):gpucore.index("impl OverlayPreflight")]

checks = {
    "superficie YUV emprestada aceita I420 e NV12": "pub mod yuvplane;" in mp3lib and "I420 { u: &'a [u8], v: &'a [u8] }" in yp and "Nv12 { uv: &'a [u8] }" in yp,
    "YUV -> framebuffer numa passada (escala+BT.601+brilho+ordem de cor)": "pub fn blit_to_fb(" in yp and "convert_row(" in yp and "fmt.pixel(" in yp,
    "plano recusa quadro com planos incompletos": "if !src.valid()" in yp,
    "teste de equivalencia com o caminho RGB antigo": "one_pass_matches_rgb_buffer_then_copy" in yp,
    "apresentador por linhas pula o buraco do plano": "pub fn present_hole(" in pres and "pub fn last_was_full(&self)" in pres,
    "apresentador escalonado pula o buraco do plano": "pub fn present_scaled_hole(" in disp and "pub fn map_rect(" in disp,
    "buraco com cor-chave conferido depois de TUDO desenhado": "pub const PLANE_KEY: u32" in vid and "self.cv.all_eq(r, PLANE_KEY)" in vid
        and shell.index("self.video_plane_finish();") > shell.index("if self.cursor_visible { self.draw_cursor(u); }"),
    "coberto -> RGB e recuo antes de tentar o plano de novo": "self.video.rgb_until = self.time + 0.5;" in vid and "self.video.want_rgb.set(true);" in vid,
    "buraco so no canvas principal 1:1 (nao em copia escalada/miniatura)": "self.video.direct.set(true);" in win and "self.video.direct.set(false);" in win,
    "navegador e app Videos usam o mesmo desenho do quadro": "vs.draw_frame(cv, vl.area)" in browser and "vs.draw_frame(cv, if controls { pl.area } else { body })" in vids,
    "quadro no plano nao redesenha a interface inteira": ("if self.video.plane.is_none() { self.dirty = true; }" in vid or "if self.video.plane.is_none() && !self.video.hidden { self.dirty = true; }" in vid) and "pub fn video_plane_frame(" in vid,  # C3.190: e nem com o video fora da tela
    "canvas: preenchimento exato e verificacao": "pub fn fill_ix(" in gfx and "pub fn all_eq(" in gfx,
    "GUI guarda o ultimo YUV e escreve no plano": "last: Option<(f64, YuvFrame)>" in gvideo and ("yuvplane::blit_to_fb(&YuvView::i420(f)" in gvideo or "blit_par(&YuvView::i420(f)" in gvideo) and "pub fn provide_rgb(" in gvideo,  # C3.134: em faixas pelas threads
    "GUI: plano so sem rotacao": "shell.set_video_overlay(shell.rotation() % 4 == 0);" in gmain or "shell.set_video_overlay(shell.rotation() % 4 == 0 && " in gmain,  # C3.176: e sem janela do App Server por cima
    "GUI: RGB e novo render ANTES de apresentar quando coberto": "if shell.take_video_wants_rgb() && video.provide_rgb(&mut shell) { shell.render(); }" in gmain,
    "GUI: interface apresentada sem o retangulo do plano": "presenter.present_hole(cv, dst, pitch_px, fmt, rot, bright, sys::time_ms, plane_phys)" in gmain
        and "display::present_scaled_hole(" in gmain,
    "GUI: quadro novo vai direto do YUV, fora do render": "if let Some(r) = last_plane_phys.filter(|_| video.plane_pending() && !shell.screen_off())" in gmain,
    "plano de hardware: preflight somente leitura": "pub fn overlay_preflight" in gpucore and ".wr(" not in overlay_fn and "gpucore::overlay_preflight(&mut regs)" in ggpu,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
