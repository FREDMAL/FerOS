#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
win = (root / 'sdk/fer-core/src/shell/win.rs').read_text()
gui = (root / 'apps/shell/src/main.rs').read_text()
checks = {
    'versioned session header': 'FERDESK/1' in win,
    'snapshot stores selected pane': 'pane={}' in win,
    'snapshot stores foreground app': 'foreground={}' in win,
    'snapshot stores open windows': 'windows=' in win,
    'restore validates app indices': 'n < crate::icons::APPS.len()' in win,
    'restore bounded by MAX_WINS': 'take(MAX_WINS)' in win,
    'restore remains behind lock': 'self.win.resume_after_unlock = active' in win,
    'unlock restores pane even without foreground app': 'let Some(id) = self.win.resume_after_unlock.take() else { self.dirty = true; return };' in win,
    'lock preserves saved foreground': 'self.win.resume_after_unlock.and_then' in win,
    'persistent file path': '/downloads/desktop-session.cfg' in gui,
    'startup read is bounded': 'read_file(DESKTOP_SESSION_FILE, 4096)' in gui,
    'truncated snapshots rejected': 'if !truncated' in gui,
    'periodic save only on change': 'snapshot != last_session_snapshot' in gui,
    'roundtrip and invalid-input tests': win.count('fn c3152_') >= 2,
}
for name, ok in checks.items(): print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(checks.values())}/{len(checks)}')
raise SystemExit(0 if all(checks.values()) else 1)
