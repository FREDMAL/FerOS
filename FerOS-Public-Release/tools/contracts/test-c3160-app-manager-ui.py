#!/usr/bin/env python3
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
win = (ROOT / 'sdk/fer-core/src/shell/win.rs').read_text()
gui = (ROOT / 'apps/shell/src/main.rs').read_text()
# C17: o Instalador ganhou as abas Instalar/Atualizar; a lista de pacotes .fer fica na aba Atualizar do sistema instalado
installer = (ROOT / 'sdk/fer-core/src/shell/installer.rs').read_text()
checks = {
    'shell recebe catalogo de pacotes .fer': 'pub fn set_installed_apps(&mut self, apps: Vec<InstalledApp>)' in shell,
    'shell encaminha pedido de execucao sem executar binario em Ring 3': 'pub fn take_app_launch_request(&mut self) -> Option<String>' in shell,
    'app Instalador desenha gerenciador grafico': 'app == AppId::Installer' in win and 'draw_installed_apps(' in win,
    'lista mostra nome, icone, versao e estado': 'app.icon' in win and 'app.name' in win and 'app.version' in win and 'Em execução' in win,
    'toque seleciona pacote instalado': 'self.app_launch_request = Some(app.path.clone())' in (win + installer),
    'GUI inicia pacote pelo AppManager existente': 'app_manager.launch_discovered(&app, (1 << 1) | (1 << 10), fer_rt::app_protocol::TO_PARENT)' in gui,
    'estado da lista e atualizado depois da tentativa': 'shell.set_installed_apps(discovered_apps.iter()' in gui,
    'app manager continua usando spawn_image no VFS': 'launch_discovered' in gui and 'app_manager.discover()' in gui,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
if not all(checks.values()):
    raise SystemExit(1)
print(f'C3.160: {len(checks)} contratos aprovados')
