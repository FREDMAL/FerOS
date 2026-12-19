#!/usr/bin/env python3
"""C3.181 — contratos estaticos: controle completo do player de video (arrastar a barra de progresso com previa,
pular 10 s pelos botoes e pelas setas, imagem atualizada com o video pausado). Nao substituem o aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
proto, mv, svc, gvid, svid, vids, shell = rd("system/runtime/media/fermedia/src/proto.rs"), rd("system/runtime/media/mp3core/src/video.rs"), rd("system/services/media-svc/src/main.rs"), rd("apps/shell/src/video.rs"), rd("sdk/fer-core/src/shell/video.rs"), rd("sdk/fer-core/src/shell/vids.rs"), rd("sdk/fer-core/src/shell.rs")
mkf = (R / "Makefile").read_text()
checks = {
    "K_SEEK leva o modo previa (compativel com o pedido antigo de 8 bytes)": "pub fn encode_seek(t: f64, preview: bool) -> [u8; 9]" in proto and "pub fn decode_seek(" in proto,
    "decodificador por software: previa comeca no quadro-chave": "pub fn seek_key(&mut self, secs: f32) -> f32" in mv,
    "motor: previa entrega a partir do quadro-chave (GPU e CPU)": "fn seek(&mut self, t: f64, preview: bool)" in svc and "st.seek_key(t as f32)" in svc and ("v.skip_before = s.pts;" in svc or "v.skip_before = smp.pts;" in svc),  # C3.199: seek GPU adiado
    "motor: o primeiro quadro depois do pulo nunca e descartado como atrasado": "f.pts != v.skip_before &&" in svc,
    "GUI: video parado mostra o quadro do instante parado": "shell.video_still()" in gvid and ("fn show_next(c: &mut Cur, shell: &mut Shell, usb: &mut Usb, t: f64, decode: bool, live: bool)" in gvid
        # C22.9: parado (live = false) o quadro sempre e escolhido (select = !live || pick.now)
        or ("fn show_next(c: &mut Cur, shell: &mut Shell, usb: &mut Usb, t: f64, decode: bool, live: bool, select: bool)" in gvid and "let select = !live || self.pick.now;" in gvid)),
    "GUI: quadros de antes do pulo sao devolvidos": "seek_guard" in gvid and "diag_stale" in gvid,
    "shell: arraste pausa, pede previas limitadas e pula ao soltar": all(x in svid for x in ("Preview(f32)", "fn video_scrub_begin(", "fn video_scrub_move(", "fn video_scrub_end(", "const SCRUB_EVERY: f32 = 0.12;")),
    "shell: pular 10 s": "pub const SKIP_SECS: f32 = 10.0;" in svid and "fn video_skip(" in svid,
    "app Videos: arrastar a barra, botoes -10/+10 e teclas": "self.video_scrub_begin(pl.frac_at(x, self.u))" in vids and "skip_icon(cv, fonts, pl.fwd, true, u)" in vids and "fn vids_key(" in vids and "self.vids_key(k)" in shell,
    "testes de host do arraste": "c3181_dragging_the_bar_pauses_previews_the_finger_and_jumps_on_release" in svid and "c3181_the_player_bar_drags_the_video_and_the_buttons_and_keys_skip" in vids,
    "Makefile roda este contrato": "test-c3181-video-scrub.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
