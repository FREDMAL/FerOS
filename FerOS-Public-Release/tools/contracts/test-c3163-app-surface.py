#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
k = (root/'kernel/src/syscall/mod.rs').read_text()
t = (root/'kernel/src/proc/tree.rs').read_text()
kr = (root/'kernel/src/runtime/mod.rs').read_text()
a = (root/'system/runtime/fer-rt/src/abi.rs').read_text()
s = (root/'system/runtime/fer-rt/src/sys.rs').read_text()
g = (root/'apps/shell/src/main.rs').read_text()
d = (root/'docs/legacy/C3.163-SUPERFICIE-GRAFICA-SEGURA.md').read_text()
b = (root/'kernel/src/init/mod.rs').read_text()
u = (root/'kernel/src/syscall/user.S').read_text()
checks = [
 ('syscall 60 definida', 'SYS_APP_SURFACE_ALLOC: u64 = 60' in k and 'SYS_APP_SURFACE_ALLOC: u64 = 60' in a),
 ('capability dedicada', 'CAP_APP_SURFACE: u32 = 1 << 10' in k and ('CAP_APP_SURFACE: u64 = 1 << 10' in a or 'CAP_APP_SURFACE: u64 = fer_abi::syscall::CAP_APP_SURFACE as u64' in a)),
 # C3.184: limites ampliados para 2048x2048 / 16 MiB (navegador em processo proprio em tela cheia)
 ('limites de dimensao', 'width > 2048 || height > 2048' in k),
 ('limite 16 MiB', 'bytes > 16 * 1024 * 1024' in k),
 ('delegacao restrita na arvore', 'CAP_APP_SURFACE' in t and 'CAP_MASK' in t),
 ('mapeamento somente no pai com CAP_FB', 'p.caps & CAP_FB != 0' in kr and '[(proc.pid, proc.root), pp]' in kr),
 ('sem exposicao do endereco fisico', 'physical_never_exposed' in kr and 'CAP_DMA' in d),
 ('runtime API', 'app_surface_alloc(width: u32, height: u32)' in s),
 ('GUI delega capability do app', 'launch_discovered(&app, (1 << 1) | (1 << 10), fer_rt::app_protocol::TO_PARENT)' in g),
 ('Root Manager recebe capability para delegar', 'CAP_BOOTMAP | CAP_APP_SURFACE' in b and ('mov $1983, %esi' in u or 'mov $4031, %esi' in u or 'mov $12223, %esi' in u)),  # C17: + CAP_BLOCK (2048)
 ('limite de integracao documentado', 'Ainda não conecta o buffer ao compositor' in d),
]
for name, ok in checks: print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _,ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _,ok in checks) else 1)
