#!/usr/bin/env python3
"""C3.175 — contratos estaticos do Media Kit (grafo de nos, buffers em areas, carimbos de tempo, audio 120 / video 100)
e do App Server (janelas em processo proprio, mensagens assincronas por portas, abas nas bordas). Nao substituem testar
no Surface Go: os testes de host (cargo test -p mediakit -p appserver) cobrem a logica."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
U = R 
rd = lambda p: (U / p).read_text()
ws = rd("Cargo.toml")
mk = {n: rd(f"sdk/fer-mediagraph/src/{n}.rs") for n in ["lib", "time", "buffer", "event", "format", "wire", "node", "graph", "priority", "rt", "sim"]}
svc, pres = rd("system/services/media-svc/src/main.rs"), rd("system/services/media-svc/src/present.rs")
som, somrt, gui = rd("apps/shell/src/som.rs"), rd("apps/shell/src/som_rt.rs"), rd("apps/shell/src/main.rs")
asvc = rd("system/services/audio-svc/src/main.rs")  # C22
asv = {n: rd(f"sdk/fer-window/src/{n}.rs") for n in ["lib", "region", "desktop", "decor", "compose", "proto", "client", "font"]}
srv, demo = rd("system/services/display-svc/src/main.rs"), rd("apps/demo/src/main.rs")
build, mkf = (R / "tools/build/build-userland.sh").read_text(), (R / "Makefile").read_text()
docs = (R / "docs/legacy/ARCHITECTURE-MEDIAKIT-APPSERVER-C3.175.md").read_text()

checks = {
    # Media Kit
    # C14: mediakit -> sdk/fer-mediagraph, appserver -> sdk/fer-window, app-server -> system/services/display-svc
    "workspace tem o grafo de midia, o servidor de janelas e o display-svc": all(f'"{c}"' in ws for c in ["sdk/fer-mediagraph", "sdk/fer-window", "system/services/display-svc"]),
    "relogio de midia com drift 16.16 e estimador por minimos quadrados": "pub struct MediaClock" in mk["time"] and "pub struct DriftEstimator" in mk["time"] and "JUMP_US" in mk["time"],
    "buffers de um grupo numa area, com geracao (devolucao velha nao libera)": "pub struct BufferGroup" in mk["buffer"] and "gen" in mk["buffer"] and "stale" in mk["buffer"],
    "cabecalho de buffer com area e carimbo de tempo": "pub struct BufferHeader" in mk["buffer"] and "pub area: i32" in mk["buffer"] and "pub start_time: i64" in mk["buffer"],
    "fila de eventos com tempo (TimedEventQueue)": "pub struct TimedEventQueue" in mk["event"],
    "laco do no entrega em real_for(pts) - latencia e descarta atrasados": "fn wake_at" in mk["node"] and "fn dispatch" in mk["node"] and "LatePolicy::Drop" in mk["node"] and "self.lead(node)" in mk["node"],
    "roster: negociacao de formato, latencia a jusante, ciclos recusados, mestre do relogio": all(s in mk["graph"] for s in ["pub fn connect", "negotiate(", "pub fn downstream_latency", "GraphError::Cycle", "pub fn clock_master"]),
    "prioridades do BeOS: audio 120, video 100, decodificar 10 (C3.176)": "Purpose::AudioPlayback => B_REAL_TIME_PRIORITY" in mk["priority"] and "Purpose::VideoPlayback | Purpose::VideoRecording => B_REAL_TIME_DISPLAY_PRIORITY" in mk["priority"] and "Purpose::VideoDecode => B_NORMAL_PRIORITY" in mk["priority"],
    "orcamento de CPU para threads de tempo real": "pub struct RtBudget" in mk["priority"],
    "adaptadores do kernel: fonte de tempo e portas com prazo absoluto": "impl ClockView for KernelClock" in mk["rt"] and "B_ABSOLUTE_TIMEOUT" in mk["rt"],
    "simulacao de ponta a ponta (A/V, descarte, seek sem vazamento)": "frames_are_presented_on_the_audio_clock_and_late_ones_dropped_without_leaks" in mk["sim"],
    # media-svc
    "media-svc: no de saida de video numa thread de prioridade 100": "Purpose::VideoPlayback" in pres and "set_thread_priority(0, prio)" in pres and "spawn_with_stack" in pres,
    "media-svc: decodificador com prioridade propria (10 desde a C3.176)": "Purpose::VideoDecode" in pres and "present::decoder_priority()" in svc,
    "media-svc: relogio publicado numa fonte de tempo do kernel a partir do K_CLOCK": 'TimeSource::create("fer:media:clock")' in pres and "p.clock(t, real)" in svc and "est.observe" in pres,
    "media-svc: quadros passam pela porta (so cabecalho); pixels ficam nas superficies": 'Port::create(16, "fer:vout")' in pres and "Msg::Buffer(h)" in pres and "deliver(&self.link, &self.pres" in svc,
    "media-svc: descartes e seek devolvem a superficie pela porta de reciclagem": '"fer:vout:recycle"' in pres and "Msg::Recycle(h)" in pres and "fn take_recycled" in svc and "out.release(i, g)" in svc,
    "media-svc: seek/fechar/troca de motor esvaziam a fila (epoca)": ("p.flush(Some(t))" in svc or "p.flush_pool(Some(t), false)" in svc) and ("p.flush(None)" in svc or "p.flush_pool(None, true)" in svc) and "EPOCH" in pres,
    "media-svc: caminho antigo continua (mediakit=0 ou falha)": "mediakit=0" in svc and "link.send(proto::K_FRAME" in svc,
    # audio
    # C22: a saida de audio (driver HDA, mixer e a thread de tempo real) saiu da interface para o audio-svc; os
    # contratos da C3.175 valem la (o modo "rt=0" da interface deixou de existir: nao ha mais driver na interface)
    "GUI: saida de audio numa thread de prioridade 120 com snooze_until": ("Purpose::AudioPlayback" in somrt and "kk::snooze_until(next)" in somrt and "spawn_with_stack" in somrt) or ("Purpose::AudioPlayback" in asvc and "kk::snooze_until(next)" in asvc),
    "GUI: Som atras de um benaphore; a interface so passa comandos": ('Benaphore::new("fer:som")' in somrt and "pub fn rt_tick" in som and "if self.rt {" in som and "som.lock().update(" in gui) or ("OP_CTL" in som and "OP_SOUND" in som and "som.lock().update(" in gui),
    "GUI: fonte de tempo fer:audio (mestre do grafo)": 'TimeSource::create("fer:audio")' in somrt or 'TimeSource::create("fer:audio")' in asvc,
    "GUI: rt=0 em som.cfg volta ao modo antigo": '"rt=0"' in somrt or "audio-svc" in som,
    "GUI: thread de audio sobe depois do driver HDA": "som.start_rt()" in gui or (asvc.find("let status = som.start();") != -1 and asvc.find("let status = som.start();") < asvc.find("kk::set_thread_priority(0, prio)")),
    "GUI: E/S do arquivo de estado fica fora do tempo real": "status_dirty" in som or "status_dirty" in asvc,
    # App Server
    "regioes disjuntas com subtracao/intersecao (recorte)": "pub struct Region" in asv["region"] and "pub fn subtract" in asv["region"] and "pub fn intersect_region" in asv["region"],
    "abas nas quatro bordas, deslizaveis": "pub enum Edge { Top, Right, Bottom, Left }" in asv["desktop"] and "pub fn slide_tab" in asv["desktop"] and "pub fn set_edge" in asv["desktop"],
    "toque duplo na aba troca a borda; Shift desliza": "DOUBLE_TAP_MS" in asv["desktop"] and "Drag::Slide" in asv["desktop"],
    "empilhamento por abas (soltar aba sobre aba) e separacao": "pub fn stack_onto" in asv["desktop"] and "pub fn unstack" in asv["desktop"],
    "compositor de cima para baixo so no dano (sem pintar duas vezes)": "rest.subtract_region(&shape)" in asv["compose"] and "cada pixel pintado exatamente uma vez" in asv["compose"],
    "protocolo assincrono por portas": all(s in asv["proto"] for s in ["AS_CREATE_WINDOW", "AS_INVALIDATE", "AS_MOUSE", "AS_QUIT_REQUESTED", 'SERVER_PORT: &str = "fer:app_server"']),
    "cliente BWindow: buffer numa area clonavel, eventos por porta": "B_CLONEABLE_AREA" in asv["client"] and "pub fn next_event" in asv["client"] and "pub fn invalidate" in asv["client"],
    "servidor: processo proprio, clona a area so leitura": "Area::clone_from(" in srv and "kk::B_READ_AREA)" in srv and 'Port::create(64, SERVER_PORT)' in srv,
    "servidor: nunca bloqueia num cliente (prazo zero); cliente morto sai": "B_RELATIVE_TIMEOUT, 0)" in srv and "fn drop_owner" in srv and "fn reap" in srv,
    "servidor: prioridade de display (15) e superficie de app 1280x800": "B_DISPLAY_PRIORITY" in srv and "const SW: u32 = 1280" in srv and "const SH: u32 = 800" in srv,
    "fer-demo usa o App Server e volta ao caminho antigo sem ele": "Window::open(" in demo and "run_in_app_server" in demo and "app_protocol::publish_surface" in demo,
    "build compila e empacota display-svc.fer com manifesto": "-p display-svc" in build and "build/apps/display-svc.fer" in build and "name=Display Service" in build,
    "Makefile roda este contrato e exclui o binario dos testes de host": "test-c3175-mediakit-appserver.py" in mkf and "--exclude display-svc" in mkf,
    "documentacao honesta sobre o que nao foi medido no aparelho": "Não validado no Surface Go" in docs,
}
ok = 0
for name, good in checks.items():
    print(("PASS " if good else "FAIL ") + name)
    ok += bool(good)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
