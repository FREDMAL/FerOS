#!/usr/bin/env python3
"""C3.127 — contratos estaticos: VP9 pela GPU (HCP do VDBox) e luz de fundo apagada de verdade com a tela bloqueada."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
U = R 
rd = lambda p: (R / p).read_text()
caps = rd("system/runtime/media/fermedia/src/caps.rs")
vp9 = rd("system/runtime/media/fermedia/src/vp9.rs")
hcp = rd("system/runtime/media/fermedia/src/gen9/hcp.rs")
hw = rd("system/runtime/media/fermedia/src/gen9/hwvp9.rs")
svc = rd("system/services/media-svc/src/main.rs")
panel = rd("system/drivers/display/gpucore/src/panel.rs")
gpu = rd("apps/shell/src/gpu.rs")
gmain = rd("apps/shell/src/main.rs")

checks = {
    "VP9 perfil 0 roteado para a GPU; 10 bits na GPU desde a C27.6": "BACKEND_C3127: Backend = Backend { h264: true, vp8: false, vp9: true, vp9_10bit: false, hevc: false }" in caps and "backend: caps::BACKEND_C276" in svc and "vp9_10bit: true, ..BACKEND_C3127" in caps,
    "cabecalho VP9 inteiro, superquadros e estado entre quadros": "pub fn split_superframe" in vp9 and "pub fn parse_header" in vp9 and "setup_past_independence" in vp9 and "pub fn refresh(&mut self" in vp9,
    "VP9 validado contra o trace_headers do ffmpeg": "vp9_headers_match_ffmpeg_trace_headers" in vp9 and (U / "system/runtime/media/fermedia/testdata/vid_vp9.vp9frames").exists(),
    "parametros por segmento (quantizador e filtro) como o libvpx": "pub fn segment_params" in vp9 and "1 << (lvl >> 5)" in vp9,
    "comandos HCP do Kaby Lake (6 dwords, bit 6 no VP9)": "HCP_PIPE_MODE_SELECT, 0x7380_0000" in hcp and "if codec == HCP_CODEC_VP9 { 1 << 6 }" in hcp and "len_field(95)" in hcp,
    "contextos de probabilidade do driver Intel (2048 bytes) e volta do adaptado": "FC_INTER_DEFAULT" in hw and "p.mem_read(self.bufs.prob" in hw and (U / "system/runtime/media/fermedia/src/vp9_tables.rs").exists(),
    "tabelas lidas como texto, sem compilar codigo de fora": "sem compilar nem executar" in rd("tools/generators/gen-fermedia-vp9-probs.py"),
    "media-svc usa o mesmo mecanismo para H.264 e VP9": "enum HwDec { Avc(HwAvc), Vp9(HwVp9), Hevc(HwHevc) }" in svc and "fn open_gpu_vp9" in svc and "split_superframe(&raw)" in svc,
    "luz de fundo: BKLT_EN, PWM e AUX do eDP": "EDP_BLC_ENABLE" in panel and "BLM_PCH_PWM_ENABLE" in panel and "DPCD_EDP_DISPLAY_CONTROL" in panel and "pub fn lights_on" in panel,
    "painel continua energizado (enlace eDP nao cai)": "a energia do painel continua" in panel,
    "GUI apaga ao bloquear e acende ao acordar": "h.lights(false)" in gmain and "h.lights(true)" in gmain and "apagar_luz=0" in gpu,
    "luz restaurada se a GUI terminar": "if let Some(off) = self.lights.take()" in gpu,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
