#!/usr/bin/env python3
"""C3.176 — contratos estaticos: App Server dono da tela (GUI como camada de baixo, video como overlay), uma thread
por janela, e as correcoes/otimizacoes do video 1080p. Nao substituem o teste no Surface Go."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
U = R 
rd = lambda p: (U / p).read_text()
srv, desk, gui = rd("system/services/display-svc/src/main.rs"), rd("apps/shell/src/desk.rs"), rd("apps/shell/src/main.rs")
smap, comp, decor, proto, client = rd("sdk/fer-window/src/screenmap.rs"), rd("sdk/fer-window/src/compose.rs"), rd("sdk/fer-window/src/decor.rs"), rd("sdk/fer-window/src/proto.rs"), rd("sdk/fer-window/src/client.rs")
pres, svc, prio, somrt, kkit, thr = rd("system/services/media-svc/src/present.rs"), rd("system/services/media-svc/src/main.rs"), rd("sdk/fer-mediagraph/src/priority.rs"), rd("apps/shell/src/som_rt.rs"), rd("system/runtime/fer-rt/src/kernel_kit.rs"), rd("system/runtime/fer-rt/src/thread.rs")
vpe, plane, conv, gpu, fproto, gvid, presenter = rd("system/runtime/media/fermedia/src/vpe.rs"), rd("system/runtime/media/mp3core/src/yuvplane.rs"), rd("system/runtime/media/mp3core/src/video.rs"), rd("apps/shell/src/gpu.rs"), rd("system/runtime/media/fermedia/src/proto.rs"), rd("apps/shell/src/video.rs"), rd("sdk/fer-core/src/present.rs")
mkf, docs = (R / "Makefile").read_text(), (R / "docs/legacy/ARCHITECTURE-APPSERVER-VIDEO-C3.176.md").read_text()

checks = {
    # dono da tela
    "GUI entrega a tela: camada numa area clonavel + geometria da abertura": "ToServer::DesktopAttach" in desk and "B_CLONEABLE_AREA" in desk and "fb_off" in desk,
    "GUI apresenta na camada e avisa as linhas mudadas": "presenter.present_hole(cv, layer," in gui and "presenter.last_rows()" in gui and "d.damage(a, z)" in gui and "pub fn last_rows" in presenter,
    "buraco do video anunciado antes do dano (overlay)": gui.index("d.set_overlay(plane_phys);") < gui.index("match (presenter.last_rect(), presenter.last_rows())"),
    "video coberto por janela vai pela camada": "!desk.as_ref().is_some_and(|d| d.overlay_covered())" in gui and "F_OVERLAY_COVERED" in smap,
    "mapa da tela por seqlock (sem syscall na GUI)": "pub fn publish(" in smap and "pub fn read(" in smap and "s0 & 1 == 1" in smap,
    "entrada: toque em janela vai ao servidor, arrasto preso ate soltar": "pub struct Router" in smap and "d.route_pointer(x, y, p.down as u8)" in gui and "d.route_key(code, pressed)" in gui,
    "GUI retoma a tela se o servidor some ou a tela muda": "!fits || d.geom != geom || !d.alive(now_d)" in gui and "shell.request_redraw();" in gui,
    "so o App Server recebe CAP_FB": 'app.path.ends_with("/app-server.fer")' in gui and "fer_rt::abi::CAP_FB as u32" in gui and "1 << 2" not in gui,
    "dono=gui mantem o modo janela": '"dono=gui"' in gui,
    "servidor compoe a tela: camada da GUI menos o buraco, janelas por cima": "cv.blit_raw(src, lw, lh, ls, 0, 0, *q)" in srv and "g.subtract(ov)" in srv,
    "servidor escreve no formato da tela (ordem de cor e brilho)": "pub struct PixFmt" in decor and "fmt: PixFmt" in srv,
    "sem CAP_FB ou sem a GUI: volta a ser janela (C3.175)": "self.publish_surface()" in srv and "a GUI nao entregou a tela" in srv,
    # uma thread por janela
    "thread por janela com porta propria (ServerWindow)": "fn window_thread(" in srv and "spawn_window_thread" in srv and "MAX_WINDOW_THREADS" in srv,
    "plano por regioes disjuntas, pintura em paralelo": "pub fn plan(" in comp and "pub fn draw_window(" in comp and "AS_SW_DRAW" in srv and "plan_parts_are_disjoint_and_cover_the_damage_exactly_once" in comp,
    "principal nao segura o mundo enquanto as threads pintam": srv.index("drop(wd);\n        // SEGURANCA: `px`") > 0,
    "cliente manda os pedidos a porta da janela": "window_port" in client and "WindowCreated { win, port }" in client,
    # video
    "decodificador abaixo da interface (10) e GUI/auxiliares em 15": "Purpose::VideoDecode => B_NORMAL_PRIORITY" in prio and "set_helper_priority(Some(fer_rt::kernel_kit::B_DISPLAY_PRIORITY))" in gui and "pub fn set_helper_priority" in thr,
    # C22: a thread de audio (120) foi para o audio-svc, outro processo: nao divide trava nenhuma com a interface
    # (le o PCM de um anel de um produtor e um consumidor por atomicos)
    "audio 120 nunca espera a interface (try_lock)": "pub fn try_lock" in kkit and ("l.try_lock()" in somrt or ("Ordering::Acquire" in rd("system/services/audio-svc/src/main.rs") and "Benaphore" not in somrt)),
    "K_CLOCK carimbado pela GUI": "pub fn encode_clock" in fproto and "fp::encode_clock(t as f64, fer_rt::kernel_kit::system_time())" in gvid and "decode_clock" in svc,
    "decodificador acorda na hora com K_RELEASE (sem espera de 5 ms)": "RECYCLE_PENDING" in pres and "present::RECYCLE_PENDING" in svc and "take_recycled(Some(5_000))" not in svc,
    "detile por tile inteiro (com a referencia linha a linha nos testes)": "fn detile_plane(" in vpe and "pub fn detile_nv12_rows(" in vpe and "por tile = linha a linha" in vpe,
    "clflushopt quando houver": "clflushopt [{0}]" in svc and "__cpuid_count(7, 0)" in svc,
    "brilho dentro do SSE2 e linha direto ao destino": "pub(crate) fn convert_row_dim" in conv and "convert_row_dim(&work.ry, &work.ru, &work.rv, &mut dst[o..o + vw], b)" in plane,
    "vsync dorme ate perto do quadro em vez de girar": "vs_period_us" in gpu and "snooze_until(wake)" in gpu,
    "Makefile roda este contrato": "test-c3176-appserver-owner-video.py" in mkf,
    "documentacao honesta (nao validado no aparelho)": "Não validado no Surface Go" in docs,
}
ok = 0
for name, good in checks.items():
    print(("PASS " if good else "FAIL ") + name)
    ok += bool(good)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
