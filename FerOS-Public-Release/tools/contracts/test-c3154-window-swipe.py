#!/usr/bin/env python3
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
win = (ROOT / 'sdk/fer-core/src/shell/win.rs').read_text()
checks = {
    'AppSwipe drag state exists': 'AppSwipe { x0: f32 }' in shell,
    'gesture starts from the middle band': 'self.start.1 > self.h as f32 * 0.18' in shell and 'self.start.1 < self.h as f32 * 0.82' in shell,
    'finger follows live horizontal offset': 'self.win_swipe_drag(x - x0)' in shell and 'swipe.offset.snap(dx.clamp' in win,
    'previous/next windows selected by stable open order': 'order.sort_unstable()' in win and (('index.checked_sub(1)' in win and 'index.checked_add(1)' in win) or '(index + n - 1) % n' in win),  # C3.193: carrossel
    '60px threshold controls commit': 'let threshold = 60.0 * self.u;' in win,
    'spring snap animation is used': 'swipe.offset.animate_motion(target, fluent::APP_LAUNCH)' in win,
    'cancel returns to current app': 'swipe.offset.animate_motion(0.0, fluent::APP_LAUNCH)' in win and 'Drag::AppSwipe { .. } => self.win_swipe_cancel()' in shell,
    'both windows are rendered side by side': 'self.cv.blit_region(&a' in win and 'self.cv.blit_region(&b' in win,
    'transition waits until finger release': 'swipe.released && swipe.offset.settled()' in win,
    'committed app becomes foreground': 'self.win.fg = Some(to);' in win,
    'tests cover both swipe directions': 'c3154_swipe_right_and_left_switch_between_open_windows_with_live_offset' in win,
    'tests cover threshold and edge behavior': 'c3154_short_swipe_returns_to_current_window_and_edge_has_no_neighbor' in win,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(f"{'OK' if ok else 'FAIL'}: {name}")
print(f"{len(checks)-len(failed)}/{len(checks)} checks passed")
if failed:
    raise SystemExit(1)
