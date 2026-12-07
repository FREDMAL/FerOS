#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
win = (root / 'sdk/fer-core/src/shell/win.rs').read_text()
start = win.index('pub(super) fn win_on_unlock')
end = win.index('    /// Fecha tudo sem animar', start)
body = win[start:end]
tests = win[win.index('fn lock_and_unlock_restore_the_same_foreground_app_and_its_window_state'):]
checks = {
    'restored pane snaps without showing an intermediate pane': 'self.win.pane.snap(self.win.resume_pane.min(2) as f32)' in body,
    'active app snaps directly to full screen': 'w.t.snap(1.0)' in body,
    'inactive apps stay minimized': 'w.t.snap(0.0)' in body,
    'unlock path does not launch app animation': 'animate_motion' not in body and 'animate_to' not in body,
    'foreground is restored before lock overlay leaves': 'self.win.fg = Some(id)' in body,
    'test checks app is full-screen during unlock animation': 'a animacao de desbloqueio ainda esta acontecendo' in tests and 'unwrap().t.x, 1.0' in tests,
}
for name, ok in checks.items(): print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(checks.values())}/{len(checks)}')
raise SystemExit(0 if all(checks.values()) else 1)
