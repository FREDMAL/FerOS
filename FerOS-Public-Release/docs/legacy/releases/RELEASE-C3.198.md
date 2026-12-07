# FerOS C3.198 — VDBox State Machine

Base: FerOS C3.197 — Async GPU Watchdog.

This release adds non-blocking slot polling for the Gen9 VCS ring and switches the normal H.264/VP9 decode submission path to the prepared-slot API. See `md/CHANGELOG-C3.198-VDBox-State-Machine.md`.

Validation performed in the packaging environment:
- C3.196 static contracts: 8/8 PASS
- C3.197 static contracts: 6/6 PASS
- C3.198 static contracts: 8/8 PASS

Not validated here:
- Rust compilation / cargo tests (Cargo and rustc are not installed)
- Boot or video playback on the Microsoft Surface Go

Recommended hardware validation: H.264 and VP9 playback, long playback, pause/resume, seek, end-of-file, and software fallback after an induced GPU timeout.
