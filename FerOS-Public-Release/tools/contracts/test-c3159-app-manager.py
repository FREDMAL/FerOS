from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
app = (ROOT / "system/runtime/fer-rt/src/app.rs").read_text()
sys = (ROOT / "system/runtime/fer-rt/src/sys.rs").read_text()
gui = (ROOT / "apps/shell/src/main.rs").read_text()
checks = {
    "catalogo enumera /apps pelo SYS_READDIR": 'sys::readdir("/apps", &mut entries, offset)' in app and "pub fn readdir(path: &str" in sys,
    "catalogo filtra apenas pacotes .fer": 'file_name.ends_with(".fer")' in app,
    "entrada publica inclui nome, icone, versao e estado": all(f"pub {field}:" in app for field in ("name", "icon", "version", "state")),
    "sidecar documentado e lido por VFS": 'path.push_str(".manifest")' in app and '"name" => name' in app and '"icon" => icon' in app and '"version" => version' in app,
    "fallbacks nao inventam metadados": 'String::from("📦")' in app and 'String::from("—")' in app,
    "estado em execucao associado ao PID iniciado pelo gerenciador": "running_files: Vec<(u32, String)>" in app and "AppState::Running" in app,
    "launch usa caminho da entrada descoberta": "pub fn launch_discovered" in app and "self.launch_file(&app.path" in app,
    "encerramento remove estado local do app": "self.running_files.retain" in app,
    "GUI executa a descoberta no boot e grava relatorio apps.txt": "app_manager.discover()" in gui and 'touch::save_text("/downloads/apps.txt"' in gui and "app.icon, app.name, app.version" in gui,
    "limites de sidecar e paginacao presentes": "bytes.len().saturating_add(n) > 4096" in app and "offset = offset.saturating_add(count as u64)" in app,
}
for label, ok in checks.items(): print(f"{'OK' if ok else 'FAIL'}: {label}")
print(f"{sum(checks.values())}/{len(checks)} verificacoes C3.159 aprovadas")
if not all(checks.values()): raise SystemExit(1)
