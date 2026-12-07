#!/usr/bin/env python3
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
checks = {
    'display activity policy is centralized': 'fn display_activity_inhibits_idle(&self) -> bool' in shell,
    'foreground application inhibits idle blanking': 'self.win_app_active()' in shell,
    'background music inhibits idle blanking': 'self.music.playing' in shell,
    'video playback inhibits idle blanking': 'self.video.playing' in shell,
    'idle and delayed-lock timers reset while inhibited': 'self.idle = 0.0;\n            self.off_t = 0.0;\n            return;' in shell,
    'policy is checked before screen-off and auto-lock handling': shell.index('if self.display_activity_inhibits_idle()') < shell.index('if self.screen_off {', shell.index('fn idle_tick')),
    'foreground app behavior has a regression test': 'foreground_app_keeps_display_awake_until_the_app_is_minimized' in shell,
    'foreground browser behavior has a regression test': 'foreground_browser_keeps_display_awake_even_on_a_static_page' in shell,
    'background music behavior has a regression test': 'background_music_keeps_display_awake_even_when_the_player_is_not_foreground' in shell,
    'video behavior has a regression test': 'video_playback_keeps_display_awake_until_paused_or_finished' in shell,
    'existing idle timeout behavior remains covered': 'idle_turns_the_screen_off_and_locks_with_it_by_default_and_a_touch_only_wakes' in shell,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(f"{'OK' if ok else 'FAIL'}: {name}")
print(f"{len(checks)-len(failed)}/{len(checks)} checks passed")
if failed:
    raise SystemExit(1)
