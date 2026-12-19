#!/usr/bin/env python3
"""C3.107: contratos da rede em paralelo, do fetch/XHR e da rolagem do navegador (sem QEMU).

1. O net-svc não bloqueia num pedido: cada pedido é um `Job` que avança a cada volta, até MAX_PARALLEL juntos, cada um
   gravando a resposta no seu arquivo (`cache_path(id)`).
2. fetch/XMLHttpRequest das páginas viram pedidos MODE_FETCH (método, tipo e corpo; corpo por arquivo).
3. O navegador rola pelo dedo (com arremesso) e por uma barra lateral; recarrega abas com erro ao abrir/quando a rede volta.
"""
import os, re, sys
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
def rd(p): return open(os.path.join(ROOT, p), encoding="utf-8").read()
svc, lib, gui = rd("system/services/net-svc/src/main.rs"), rd("system/runtime/netcore/src/lib.rs"), rd("apps/shell/src/main.rs")
br, js, pre = rd("sdk/fer-core/src/shell/browser.rs"), rd("sdk/fer-core/src/shell/browser/js.rs"), rd("system/runtime/web-engine/jscore/src/prelude.js")
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg)
    if not ok: fails.append(msg)

check("fn fetch(st: &mut Stack" not in svc and "struct Job {" in svc and "fn step(&mut self, st: &mut Stack" in svc, "net-svc sem GET bloqueante: pedidos são máquinas de estado")
check("self.run.len() < MAX_PARALLEL" in svc and "pub const MAX_PARALLEL: usize" in lib, "vários pedidos ao mesmo tempo (MAX_PARALLEL)")
# C22.9: com pedidos andando o laço só dorme (1 ms) quando a rede está quieta há várias rodadas (antes girava a 98%)
check("jobs.queue.push((req, from))" in svc and ("sleep_ms(if jobs.busy() { 0 }" in svc or "sleep_ms(if jobs.busy() { if quiet { 1 } else { 0 } }" in svc), "K_REQ entra na fila sem esperar; o laço não dorme com pedidos andando (só 1 ms com a rede quieta)")
check("pub const MODE_FETCH: u8 = 4;" in lib and "FetchSpec::decode" in svc and "body_path(req.id)" in svc and "build_request_ex" in svc, "MODE_FETCH com método, tipo e corpo")
check("np::body_path(r.id)" in gui and "np::cache_path(d.id)" in gui and "sys::unlink(&p)" in gui, "GUI grava o corpo do fetch e apaga a resposta depois de ler")
check("inflight: Vec<(u32, u8)>" in br and "fn has_slot" in br and "fetch_q" in js, "navegador com vários pedidos em andamento e fila de fetch")
check("g.fetch = function fetch" in pre and "class XMLHttpRequest" in pre and "__fer_request" in pre, "fetch e XMLHttpRequest sobre o pedido nativo")
check("fn browser_press" in br and "fn browser_fling" in br and "fn scrollbar(" in br and "BDrag::Bar" in br, "rolagem por arraste, arremesso e barra lateral")
check("fn reload_if_missing" in br and "fn reload_if_net_error" in br, "recarrega abas com erro ao abrir e quando a rede volta")
km, mb = rd("kernel/src/init/mod.rs"), rd("kernel/src/boot/mbinfo.rs")
m = re.search(r"const MAX_MODULE: u32 = (\d+) << 20;\n    let Some\(fb\)", km)
check(m is not None and int(m.group(1)) >= 64, "kernel aceita a imagem da GUI de mais de 24 MiB (C3.107.1)")
gui_elf = os.path.join(ROOT, "target/x86_64-fer-user/userland/fer-gui")
if m and os.path.exists(gui_elf):
    check(os.path.getsize(gui_elf) < int(m.group(1)) << 20, "imagem da GUI compilada cabe no teto do kernel")
check("if !invalid && tags == 0 && !efi_boot { return Some(0); }" in mb, "boot por BIOS não cai no pool de reserva de 48 MiB")
# C3.107.2: o teto do MODULO nao bastava: o kernel tambem limita as paginas CARREGADAS da imagem (image::parse)
im, pk, abi = rd("kernel/src/proc/image.rs"), rd("tools/fer-pack/pack-image.py"), rd("system/runtime/fer-rt/src/abi.rs")
mi = re.search(r"pub const MAX_IMAGE_PAGES: u64 = ([\d_]+);", im)
max_pages = int(mi.group(1).replace("_", "")) if mi else 0
check(max_pages >= 16384 and f"MAX_IMAGE_PAGES = {max_pages}" in pk, "teto de paginas carregadas >= 64 MiB e igual no kernel e no pack-image.py (C3.107.2)")
def pt_load_pages(path):
    import struct
    e = open(path, "rb").read()
    phoff, = struct.unpack_from("<Q", e, 32); phentsize, phnum = struct.unpack_from("<HH", e, 54)
    tot = 0
    for i in range(phnum):
        t, _f, _o, _v, _p, _fs, ms, _a = struct.unpack_from("<IIQQQQQQ", e, phoff + i * phentsize)
        if t == 1 and ms: tot += (ms + 4095) // 4096
    return tot
if os.path.exists(gui_elf):
    pg = pt_load_pages(gui_elf)
    check(pg <= max_pages, f"a GUI compilada carrega {pg} paginas, dentro do teto do kernel ({max_pages})")
check("HEAP_BASE: u64 = USER_BASE + 0x8000_0000" in im and "HEAP_BASE: u64 = USER_BASE + 0x8000_0000" in abi
      and "DMA antes do heap" in im and "o heap maximo cabe no espaco do usuario" in im,
      "heap de 512 MiB depois do framebuffer, das BARs, da pilha e do DMA (verificado em tempo de compilacao)")
check("imagem 'gui' recusada pelo kernel" in km, "o log diz por que a GUI nao abriu (imagem recusada)")
print("FALHAS:" if fails else "C3.107 rede/fetch/rolagem: tudo ok", *fails, sep="\n  ")
sys.exit(1 if fails else 0)
