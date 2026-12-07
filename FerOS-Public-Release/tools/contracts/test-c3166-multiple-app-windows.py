#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
shell = (root / 'sdk/fer-core/src/shell.rs').read_text()
gui = (root / 'apps/shell/src/main.rs').read_text()
checks = [
    ('superficie identificada por PID', 'pub struct ExternalAppSurface { pub pid: u32' in shell),
    ('limite explícito de quatro janelas', 'pub const MAX_EXTERNAL_APP_WINDOWS: usize = 4' in shell),
    ('shell mantém coleção de superfícies', 'external_app_surfaces: Vec<ExternalAppSurface>' in shell),
    ('atualização endereçada ao PID correto', 'update_external_app_surface(&mut self, pid: u32' in shell and 'position(|s| s.pid == pid)' in shell),
    ('nova janela respeita limite', 'self.external_app_surfaces.len() < MAX_EXTERNAL_APP_WINDOWS' in shell),
    ('fechamento remove somente PID solicitado', 'remove_external_app_surface(&mut self, pid: u32)' in shell and 'retain(|s| s.pid != pid)' in shell),
    ('compositor desenha todas as janelas', 'for i in 0..self.external_app_surfaces.len()' in shell and 'draw_external_app_surface' in shell),
    ('hit-test escolhe janela superior e retorna PID', 'external_app_pointer(&mut self, x: f32, y: f32) -> Option<(u32, u16, u16, u8)>' in shell and 'enumerate().rev()' in shell),
    ('captura ponteiro até o evento de soltura', 'external_app_capture: Option<u32>' in shell and 'if self.down { self.external_app_capture = Some(pid); }' in shell and 'else if captured.is_some() { self.external_app_capture = None; }' in shell),
    ('toque ativa a janela correspondente', 'if buttons != 0 { let _ = apps.activate_surface(pid); let _ = shell.activate_external_app_surface(pid); }' in gui and 'pub fn activate_external_app_surface(&mut self, pid: u32)' in shell),
    ('eventos de ponteiro enviados ao PID atingido', 'apps.send_to(pid, fer_rt::app_protocol::KIND_POINTER, &p)' in gui),
    ('refresh atualiza superfície do PID', 'shell.update_external_app_surface(pid, title' in gui),
    ('fechar app remove apenas sua janela', 'shell.remove_external_app_surface(proc.pid)' in gui),
    ('novo quadro traz a janela para frente', 'else { let _ = shell.activate_external_app_surface(proc.pid); }' in gui),
]
for name, ok in checks:
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _, ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _, ok in checks) else 1)
