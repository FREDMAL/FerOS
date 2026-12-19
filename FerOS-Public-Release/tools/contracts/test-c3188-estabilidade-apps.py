#!/usr/bin/env python3
"""C3.188 — contratos estaticos da estabilidade dos apps separados: a superficie de um filho e devolvida, o processo
encerrado e esquecido (o endpoint reaproveitado nao confunde as mensagens), os apps ficam estacionados ao fechar a
janela, a fila de mensagens do kernel e maior, o Videos le aos pedacos (sem teto) e o Imagens decodifica numa thread.
Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
sysc, kern, ipc = rd("kernel/src/syscall/mod.rs"), rd("kernel/src/runtime/mod.rs"), rd("kernel/src/ipc/messages.rs")
nsys, gui, wr = rd("system/runtime/fer-rt/src/sys.rs"), rd("apps/shell/src/main.rs"), rd("sdk/fer-core/src/shell/webremote.rs")
vm, pm, sh, build = rd("apps/media-player/src/main.rs"), rd("apps/photos/src/main.rs"), rd("apps/shared/remote.rs"), rd("tools/build/build-userland.sh")
mkf = rd("Makefile")
checks = {
    "kernel: o pai larga a superficie de um filho (chamada 82, so CAP_FB, so na janela)": "pub const SYS_APP_SURFACE_RELEASE: u64 = 82;" in sysc and "c3188_only_the_parent_with_the_screen_releases_an_app_surface_and_only_inside_the_window" in sysc and "SysResult::AppSurfaceRelease { va } =>" in kern and "drop_owner(&mut frames, va, proc.pid, proc.root)" in kern,
    "kernel: fila de mensagens de 32": "pub const QUEUE_CAPACITY: usize = IDA_CAPACITY;" in ipc and "pub const IDA_CAP: usize = 32;" in rd("sdk/fer-abi/src/rodovia.rs"),  # C27: a ida mantém 32; a volta tem 64
    "nxrt: app_surface_release e lseek": "pub fn app_surface_release(va: u64) -> i64" in nsys and "pub fn lseek(fd: u64, off: i64, whence: u64) -> i64" in nsys,
    "GUI: todo filho encerrado e esquecido e a superficie devolvida": "fn end_child(apps: &mut fer_rt::app::AppManager, pid: u32, code: u8)" in gui and "apps.forget(pid);" in gui and gui.count("end_child(") >= 9 and "let _ = app_manager.terminate(pid" not in gui,
    "GUI: o fim pedido pelo proprio app tambem devolve a superficie": "app_manager.forget(proc.pid);\n                                    if let Some(va) = va { release_surface(proc.pid, va); }" in gui,
    "apps estacionados 10 min ao fechar a janela (reabrir nao cria outro processo)": "pub(super) const PARK_MAX: f32 = 600.0;" in wr and "if now - since >= PARK_MAX {" in wr and "reabrir não cria outro processo" in wr,
    "Videos: arquivo do sistema aos pedacos com lseek (sem teto de 160 MB)": "struct KernelSrc" in vm and "sys::lseek(self.fd, start as i64, 0)" in vm and "MAX_KERNEL_PROBE" not in vm,
    "Videos: responde ao pulso durante capas longas": "pub fn keepalive(&mut self)" in sh and "self.rpc.keepalive();" in vm,
    "Imagens: decodifica numa thread, com volta ao laco se nao houver thread; ate 96 MB": "fer_rt::thread::spawn_with_stack(256 * 1024" in pm and "run_job();" in pm and "MAX_IMAGE_FILE: u64 = 96 * 1024 * 1024" in pm,
    "heaps: Arquivos 64 MiB, Videos 192 MiB": "files.nximg \\\n  --heap-pages 16384" in build and "vids.nximg \\\n  --heap-pages 49152" in build,
    "Makefile roda este contrato": "test-c3188-estabilidade-apps.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
