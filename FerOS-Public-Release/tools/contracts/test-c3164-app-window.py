#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
def read(p): return (root/p).read_text()
k=read('kernel/src/syscall/mod.rs'); kr=read('kernel/src/runtime/mod.rs'); shm=read('kernel/src/ipc/shm.rs')
proto=read('system/runtime/fer-rt/src/app_protocol.rs'); sys=read('system/runtime/fer-rt/src/sys.rs'); app=read('system/runtime/fer-rt/src/app.rs')
gui=read('apps/shell/src/main.rs'); ipc=read('apps/shell/src/ipc.rs'); shell=read('sdk/fer-core/src/shell.rs')
doc=read('docs/legacy/C3.164-JANELAS-APLICATIVOS-SUPERFICIES.md')
checks=[
 ('syscall de validação dedicada', 'SYS_APP_SURFACE_VALIDATE: u64 = 61' in k and 'app_surface_validate' in sys),
 ('kernel valida pai/filho e VA exato', 'p.parent == proc.pid' in kr and 'surface_pages_at(va, pid, proc.pid)' in kr),
 ('tabela exige os dois donos', 'c.owners.contains(&child) && c.owners.contains(&parent)' in shm),
 ('protocolo de publicação e frame', 'KIND_SURFACE: u16 = 0xA164' in proto and 'KIND_SURFACE_PRESENT: u16 = 0xA167' in proto),
 ('runtime publica e notifica quadros', 'publish_surface' in proto and 'present_surface' in proto),
 ('GUI valida antes de ler pixels', 'sys::app_surface_validate(pid, s.va, bytes)?' in gui),
 ('janela compõe pixels reais', 'draw_external_app_surface' in shell and 's.pixels[sy*s.width+sx]' in shell),
 ('atualização de quadro reutiliza o buffer do compositor', 'update_external_app_surface' in shell and 'shell.update_external_app_surface' in gui),
 ('entrada de toque e mouse encaminhada', 'forward_app_pointer(&mut app_manager, &mut shell)' in gui),
 ('teclado encaminhado', 'forward_app_key(&app_manager, code, pressed)' in gui),
 ('foco acompanha o ultimo app que apresentou quadro', 'activate_surface(proc.pid)' in gui and 'pub fn activate_surface' in app),
 ('IPC de surface chega ao broker', '0xA164 | 0xA167' in ipc),
 ('sem acesso DMA concedido ao app', 'não concede `CAP_DMA`' in doc.split('## Exemplo')[0]),
 ('limites documentados', '1280×1024' in doc and '4 MiB' in doc),
]
for name,ok in checks: print(('PASS' if ok else 'FAIL')+' '+name)
print(f'{sum(v for _,v in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(v for _,v in checks) else 1)
