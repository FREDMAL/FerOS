#!/usr/bin/env python3
"""C3.106: contratos do JavaScript no navegador (sem QEMU).

1. O enxugador mantém o JavaScript clássico (com teto) e o `net-svc` baixa scripts externos no modo MODE_SCRIPT.
2. A GUI lê o corpo do script e o shell o entrega ao motor; o console vai para /downloads/js-console.txt.
3. Todo código de página roda na pilha grande (`on_big_stack`) e com teto de passos por fase.
"""
import os, re, sys
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
def rd(p): return open(os.path.join(ROOT, p), encoding="utf-8").read()
slim, lib, svc, gui = rd("system/runtime/netcore/src/slim.rs"), rd("system/runtime/netcore/src/lib.rs"), rd("system/services/net-svc/src/main.rs"), rd("apps/shell/src/main.rs")
js, page, ws = rd("sdk/fer-core/src/shell/browser/js.rs"), rd("system/runtime/web-engine/jscore/src/page.rs"), rd("Cargo.toml")
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg)
    if not ok: fails.append(msg)

check('b"script"' not in re.search(r"const DROP: \[&\[u8\]; \d+\] = \[(.*?)\];", slim).group(1) and "pub const MAX_JS: usize" in slim, "enxugador mantém <script> (com MAX_JS)")
check("pub const MODE_SCRIPT: u8 = 3;" in lib and "MAX_SCRIPT_BODY" in lib, "protocolo tem MODE_SCRIPT e MAX_SCRIPT_BODY")
check("MODE_SCRIPT => MAX_SCRIPT_BODY" in svc and "cache_path(self.id)" in svc, "net-svc grava o script no arquivo do pedido, com teto")
check("shell.net_body_cap(&d)" in gui and "np::cache_path(d.id)" in gui and '"/downloads/js-console.txt"' in gui, "GUI lê a resposta do pedido e grava o console")
check('"system/runtime/web-engine/jscore"' in ws and "np::MODE_SCRIPT" in js, "jscore no workspace e ligado ao navegador")
calls = re.findall(r"js\.page\.(run|click|press|submit|typed|tick|html|script_loaded)\(", js)
wrapped = re.findall(r"big\(\|\| (?:Page::new|js\.page\.(?:run|click|press|submit|typed|tick|html|script_loaded))\(", js)
check(len(calls) > 0 and len(calls) == len(wrapped) - js.count("big(|| Page::new("), "todo código de página roda na pilha grande")
check(all(k in page for k in ("LOAD_STEPS", "EVENT_STEPS", "TIMER_STEPS")) and "fn phase(" in page, "teto de passos por fase")
print("FALHAS:" if fails else "C3.106 JavaScript: tudo ok", *fails, sep="\n  ")
sys.exit(1 if fails else 0)
