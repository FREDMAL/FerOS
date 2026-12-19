#!/usr/bin/env python3
"""C3.179 — contratos estaticos da sincronia audio/video (o audio e o relogio mestre). Nao substituem o aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
sync, svc, shv, gvid = rd("system/runtime/media/fermedia/src/sync.rs"), rd("system/services/media-svc/src/main.rs"), rd("sdk/fer-core/src/shell/video.rs"), rd("apps/shell/src/video.rs")
mkf = (R / "Makefile").read_text()
checks = {
    "politica pura: pular sem referencia, saltar ao quadro-chave, testada": all(s in sync for s in ["pub fn decide(", "pub fn h264_nonref(", "pub fn next_key_after(", "behind_the_audio_skips_before_decoding_and_jumps_to_the_next_keyframe"]),
    "relogio do audio extrapolado entre os K_CLOCK": "fermedia::sync::extrapolate(v.clock, v.clock_at_us, now_us, true, 300_000)" in svc and "v.clock_moving" in svc,
    "salto ao quadro-chave antes de decodificar (GPU)": "if let (fermedia::sync::Action::JumpTo(_), Some((_, alvo_s))) = (fermedia::sync::decide(" in svc and "g.last_jump_us = now_us;" in svc,
    "quadro sem referencia nao vai para a GPU quando atrasado": "fermedia::sync::h264_nonref(&nals)" in svc and "v.sync_skipped += 1;" in svc,
    "descarte pos-decodificacao e o software seguem o relogio extrapolado": "av.map_or(v.clock - 0.25, |c| c - 0.15)" in svc and "st.set_late(av.unwrap_or(v.clock));" in svc,
    "mais superficies de saida (16, C27.5)": "const OUT_SURFACES: usize = 16;" in svc,
    "fim do som nao encerra a imagem antes do fim": "pub audio_done: bool" in shv and "self.video.audio_done = true;" in shv and "termina na duracao do video" in shv,
    "diagnostico mostra a sincronia dos dois lados": "sincronia com o som:" in svc and "imagem em relacao ao som:" in gvid,
    "Makefile roda este contrato": "test-c3179-av-sync.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
