#!/usr/bin/env python3
"""C3.126 — contratos estaticos do FerMedia Engine: decodificador fora da GUI, GPU Intel (VDBox/MFX) com volta para o
software, superficies compartilhadas e o mesmo mecanismo para player/navegador/apps."""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
U = R 
K = R / "kernel/src"
rd = lambda p: (R / p).read_text()
fm = U / "system/runtime/media/fermedia/src"
caps = (fm / "caps.rs").read_text()
cmd = (fm / "gen9/cmd.rs").read_text()
g9 = (fm / "gen9/mod.rs").read_text()
h264 = (fm / "h264.rs").read_text()
svc = (U / "system/services/media-svc/src/main.rs").read_text()
gvid = (U / "apps/shell/src/video.rs").read_text()
shm = (K / "ipc/shm.rs").read_text()
kern = (K / "runtime/mod.rs").read_text()

checks = {
    "crate fermedia e servico media-svc no workspace": all(m in rd("Cargo.toml") for m in ('"system/runtime/media/fermedia"', '"system/services/media-svc"')),
    "tabela de rotas: H.264 GPU, VP8/VP9 GPU quando programado, HEVC GPU com reserva em software (C27.6), AV1 CPU": "BACKEND_C3126: Backend = Backend { h264: true, vp8: false, vp9: false, vp9_10bit: false, hevc: false }" in caps
        and "a HD 615 não tem decodificação dedicada de AV1" in caps and "Codec::Hevc | Codec::Av1" in caps and "(0x591E, \"HD Graphics 615\")" in caps,
    "VP9 so com perfil compativel (0 8-bit, 2 10-bit)": "(0, 8) if c.vp9_8bit" in caps and "(2, 10) if c.vp9_10bit" in caps,
    "comandos MFX com os opcodes da Intel": "MFX_PIPE_MODE_SELECT, 0x7000_0000" in cmd and "MFD_AVC_BSD_OBJECT, 0x7128_0000" in cmd,
    "anel legado do VCS com autoteste e cerca na pagina de status": "pub fn start<P: Platform + ?Sized>(p: &mut P, ring_gpu: u64" in g9 and "5. autoteste" in g9 and "HWS_SEQNO_INDEX" in cmd,
    "janela propria da GGTT conferida e devolvida": "pub fn claim<P: Platform + ?Sized>" in g9 and "Err(HwError::GgttBusy)" in g9 and "pub fn release<P: Platform + ?Sized>" in g9,
    "travamento: reinicia so a midia": "pub fn reset_media" in g9 and "GEN6_GRDOM_MEDIA" in g9,
    "H.264: posicao do 1o macrobloco, POC, DPB, MMCO e listas": "pub data_bit_offset: u32" in h264 and "fn modify_list" in h264 and "fn sliding_window" in h264 and "5 => {" in h264,
    "H.264 validado contra o trace_headers do ffmpeg": "slice_headers_match_ffmpeg_trace_headers_bit_for_bit" in h264 and (U / "system/runtime/media/fermedia/testdata/main.slices").exists(),
    "memoria compartilhada no kernel, liberada com o ultimo dono": "pub fn release_pid<M: PhysMem>" in shm and "SHM.get() }.release_pid" in kern and "pub const SYS_SHM_ALLOC: u64 = 51;" in rd("kernel/src/syscall/mod.rs"),
    "media-svc no catalogo e no GRUB (opcional)": "PROG_MEDIA => unsafe { *MEDIA_IMAGE.get() }" in kern and "module2 /boot/media.nximg media" in rd("boot/x86_64/grub/grub.cfg") and "build/media.nximg" in rd("tools/build/build-userland.sh"),
    "servico sobe sob demanda (primeiro video), nao no boot": "fn ensure(&mut self) -> bool" in gvid and "sys::spawn(PROG_MEDIA, MEDIA_CAPS, 1)" in gvid,
    "GUI so apresenta superficies compartilhadas (sem decodificar)": "fn service_remote" in gvid and "shm_view(&o.desc, f.va)" in gvid and ("yuvplane::blit_to_fb(&v, dst" in gvid or "blit_par(&v, dst" in gvid),  # C3.134: em faixas pelas threads
    "GUI ainda decodifica se o motor nao existir ou recusar": "tentando na GUI" in gvid,
    "autoverificacao do 1o quadro da GPU contra o software": "fn verify_first_frame" in svc and "software daqui em diante" in svc,
    "falha da GPU no meio do video volta para o software do ponto atual": "fn fall_to_cpu" in svc and "st.seek(v.clock as f32)" in svc,
    "chave para desligar a GPU": "gpu=0" in svc,
    "HEVC reconhecido no MP4/Matroska": "hvc1" in rd("system/runtime/media/mp3core/src/mp4.rs") and "V_MPEGH/ISO/HEVC" in rd("system/runtime/media/mp3core/src/video.rs"),
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
