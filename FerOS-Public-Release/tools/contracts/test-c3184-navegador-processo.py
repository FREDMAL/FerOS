#!/usr/bin/env python3
"""C3.184 — contratos estaticos: o navegador roda num processo proprio (paginas, CSS, JavaScript e imagens fora da
interface); a janela continua sendo da interface; pulso, aviso e reabertura quando ele para. Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
proto, rem, app, br, win = rd("sdk/fer-core/src/webproto.rs"), rd("sdk/fer-core/src/shell/webremote.rs"), rd("sdk/fer-core/src/shell/webapp.rs"), rd("sdk/fer-core/src/shell/browser.rs"), rd("sdk/fer-core/src/shell/win.rs")
wmain, gui, ipc, net = rd("apps/browser/src/main.rs"), rd("apps/shell/src/main.rs"), rd("apps/shell/src/ipc.rs"), rd("system/services/net-svc/src/main.rs")
kern, kmain, sysc, appp, grub = rd("kernel/src/runtime/mod.rs"), rd("kernel/src/init/mod.rs"), rd("kernel/src/syscall/mod.rs"), rd("system/runtime/fer-rt/src/app_protocol.rs"), rd("boot/x86_64/grub/grub.cfg")
build, iso, ws, mkf = rd("tools/build/build-userland.sh"), rd("tools/build/build-iso.sh"), rd("Cargo.toml"), rd("Makefile")
checks = {
    "protocolo interface <-> navegador (<= 64 bytes, mensagens hostis recusadas)": "pub enum ToApp" in proto and "pub enum FromApp" in proto and "fn hostile_messages_are_refused" in proto,
    "janela Navegador mostra o quadro do processo e repassa toque/teclas/X": "fn web_pointer(" in rem and "fn web_key(" in rem and "fn web_close_step(" in rem and "if self.web_remote() { self.web_pointer(x, y, true, false); return; }" in br and "self.web_remote() => self.web_close_step()" in win,
    "navegador interno parado quando o separado esta ligado": "if self.remote.on { return; }" in br and "if self.web_remote() { return; }" in br,
    "pulso: sem resposta = nao responde; morto = parou; toque reabre": "RemoteState::Unresponsive" in rem and "const PONG_LATE: f32 = 4.0;" in rem and "Abrindo o navegador de novo" in rem,
    "lado do app: so o navegador, sem bloqueio, teclado e midia pedidos a interface": "pub struct WebApp" in app and "if self.app_mode { return; }" in rd("sdk/fer-core/src/shell.rs") and "FromApp::OpenMedia" in app,
    "processo web-app: rede propria, superficie quadrada, so linhas mudadas": "struct Net" in wmain and "app_surface_alloc(side, side)" in wmain and "dst != src" in wmain,
    "GUI lanca (modulo web ou /apps/web-app.fer), sem tela/toque/PCI/DMA": "const WEB_CAPS: u32 = (fer_rt::abi::CAP_IPC | fer_rt::abi::CAP_APP_SURFACE | fer_rt::abi::CAP_SANDBOX) as u32;" in gui and "app_manager.launch(PROG_WEB, WEB_CAPS, mask)" in gui and "fn web_frame(" in gui,
    "GUI volta ao navegador interno se nao ha processo": "shell.set_web_app_available(false);" in gui,
    "mensagens do navegador vao para a fila de apps": ("0xA180..=0xA184" in ipc or "0xA180..=0xA185" in ipc),  # C3.185: + FsCall do Arquivos separado
    "net-svc monta pedidos por cliente": "let mut asms: Vec<(u32, Assembler)>" in net,
    "kernel: programa 19 do modulo web": "pub const PROG_WEB: u32 = 19;" in kern and "\"web\", MAX_MODULE" in kmain and "module2 /boot/web.nximg web" in grub,
    "superficie de app ate 2048x2048 / 16 MiB": "width > 2048 || height > 2048" in sysc and "bytes > 16 * 1024 * 1024" in sysc and "MAX_SURFACE_BYTES: u64 = 16 * 1024 * 1024" in appp,
    "build e ISO levam o navegador": "-p web-app" in build and "build/web.nximg" in build and "build/web.nximg" in iso and '"apps/browser"' in ws,
    "teste de ponta a ponta pelo protocolo": "c3184_end_to_end_the_interface_and_the_browser_process_through_the_protocol_only" in rem,
    "Makefile roda este contrato": "test-c3184-navegador-processo.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
