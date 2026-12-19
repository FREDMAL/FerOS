#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
image = (ROOT / "kernel/src/proc/image.rs").read_text()
process = (ROOT / "kernel/src/proc/task.rs").read_text()
syscall = (ROOT / "kernel/src/syscall/mod.rs").read_text()
kernel = (ROOT / "kernel/src/runtime/mod.rs").read_text()
app = (ROOT / "system/runtime/fer-rt/src/app.rs").read_text()
sys = (ROOT / "system/runtime/fer-rt/src/sys.rs").read_text()
abi = (ROOT / "system/runtime/fer-rt/src/abi.rs").read_text()
music = (ROOT / "sdk/fer-core/src/shell/music.rs").read_text()
video = (ROOT / "sdk/fer-core/src/shell/video.rs").read_text()
track = music.split("pub struct MusicTrack {", 1)[1].split("}", 1)[0]
external = music.split("pub(super) struct ExternalPlayback {", 1)[1].split("}", 1)[0]
checks = {
    "MusicTrack declares artist exactly once": track.count("pub artist: String") == 1,
    "ExternalPlayback declares artist for browser metadata": external.count("pub artist: String") == 1,
    "video close warning is fixed by consuming the path binding": "let Some(_p) = self.video.path.take()" in video,
    "FER parser validates metadata independently of the full image buffer": "pub fn parse_metadata(header: &[u8], file_len: u64)" in image,
    "metadata parser checks segment bounds and W^X": "file_end > file_len" in image and "WxViolation" in image,
    "kernel receives bounded user image pointer through a dedicated syscall": "SYS_SPAWN_IMAGE: u64 = 58" in syscall and "TreeReq::SpawnImage { ptr: a[0], len: len as u64" in syscall,
    "userland AppManager reads .fer bytes through VFS open/read/close": "sys::open(path, O_READ)" in app and "sys::read(fd as u64" in app and "sys::close(fd as u64)" in app,
    "AppManager checks FERAPP1 before asking the kernel to spawn": "FERAPP1\\0" in app and "sys::spawn_image(&bytes" in app,
    "kernel checks parent user memory before creating process": "c.user.check(a[0], len as u64, false)" in syscall,
    "kernel streams image segments from parent memory into child frames": "build_image_space_from_user" in kernel and "read_user_image_bytes" in process,
    "user image copy checks user mapping and address range": "if address < USER_BASE || end > USER_END" in process and "if !t.perm.user" in process,
    "dynamic image uses same independent process and capability checks": 'spawn_child_loaded(sched, slot, "fer-app"' in kernel and "tree::check_spawn(&parent, caps, mask)" in kernel,
    "controlled descendant termination syscall exists": "SYS_TERMINATE: u64 = 59" in syscall and "TreeReq::Terminate" in kernel,
    "kernel permits termination only by strict ancestor": "tree::is_ancestor(&nodes, caller, pid)" in kernel and "process_die(g, target, RunResult::Exited(code))" in kernel,
    "nxrt exposes dynamic image and terminate ABI": "SYS_SPAWN_IMAGE: u64 = 58" in abi and "SYS_TERMINATE: u64 = 59" in abi and "pub fn spawn_image" in sys and "pub fn terminate" in sys,
    # C27: os eventos da interface vão pela VOLTA do app (rodovia::avisar)
    "AppManager exposes IPC send to a running app endpoint": "pub fn send_to(&self, pid: u32, kind: u16, payload: &[u8])" in app and "rodovia::avisar(process.endpoint" in app,
    "VFS creates the default apps directory": 'for dir in ["/data", "/tmp", "/apps"]' in kernel,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items(): print(f"{'OK' if ok else 'FAIL'}: {name}")
print(f"{len(checks)-len(failed)}/{len(checks)} checks passed")
if failed: raise SystemExit(1)
