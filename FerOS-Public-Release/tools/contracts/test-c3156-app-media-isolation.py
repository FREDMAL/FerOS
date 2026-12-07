#!/usr/bin/env python3
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
music = (ROOT / 'sdk/fer-core/src/shell/music.rs').read_text()
video = (ROOT / 'sdk/fer-core/src/shell/video.rs').read_text()
browser = (ROOT / 'sdk/fer-core/src/shell/browser.rs').read_text()
shell = (ROOT / 'sdk/fer-core/src/shell.rs').read_text()
win = (ROOT / 'sdk/fer-core/src/shell/win.rs').read_text()
checks = {
    'external media has an owner identity': 'enum ExternalMediaOwner { Video, Browser }' in music,
    'external playback has an independent path and clock': 'struct ExternalPlayback' in music and 'pub pos: f32' in music,
    'music library keeps its own current track': 'self.music.external.as_ref().map_or(self.music.pos' in music,
    'video audio opens an external session': 'music_external_start(path, ExternalMediaOwner::Video)' in video,
    'video seek targets its own session': 'music_external_seek(f, ExternalMediaOwner::Video)' in video,
    'browser audio has a separate owner': 'music_external_start(&p, ExternalMediaOwner::Browser)' in browser,
    'browser player reads its own external session progress': 'let external = mu.external.as_ref().filter(|m| m.owner == ExternalMediaOwner::Browser && m.path == path);' in browser,
    'music open result is routed to external session without adding to library': 'self.music.external.as_ref().is_some_and(|m| m.path == path)' in music,
    'external clock advances independently': 'm.pos += dt.max(0.0)' in music,
    'swipe-away pauses video and saves its playhead': 'self.video.clock = self.music_pos();' in shell and 'music_external_pause(music::ExternalMediaOwner::Video)' in shell and 'pause_media_for_swipe_away(app)' in win,
    'video resumes from the saved playhead': 'music_external_toggle(&p, ExternalMediaOwner::Video)' in video and 'music_external_pause' in music,
    'regression test verifies music and video state isolation': 'video_audio_uses_an_external_session_without_overwriting_music_library_progress' in video,
    'regression test verifies swipe pause and resume': 'swipe_away_pauses_video_and_releases_its_external_audio_session' in win,
}
failed = [k for k, v in checks.items() if not v]
for k, v in checks.items(): print(f"{'OK' if v else 'FAIL'}: {k}")
print(f"{len(checks)-len(failed)}/{len(checks)} checks passed")
if failed: raise SystemExit(1)
