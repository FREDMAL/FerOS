#!/usr/bin/env python3
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
core = ROOT / 'sdk/fer-core/src/shell'
win = (core / 'win.rs').read_text()
shell = (core.parent / 'shell.rs').read_text()
manifest = (ROOT / 'Cargo.toml').read_text()
gui_manifest = (ROOT / 'apps/shell/Cargo.toml').read_text()
build = (ROOT / 'tools/build/build-userland.sh').read_text()
checks = {
    'pastas antigas removidas': not (ROOT / ('userland/noc' + 'turne-core')).exists() and not (ROOT / ('userland/noc' + 'turne-gui')).exists(),
    'workspace usa fer-core e fer-gui': '"sdk/fer-core"' in manifest and '"apps/shell"' in manifest and ('noc' + 'turne') not in manifest.lower(),
    'GUI depende de fer-core': 'fer-core = { path = "../../sdk/fer-core" }' in gui_manifest and ('noc' + 'turne') not in gui_manifest.lower(),
    'build compila e empacota fer-gui': '-p fer-gui' in build and ('/release/fer-gui' in build or '$USER_OUT/fer-gui' in build) and ('noc' + 'turne') not in build.lower(),
    'janela ativa guardada ao bloquear': 'resume_after_unlock = Some(id)' in win,
    'janela anterior restaurada ao desbloquear': 'pub(super) fn win_on_unlock' in win and 'self.win_on_unlock();' in shell,
    'aba anterior do seletor preservada': 'resume_pane' in win and ('self.win.pane.target = self.win.resume_pane.min(2) as f32;' in win or 'self.win.pane.snap(self.win.resume_pane.min(2) as f32)' in win),
    'ativação não força aba central': 'self.win.pane.target = 1.0;' not in win[win.index('pub fn activate_window'):win.index('/// Minimiza uma janela')],
    'teste de lock/unlock presente': 'lock_and_unlock_restore_the_same_foreground_app' in win,
    'teste do seletor de abertos presente': 'selecting_an_open_app_keeps_the_open_apps_pane' in win,
    'nenhuma referência ao nome antigo': not any(('noc' + 'turne') in p.read_text(errors='ignore').lower() for p in ROOT.rglob('*') if p.is_file() and p.suffix in {'.rs','.toml','.sh','.py','.md','.txt','.json'} and 'target' not in p.parts and p != Path(__file__)),
}
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'FALHA'}] {name}")
print(f"Resultado: {sum(checks.values())}/{len(checks)}")
raise SystemExit(0 if all(checks.values()) else 1)
