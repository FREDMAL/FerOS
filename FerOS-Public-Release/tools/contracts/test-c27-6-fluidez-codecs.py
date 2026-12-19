#!/usr/bin/env python3
"""C27.6 — contratos estaticos: acordadas, frequencia em uso, desenho, HEVC/H.264 10 bits/MKV e som dos filmes."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
smp, frq, ene, abi = rd("kernel/src/arch/x86_64/smp_hw.rs"), rd("kernel/src/runtime/cpufreq.rs"), rd("kernel/src/sched/energia.rs"), rd("sdk/fer-abi/src/energia.rs")
gui, gfx, qs = rd("apps/shell/src/main.rs"), rd("sdk/fer-core/src/gfx.rs"), rd("sdk/fer-core/src/shell/qs.rs")
mp3 = lambda p: rd("system/runtime/media/mp3core/src/" + p)
fm = lambda p: rd("system/runtime/media/fermedia/src/" + p)
msvc = rd("system/services/media-svc/src/main.rs")
video, filme, amo, mkv = mp3("video.rs"), mp3("filme.rs"), mp3("amostras.rs"), mp3("mkv.rs")
checks = {
    "cada processador tem a sua linha de cache para ser acordado": "#[repr(C, align(128))]\nstruct Aviso" in smp and "size_of::<Aviso>() == 128" in smp,
    "conferir o aviso nao escreve na linha": "k.load(Ordering::Acquire) && k.swap(false" in smp,
    "com a tela em uso o minimo do HWP e a frequencia garantida": "H_ACTIVE: u32 = 1 << 3" in abi and "lowest = lowest.max(guaranteed)" in frq and "active(h) && profile(h) != PROFILE_SAVER" in ene,
    "a interface avisa quando a tela esta em uso": "touch_down || shell.is_animating() { tela_em_uso_ate" in gui,
    "video escondido nao acorda a interface a cada 3 ms": "video_playing && !shell.video_hidden() { 3 }" in gui,
    "a espera do feixe nao conta como copia nem como trabalho": "acc.present.saturating_sub(acc.feixe)" in gui and "core::mem::take(&mut acc.feixe_volta)" in gui,
    "o painel que anda copia o fundo guardado": "self.cv.copy_darkened_from(f, 0.65" in qs,
    "gradiente e icones em SSE2, iguais ao pixel a pixel": "pub fn blend_pat(" in gfx and "pub fn over_row(" in gfx and "c276_linhas_de_gradiente_e_de_icone_iguais_ao_pixel_a_pixel" in gfx,
    "HEVC por software (reserva)": "Kind::Hevc => Codec::Hevc(" in video and "Codec::Hevc | Codec::Av1" in fm("caps.rs"),
    "H.264 de 10 bits, 4:2:2 e entrelacado pelo decodificador completo": "pub fn h264_alto(" in video and "Codec::H264Alto(d)" in video,
    "HEVC e VP9 de 10 bits na GPU": "hevc: true, vp9_10bit: true, ..BACKEND_C3127" in fm("caps.rs") and "backend: caps::BACKEND_C276" in msvc,
    "o programa HCP do HEVC manda as 20 matrizes e a ultima fatia": "fn qms(" in fm("gen9/hevc.rs") and "bit(prox.is_none(), 2)" in fm("gen9/hevc.rs"),
    "os caminhos novos da GPU sao conferidos com o software": "novo.filter(|n| !self.conferido[n.0])" in msvc and "self.backend.hevc = false" in msvc,
    "faltar memoria para um video nao desliga a GPU": 'why.contains("memória compartilhada")' in msvc,
    "P010 vira NV12 pelo byte alto": "pub fn detile_p010(" in fm("vpe.rs"),
    "filme grande em MKV abre pelo indice de saltos": "PEQUENO: u64 = 24 << 20" in amo and "pub(crate) fn cues(" in mkv,
    "header stripping do mkvmerge": "if algo == 3 && !cifra { t.strip = dados; }" in mkv,
    "AC-3, E-AC-3, AAC e MP3 nos filmes": '"A_AC3" | "A_EAC3" | "A_MPEG/L3"' in mp3("mka.rs") and "pub fn open_dolby(" in mp3("mp4.rs"),
    "som que falta vira silencio, sem correr na frente da imagem": "let mut com = vec![0i16; z as usize * 2];" in filme,
    "capa do video no quadro-chave": all("st.seek_key(meta.secs * 0.1)" in rd(p) for p in ("apps/shell/src/vidlib.rs", "apps/media-player/src/main.rs")),
    "licencas das copias": all((R / "third_party" / c / "NOTICE.md").exists() for c in ("filmcraft-hevc", "oxideav-h264", "oxideav-ac3")),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
