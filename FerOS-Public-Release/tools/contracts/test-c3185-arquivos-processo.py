#!/usr/bin/env python3
"""C3.185 — contratos estaticos: o app Arquivos roda num processo proprio (pastas, copias, exclusoes, miniaturas fora da
interface); a janela continua sendo da interface; os pendrives sao emprestados pela interface por uma caixa de correio
conferida; pulso, aviso e reabertura. Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
proto, wp = rd("sdk/fer-core/src/filesproto.rs"), rd("sdk/fer-core/src/webproto.rs")
rem, app, files, ops, win = rd("sdk/fer-core/src/shell/filesremote.rs"), rd("sdk/fer-core/src/shell/filesapp.rs"), rd("sdk/fer-core/src/shell/files.rs"), rd("sdk/fer-core/src/shell/files/ops.rs"), rd("sdk/fer-core/src/shell/win.rs")
wr = rd("sdk/fer-core/src/shell/webremote.rs")
fmain, gui, host, ipc, jobs = rd("apps/files/src/main.rs"), rd("apps/shell/src/main.rs"), rd("apps/shell/src/fileshost.rs"), rd("apps/shell/src/ipc.rs"), rd("apps/shell/src/jobs.rs")
kern, kmain, grub = rd("kernel/src/runtime/mod.rs"), rd("kernel/src/init/mod.rs"), rd("boot/x86_64/grub/grub.cfg")
build, iso, ws, mkf = rd("tools/build/build-userland.sh"), rd("tools/build/build-iso.sh"), rd("Cargo.toml"), rd("Makefile")
checks = {
    "caixa de correio: so pendrive, sem '..', tamanho limitado, pedidos hostis recusados": 'if !is_usb_path(&p) { return Err(EACCES); }' in proto and "fn c3185_hostile_requests_are_refused" in proto and "pub fn request_bytes(" in proto,
    "mensagens novas FsCall / FsDone / DrivesChanged": "K_FS_CALL: u16 = 0xA185" in wp and "K_FS_DONE: u16 = 0xA176" in wp and "K_DRIVES: u16 = 0xA177" in wp and "0xA180..=0xA185" in ipc,
    "parte comum dos apps separados (AppRemote) usada pelo navegador e pelo Arquivos": "pub(super) struct AppRemote" in wr and "pub(super) type WebRemote = AppRemote;" in wr and "fn draw_app(" in wr,
    "janela Arquivos mostra o quadro do processo e repassa toque/teclas/X": "if self.files_remote() { self.files_pointer(x, y, true, false); return; }" in ops and "if self.files_remote() { self.files_remote_key(k); return true; }" in files and "Some(AppId::Files) if self.files_remote() => self.files_close_step()" in win and "filesremote::draw" in win,
    "interface nao le pastas com o Arquivos separado": "if self.files_remote() { return; } // o processo do Arquivos" in files,
    "abrir um arquivo vira pedido para os apps da interface": "crate::filesproto::Op::Open { path: p, size: e.size, siblings: sib }" in files and "pub(super) fn files_open_path(" in files and "pub fn files_remote_open(" in rem,
    "lado do app: so o Arquivos, X espera a copia terminar": "pub struct FilesApp" in app and "Fecho o Arquivos assim que a operação terminar" in app,
    "processo files-app: pastas do sistema sozinho, pendrive pela caixa, miniaturas aqui": "struct AppVfs" in fmain and "fn make_thumb(" in fmain and "fn list_dir(" in fmain and "Op::List(path.clone()), After::List" in fmain,
    "processo responde ao pulso enquanto espera a interface": "Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n))," in fmain and "CALL_WAIT_MS" in fmain,
    "GUI copia o pedido antes de ler e confere a superficie com o kernel": "let copy: Vec<u8> = mb[..n].into();" in host and "sys::app_surface_validate(pid, s.va, total)" in host,
    "GUI: so arquivos abertos pelo processo; no maximo 16; fecha o que ficou": "if !self.handles.contains(&h) => reply(-fp::EBADF" in host and "const MAX_OPEN: usize = 16;" in host and "for h in files_host.take_orphans() { usb.u_close(h); }" in gui,
    "pedido de pendrive vira tarefa de USB (a tela nao para)": ("FilesFs { seq: u32, open: bool }" in jobs or "FilesFs { seq: u32, open: bool, host: u8, gen: u32 }" in jobs) and ("jobs::Tag::FilesFs { seq, open }" in gui or "jobs::Tag::FilesFs { seq, open, host, gen }" in gui) and "fileshost::run_usb(" in gui,
    "GUI lanca (modulo files ou /apps/files-app.fer) sem tela/toque/PCI/DMA e volta ao de dentro": "const FILES_CAPS: u32 = 1 | 2 | (1 << 10);" in gui and "app_manager.launch(PROG_FILES, FILES_CAPS, mask)" in gui and "shell.files_reopen_inside();" in gui and "/downloads/arquivos.cfg" in gui,
    "ejetar recusado durante uma copia do processo": "shell.fs_busy() || files_host.copying()" in gui,
    "kernel: programa 20 do modulo files": "pub const PROG_FILES: u32 = 20;" in kern and '"files", MAX_MODULE' in kmain and grub.count("module2 /boot/files.nximg files") >= 6,
    "build e ISO levam o Arquivos": "-p files-app" in build and "build/files.nximg" in build and "build/files.nximg" in iso and '"apps/files"' in ws,
    "testes de ponta a ponta pela caixa de correio": "c3185_end_to_end_a_pendrive_is_listed_through_the_mailbox_and_files_open_in_the_interface" in rem,
    "Makefile roda este contrato": "test-c3185-arquivos-processo.py" in mkf,
    "C3.185.1: lancados com 'pode falar com o pai' (o endpoint 2 dava Kernel(-1))": "let mask = 1u32;" in gui and "let mask = 1u32 | net_ep.map_or(0, |e| 1u32 << e);" in gui and "1u32 << fer_rt::app_protocol::PARENT_ENDPOINT) | net_ep" not in gui,
    "C3.185.1: os processos aprendem o endpoint da interface na configuracao": "app_protocol::set_parent_endpoint(" in fmain and "app_protocol::set_parent_endpoint(" in rd("apps/browser/src/main.rs") and "fn parent_endpoint()" in rd("system/runtime/fer-rt/src/app_protocol.rs") and "c3185_apps_reach_the_interface_through_the_parent_bit_not_a_fixed_endpoint" in rd("kernel/src/proc/tree.rs"),
    "C3.185.2: a interface manda 'eu sou o seu pai' a todo app lancado": rd("system/runtime/fer-rt/src/app.rs").count("crate::app_protocol::KIND_PARENT") == 2 and "pub const KIND_PARENT: u16 = 0xA168;" in rd("system/runtime/fer-rt/src/app_protocol.rs"),
    "C3.185.2: apps do Instalador lancados com TO_PARENT e falando com o endpoint aprendido": gui.count("fer_rt::app_protocol::TO_PARENT") >= 2 and "PARENT_ENDPOINT" not in rd("apps/demo/src/main.rs") and "PARENT_ENDPOINT" not in rd("system/services/display-svc/src/main.rs") and "send(PARENT_ENDPOINT" not in rd("system/runtime/fer-rt/src/app_protocol.rs"),
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
