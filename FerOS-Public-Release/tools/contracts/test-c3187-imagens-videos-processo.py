#!/usr/bin/env python3
"""C3.187 — contratos estaticos: Imagens (decodificar JPEG/PNG) e a biblioteca do Videos (varrer, ler cabecalhos, fazer
capas) em processos proprios; o player de video continua na interface; pendrives pela caixa de correio; pedidos de
controle conferidos. Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
proto, wp = rd("sdk/fer-core/src/filesproto.rs"), rd("sdk/fer-core/src/webproto.rs")
mr, pa, va = rd("sdk/fer-core/src/shell/mediaremote.rs"), rd("sdk/fer-core/src/shell/photosapp.rs"), rd("sdk/fer-core/src/shell/vidsapp.rs")
ph, vd, win = rd("sdk/fer-core/src/shell/photos.rs"), rd("sdk/fer-core/src/shell/vids.rs"), rd("sdk/fer-core/src/shell/win.rs")
pmain, vmain, shared = rd("apps/photos/src/main.rs"), rd("apps/media-player/src/main.rs"), rd("apps/shared/remote.rs")
gui, host, jobs = rd("apps/shell/src/main.rs"), rd("apps/shell/src/fileshost.rs"), rd("apps/shell/src/jobs.rs")
kern, kmain, grub = rd("kernel/src/runtime/mod.rs"), rd("kernel/src/init/mod.rs"), rd("boot/x86_64/grub/grub.cfg")
build, iso, ws, mkf = rd("tools/build/build-userland.sh"), rd("tools/build/build-iso.sh"), rd("Cargo.toml"), rd("Makefile")
checks = {
    "protocolo: leitura com deslocamento (so pendrive) e pedidos de controle": "ReadAt { path: String, off: u64, len: u32 }" in proto and "Ctl { code: u32" in proto and "15 => Op::ReadAt { path: usb_path(d)?" in proto and "K_EVENT: u16 = 0xA178" in wp,
    "Imagens: a interface nao decodifica; guarda o pedido e avisa o processo": "if self.photos_remote() { self.photos_open_remote(path, sib, from); return; }" in ph and "EV_OPEN_PENDING" in mr,
    "Imagens: papel de parede em pedacos, em ordem e com tamanho conferido": "if a0 as usize != b.len() || b.len() + data.len() > WALL_MAX" in mr and "b.len() != w * h * 4" in mr and "fn send_wallpaper(" in pmain,
    "Imagens: o processo decodifica JPEG e PNG (mesmos limites)": "jpegcore::decode(&bytes" in pmain and "decode_png_fit" in pmain and ("MAX_IMAGE_FILE: u64 = 48 * 1024 * 1024" in pmain or "MAX_IMAGE_FILE: u64 = 96 * 1024 * 1024" in pmain),  # C3.188: 96 MB
    "Videos: a interface nao varre, nao faz capas e nao grava o videos.cfg": "if self.vids_remote() { self.vids.scan_req = false; return false; }" in vd and "self.vids.player || self.vids_remote()" in vd and "if self.vids_remote() { self.vids.cfg_dirty = false; return None; }" in vd,
    "Videos: tocar vira pedido; o player e da interface": "code: crate::filesproto::CTL_PLAY" in vd and "(RemoteApp::Videos, fp::CTL_PLAY)" in mr and "self.vids_play_here(path);" in vd,
    "Videos: anterior/proximo/estrela do player decididos pelo processo": "EV_VIDS_STEP, -1" in vd and "EV_VIDS_FAV, 0" in vd and "wp::EV_VIDS_STEP =>" in va,
    "Videos: varredura, cabecalhos e capas no processo (pendrive aos pedacos)": "fn probe(" in vmain and "fn poster(" in vmain and "Op::ReadAt { path: self.path.into()" in vmain and "if visible && !rpc.busy() { lib.service(" in vmain,
    "janela: biblioteca remota so fora do player": "app == AppId::Videos && vd.remote.on && !vd.player" in win and "app == AppId::Gallery && ph.remote.on" in win,
    "codigo comum dos processos (partida, caixa, leitura)": "pub fn boot<A>(" in shared and "pub struct Rpc<A>" in shared and '#[path = "../../shared/remote.rs"]' in pmain and '#[path = "../../shared/remote.rs"]' in vmain,
    "GUI: atende Imagens e Videos pela mesma caixa; controle so para eles": "pub enum Who { Files, Media(" in host and "Who::Files => reply(-fp::EINVAL" in host and "Op::ReadAt { path, off, len } =>" in host and "FilesFs { seq: u32, open: bool, host: u8, gen: u32 }" in jobs,
    "GUI lanca (modulo ou pacote) sem tela/toque/PCI/DMA e volta ao de dentro": "const MEDIA_CAPS: u32 = 1 | 2 | (1 << 10);" in gui and "app_manager.launch(prog, MEDIA_CAPS, mask)" in gui and "shell.remote_reopen_inside(app);" in gui and "/downloads/imagens.cfg" in gui,
    "kernel: programas 22 e 23 (modulos photos e vids)": "pub const PROG_PHOTOS: u32 = 22;" in kern and "pub const PROG_VIDS: u32 = 23;" in kern and '("photos", runtime::set_photos_image' in kmain and grub.count("module2 /boot/photos.nximg photos") >= 6 and grub.count("module2 /boot/vids.nximg vids") >= 6,
    "build e ISO levam os dois": "-p photos-app -p vids-app" in build and "build/photos.nximg" in build and "build/vids.nximg" in build and ("for m in photos vids" in iso or "for m in disk gui net media web files wifidiag photos vids" in iso) and all(m in ws for m in ('"apps/photos"', '"apps/media-player"')),
    "testes de ponta a ponta": "c3187_images_open_in_the_process_and_the_wallpaper_comes_back_in_pieces" in pa and "c3187_the_library_runs_in_the_process_and_the_player_stays_in_the_interface" in va,
    "Makefile roda este contrato": "test-c3187-imagens-videos-processo.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
