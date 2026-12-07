#!/usr/bin/env python3
from pathlib import Path
import importlib.util, struct
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
win = (ROOT / 'sdk/fer-core/src/shell/win.rs').read_text()
image = (ROOT / 'kernel/src/proc/image.rs').read_text()
packer = (ROOT / 'tools/fer-pack/pack-image.py').read_text()
app = (ROOT / 'system/runtime/fer-rt/src/app.rs').read_text()
abi = (ROOT / 'system/runtime/fer-rt/src/abi.rs').read_text()
spec = importlib.util.spec_from_file_location('fer_packer', ROOT / 'tools/fer-pack/pack-image.py')
packer_mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packer_mod)
# ELF64 minimo com um unico segmento RX dentro da janela virtual suportada.
elf = bytearray(124)
elf[:4] = b'\x7fELF'; elf[4] = 2; elf[5] = 1; elf[6] = 1
struct.pack_into('<HHIQQQIHHH', elf, 16, 2, 0x3E, 1, packer_mod.IMG_BASE, 64, 0, 0, 64, 56, 1)
struct.pack_into('<IIQQQQQQ', elf, 64, 1, 5, 120, packer_mod.IMG_BASE, 0, 4, 4, 4096)
elf[120:124] = b'FER!'
fer_blob = packer_mod.pack(bytes(elf), 16, 8, True)
nx_blob = packer_mod.pack(bytes(elf), 16, 8, False)
checks = {
    'host packer emits the FERAPP1 signature on request': fer_blob[:8] == b'FERAPP1\0',
    'legacy NXIMG1 packaging remains backward compatible': nx_blob[:8] == b'NXIMG1\0\0',
    'close transition carries a dedicated close-from flag': 'close_from: bool' in win and 'close_from: true' in win,
    'foreground X slides current window into next open window': 'offset.animate_motion(-(self.w as f32), fluent::APP_LAUNCH)' in win and 'win_close(to)' in win,
    # C3.183: a pedido do usuario, "Fechar todos" deixou de ser a fila animada (uma janela por vez): some com tudo na hora
    'close-all closes everything at once (C3.183)': 'fn win_close_all_windows(' in win and 'self.win.wins.clear();' in win and 'self.win.close_all_pending = false;' in win,
    'window regression test covers one-at-a-time X close': 'x_closes_foreground_window_with_horizontal_handoff_then_closes_next_one' in win,
    '.fer executable has a stable FERAPP1 signature': 'FER_MAGIC: [u8; 8] = *b"FERAPP1\\0"' in image and 'FER_MAGIC = b"FERAPP1\\0"' in packer,
    'kernel image parser accepts legacy NXIMG and FER executable signatures': 'header[0..8] != MAGIC && header[0..8] != FER_MAGIC' in image,
    'ELF packer exposes .fer output mode': 'ap.add_argument("--fer"' in packer,
    'build emits .fer app artifacts': 'build/apps/fer-gui.fer' in (ROOT / 'tools/build/build-userland.sh').read_text(),
    'app runtime delegates process creation to kernel capability-checked spawn': 'sys::spawn(program, capabilities, send_mask)' in app and 'sys::caps()' in app,
    'app runtime tracks independent process ids and IPC endpoints': 'pub struct AppProcess' in app and 'pub endpoint: u32' in app and 'pub pid: u32' in app,
    'ABI already exposes kernel thread spawn and join': 'SYS_THREAD_SPAWN: u64 = 54' in abi and 'SYS_THREAD_JOIN: u64 = 56' in abi,
}
failed = [k for k, v in checks.items() if not v]
for k, v in checks.items(): print(f"{'OK' if v else 'FAIL'}: {k}")
print(f"{len(checks)-len(failed)}/{len(checks)} checks passed")
if failed: raise SystemExit(1)
