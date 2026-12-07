#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
shell = (root / 'sdk/fer-core/src/shell.rs').read_text()
win = (root / 'sdk/fer-core/src/shell/win.rs').read_text()
checks = {
    'lock drag updates the lock position continuously': 'self.lock.snap(p);' in shell,
    'app preview starts on first nonzero drag movement': 'if p > 0.002 { self.win_preview_unlock(); }' in shell,
    'lock drag preview is cancelled when returning to closed position': 'else { self.win_cancel_unlock_preview(); }' in shell,
    'preview keeps the pending resume id until unlock completes': 'self.win.resume_after_unlock' in win[win.index('pub(super) fn win_preview_unlock'):win.index('pub(super) fn win_cancel_unlock_preview')],
    'resumed app is snapped to full screen without launch animation': 'if w.id == id { w.t.snap(1.0); }' in win[win.index('pub(super) fn win_preview_unlock'):win.index('pub(super) fn win_cancel_unlock_preview')],
    'other windows remain minimized during preview': 'else if !w.closing { w.t.snap(0.0); }' in win[win.index('pub(super) fn win_preview_unlock'):win.index('pub(super) fn win_cancel_unlock_preview')],
    'cancel restores locked background': 'self.win.fg = None;' in win[win.index('pub(super) fn win_cancel_unlock_preview'):win.index('pub(super) fn win_on_unlock')],
    'incomplete swipe cancels preview': 'self.win_cancel_unlock_preview();' in shell[shell.index('(Screen::Lock, Some(Drag::Lock'):shell.index('(Screen::Home, Some(Drag::Grid')],
    'system cancel cancels preview': 'Drag::Lock { .. } => {\n                self.win_cancel_unlock_preview();' in shell,
    'unit test verifies first-motion preview and cancellation': 'lock_drag_reveals_the_resumed_app_from_the_first_motion_and_cancel_hides_it' in win,
}
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'ERRO'}] {name}")
print(f"Resultado: {sum(checks.values())}/{len(checks)}")
raise SystemExit(0 if all(checks.values()) else 1)
