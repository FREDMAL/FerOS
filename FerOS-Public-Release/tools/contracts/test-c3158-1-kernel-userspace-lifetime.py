#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
kernel = (ROOT / "kernel/src/runtime/mod.rs").read_text()
start = kernel.index("fn spawn_child_user_image(")
end = kernel.index("/// Cria um processo isolado", start)
body = kernel[start:end]
checks = {
    "KernelFrames has a named mutable binding": "let mut frames = KernelFrames;" in body,
    "UserSpace borrows the named backend": "UserSpace::new(&mut frames, parent_root)" in body,
    "temporary KernelFrames borrow is absent": "UserSpace::new(&mut KernelFrames" not in body,
    "user-space validation and reads remain inside the borrow scope": "user.check(ptr, len, false)" in body and "user.read(ptr, &mut header[..header_len])" in body,
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(f"{'OK' if ok else 'FAIL'}: {name}")
print(f"{len(checks)-len(failed)}/{len(checks)} checks passed")
if failed:
    raise SystemExit(1)
