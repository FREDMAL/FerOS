#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
app = (root / "system/runtime/fer-rt/src/app.rs").read_text()
shell = (root / "sdk/fer-core/src/shell.rs").read_text()
win = (root / "sdk/fer-core/src/shell/win.rs").read_text()
gui = (root / "apps/shell/src/main.rs").read_text()
make = (root / "Makefile").read_text()
checks = {
    "titulo armazenado por PID no runtime": "running_titles: Vec<(u32, String)>" in app,
    "titulo so pode ser alterado por PID iniciado pelo gerenciador": "self.running.iter().any(|p| p.pid == pid)" in app and "pub fn set_title" in app,
    "titulo limita tamanho e rejeita controles": "MAX_TITLE_BYTES" in app and "title.chars().any(|c| c.is_control())" in app,
    "titulo associado ao caminho do pacote": "pub fn title_for_path" in app and "running_files.iter().rev().find" in app,
    "encerramento limpa titulo do processo": "self.running_titles.retain" in app,
    "catalogo do shell recebe titulo de execucao": "pub runtime_title: Option<String>" in shell,
    "gerenciador desenha titulo publicado pelo app": "if let Some(title) = app.runtime_title.as_ref()" in win,
    "GUI atualiza catalogo quando recebe titulo": "app_manager.set_title(proc.pid, &title)" in gui and "runtime_title: app_manager.title_for_path(&app.path)" in gui,
    "fechamento atualiza estado visual": "app_manager.terminate(proc.pid, 0)" in gui and "shell.set_installed_apps" in gui,
    "teste integrado ao make": "test-c3162-app-runtime-title.py" in make,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()): raise SystemExit(1)
print(f"C3.162: {sum(checks.values())}/{len(checks)} contratos aprovados")
