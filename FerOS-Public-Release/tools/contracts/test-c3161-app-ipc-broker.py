#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
app = (root / "system/runtime/fer-rt/src/app.rs").read_text()
proto = (root / "system/runtime/fer-rt/src/app_protocol.rs").read_text()
lib = (root / "system/runtime/fer-rt/src/lib.rs").read_text()
ipc = (root / "apps/shell/src/ipc.rs").read_text()
gui = (root / "apps/shell/src/main.rs").read_text()
checks = {
    "protocolo versionado exportado": "pub mod app_protocol" in lib and "pub const VERSION: u8 = 1" in proto,
    "tipos hello/title/close definidos": all(x in proto for x in ["KIND_HELLO", "KIND_TITLE", "KIND_CLOSE_REQUEST"]),
    "decoder limita UTF-8 e caracteres de controle": "MAX_TITLE_BYTES" in proto and "is_control()" in proto,
    "testes de protocolo cobrem versao, titulo e fechamento": all(x in proto for x in ["hello_requires_exact_version", "title_is_bounded_utf8_and_printable", "close_request_has_no_payload"]),
    "gerenciador resolve remetente pelo endpoint autenticado": "process_for_endpoint" in app,
    "fila IPC de aplicativos separada da rede e midia": "APP_Q" in ipc and "next_app()" in ipc and ("apps.len() < 64" in ipc or "apps.len() < 128" in ipc),  # C3.184: 128 (quadros e pulsos do navegador separado)
    "GUI encaminha mensagens do protocolo e valida processo": "app_manager.process_for_endpoint(endpoint)" in gui and "app_protocol::decode" in gui,
    "apps recebem somente IPC e canal para o pai": "launch_discovered(&app, (1 << 1) | (1 << 10), fer_rt::app_protocol::TO_PARENT)" in gui and "1 << 8" not in gui and "1 << 2" not in gui,
    "pedido de fechamento usa terminate do ancestral": "app_manager.terminate(proc.pid, 0)" in gui,
    "drenagem IPC nao depende do servico de rede": "ipc::pump();\n        // Mensagens de controle" in gui,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()): raise SystemExit(1)
print(f"C3.161: {sum(checks.values())}/{len(checks)} contratos aprovados")
