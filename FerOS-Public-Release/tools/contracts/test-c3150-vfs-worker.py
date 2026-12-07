#!/usr/bin/env python3
"""C3.150: contratos estaticos do worker VFS, pausa de slots e release da BKL."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
Q = (ROOT / "kernel/src/fs/vfs/async_io.rs").read_text()
K = (ROOT / "kernel/src/runtime/mod.rs").read_text()
S = (ROOT / "kernel/src/sched/engine.rs").read_text()
DOC = (ROOT / "docs/legacy/kernel/ARCHITECTURE-C3.md").read_text()
MAKE = (ROOT / "Makefile").read_text()
NXRT = (ROOT / "system/runtime/fer-rt/src/thread.rs").read_text()
GUI = (ROOT / "apps/shell/src/main.rs").read_text()
ATH = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
CORE_SHELL = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
checks = {
    "VFS work queue is bounded and stores syscall args, not user pointers": "VfsWorkQueue<const N: usize>" in Q and "pub args: [u64; 6]" in Q and "pub slot: usize" in Q,
    "work queue has peek/pop FIFO API and wrap tests": "pub fn peek" in Q and "pub fn pop" in Q and "c3150_vfs_work_queue_wraps" in Q,
    "RAW_FS submits and blocks the originating slot": "VFS_WORK.get()" in K and "block_on_wait_queue(i, crate::fs::vfs::async_io::WORK_QUEUE_ID)" in K and "break RAW_BLOCKED" in K,
    "queue saturation returns EAGAIN rather than doing synchronous fallback": "(-11i64) as u64" in K and "Fila cheia" in K,
    "scheduler worker consumes one VFS syscall per step": "fn vfs_worker_step()" in K and "if vfs_worker_step() { return Step::Ran; }" in K,
    "worker protects NextFS with single active owner": "VFS_WORKER_ACTIVE.compare_exchange" in K and "VFS_ACTIVE_OWNER_SLOT" in K,
    "BKL is released around Ring 3 driver execution": "let lock_depth = BKL.release_all(me);" in K and "BKL.restore(me, lock_depth);" in K,
    "BKL is also released while waiting for ATA IRQ": "let wait_depth = BKL.release_all(cpu);" in K and "BKL.restore(cpu, wait_depth);" in K,
    "process slots are paused without losing their prior scheduler state": "pub fn pause_slots" in S and "pub fn resume_slots" in S and "c3150_paused_slots_keep_state" in S,
    "scheduler excludes paused slots from dispatch and wake deadlines": "self.is_paused(i)" in S and "paused_waiting" in S,
    "process death during worker borrow is deferred and applied after return": "VFS_DEFERRED_KILL_PENDING" in K and "process_die(g, m, RunResult::from_raw(raw))" in K,
    "stale queue entries cannot wake a reaped/reused process slot": "pub owner_pid: u32" in Q and "pub thread_id: u32" in Q and "candidate_matches" in K and "let same_client = unsafe" in K,
    "Process borrow is ended before dispatch can release the BKL": "core::mem::take(&mut p.fds)" in K and "(*proc_ptr).fds = fds" in K,
    "non-FS syscalls do not alias the global VFS while worker is active": "pub vfs: *mut Vfs<'v>" in (ROOT / "kernel/src/syscall/mod.rs").read_text() and "if crate::syscall::is_fs_call(nr) { vfs() as *mut _ } else { core::ptr::null_mut() }" in K,
    "C3.150 architecture limits are documented": "C3.150 — VFS worker" in DOC and "canal ATA\nprimário" in DOC,
    "contract is part of make test suite": "test-c3150-vfs-worker.py" in MAKE,
    "nxrt function cast uses a function pointer": "nx_thread_start as *const () as usize as u64" in NXRT and "nx_thread_start as usize as u64" not in NXRT,
    "unused touch/FPS diagnostics were removed from the GUI loop": all(name not in GUI for name in ("n_down", "n_up", "last_ev", "fps_shown", "last_render_ms", "last_pres_ms")),
    "manual PCI/DMAR audits are intentionally marked": "#[allow(dead_code)] // Auditoria manual somente leitura" in ATH,
    "obsolete Drawer drag variant is removed": "Drag::Drawer" not in CORE_SHELL and "Drawer { y0" not in CORE_SHELL,
    "io declares the completion module": "pub mod irq_completion;" in (ROOT / "kernel/src/io/mod.rs").read_text(),
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(("PASS " if ok else "FAIL ") + name)
print(f"C3.150: {len(checks)-len(failed)}/{len(checks)} checks passed")
raise SystemExit(1 if failed else 0)
