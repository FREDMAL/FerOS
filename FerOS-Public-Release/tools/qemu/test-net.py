#!/usr/bin/env python3
"""Teste de ponta a ponta da REDE no QEMU: o navegador (Fer) pede paginas http:// a um servidor REAL na maquina
hospedeira (10.0.2.2 no ponto de vista do convidado), pelo caminho completo: navegador -> IPC -> net-svc -> smoltcp ->
driver e1000 (DMA) -> slirp do QEMU -> servidor.  Confere o log serial, o log do servidor, o conteudo gravado no disco
e as capturas de tela.   Uso: tools/qemu/test-net.py [ISO]   (saida: build/net-shots/*.png)
"""
import os, socket, struct, subprocess, sys, threading, time, zlib, http.server, socketserver, tempfile, re

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
# C31: `--modulos` = so a pagina com modulos ES (o resto do teste antigo ainda espera o registro do navegador de antes da C3.184)
ONLY_MOD = "--modulos" in sys.argv
_args = [a for a in sys.argv[1:] if not a.startswith("--")]
ISO = _args[0] if _args else "build/feros-v0.25.0.iso"
LOG, SOCK, SHOTS, DISK = "build/net-test.log", "build/net-mon.sock", "build/net-shots", "build/net-test.img"
os.makedirs(SHOTS, exist_ok=True)
fails = []
# Observacao: o pedido 1 e o da pagina inicial (https://www.google.com.br), recusado no net-svc por falta de RDRAND no qemu64.

def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg)
    if not ok: fails.append(msg)

# ---------------------------------------------------------------- servidor HTTP real
WWW = tempfile.mkdtemp(prefix="fer-www-")
def put(name, data): open(os.path.join(WWW, name), "wb").write(data)
PAGE = ("<!DOCTYPE html><html><head><title>Pagina de teste Fer</title><style>p{color:red}</style></head><body>"
        "<h1>Ola do servidor</h1><p>Esta pagina veio por <b>HTTP</b> pela placa e1000 do Fer &amp; foi mostrada como texto.</p>"
        "<h2>Lista</h2><ul><li>primeiro item</li><li>segundo item</li></ul><script>alert(1)</script><p>Fim da pagina.</p></body></html>")
put("pagina.html", PAGE.encode())
put("alvo.html", b"<html><head><title>Alvo</title></head><body><h1>Cheguei pelo redirecionamento</h1></body></html>")
put("nota.txt", b"linha um\nlinha dois\n")
DADOS = os.urandom(20000)
put("dados.bin", DADOS)
GRANDE = os.urandom(3 * 1024 * 1024 + 123)
put("grande.bin", GRANDE)
put("enorme.bin", os.urandom(5 * 1024 * 1024))
# imagens (PNG vermelho opaco, JPEG azul) e uma pagina que as usa
from PIL import Image as _Img
_Img.new("RGB", (160, 90), (230, 30, 30)).save(os.path.join(WWW, "vermelho.png"))
_Img.new("RGB", (160, 90), (30, 60, 230)).save(os.path.join(WWW, "azul.jpg"), quality=92)
# conteudo MAIOR QUE 2 KiB (o /tmp e um ramfs de 2 KiB por arquivo; por isso a rede usa /cache no NextFS)
put("grande.html", ("<html><head><title>Grande</title></head><body><h1>Pagina grande</h1>" + "".join(f"<p>Paragrafo {i}: texto de enchimento para passar de 60 KiB e provar que paginas reais cabem no arquivo temporario.</p>" for i in range(520)) + "</body></html>").encode())
import random as _r
_r.seed(7)
_n = _Img.new("RGB", (90, 90)); _n.putdata([(_r.randrange(256), _r.randrange(256), _r.randrange(256)) for _ in range(90 * 90)]); _n.save(os.path.join(WWW, "ruido.png"))
put("ruido.html", b"<html><body><h1>Ruido</h1><p><img src=ruido.png alt=ruido></p></body></html>")
put("fotos.html", b"<html><head><title>Fotos</title></head><body><h1>Fotos</h1><p><img src=vermelho.png alt=vermelho> <img src=azul.jpg alt=azul> <img src=sumiu.png alt=sumiu></p><p>fim</p></body></html>")
# C31: modulos ES de verdade pela rede: um <script type=module src> e um embutido; cada um importa outro arquivo, e o
# ultimo manda um fetch com o resultado (BigInt, Intl e DataView no caminho): o servidor ve /fim?... se tudo rodou
put("modulos.html", b"<html><head><title>Modulos</title></head><body><h1 id=t>esperando</h1>"
    b"<script>const _ce = console.error; console.error = function (m) { fetch('/console?' + encodeURIComponent(String(m))); };</script>"
    b"<script nomodule>fetch('/nomodule-nao-devia')</script>"
    b"<script type=module src=app.js></script>"
    b"<script type=module>import { fat } from './lib.js'; import { marca } from './app.js'; "
    b"const dv = new DataView(new ArrayBuffer(4)); dv.setUint16(0, 513); "
    b"const r = [String(fat(25n)), new Intl.NumberFormat('pt-BR').format(1234.5), dv.getUint8(1), marca].join('_'); "
    b"document.getElementById('t').textContent = 'MODULOS ' + r; fetch('/fim?' + encodeURIComponent(r));</script></body></html>")
put("app.js", b"import { dobro } from './dep.js'; export const marca = dobro(21);")
put("dep.js", b"export const dobro = (x) => x * 2;")
put("lib.js", b"export function fat(n) { return n <= 1n ? 1n : n * fat(n - 1n); }")
requests = []
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k): super().__init__(*a, directory=WWW, **k)
    def do_GET(self):
        requests.append(self.path)
        if self.path == "/ir":
            self.send_response(302); self.send_header("Location", "/alvo.html"); self.end_headers(); return
        return super().do_GET()
    def log_message(self, *a): pass
socketserver.TCPServer.allow_reuse_address = True
srv = http.server.ThreadingHTTPServer(("0.0.0.0", 0), H)
PORT = srv.server_address[1]
threading.Thread(target=srv.serve_forever, daemon=True).start()
BASE = f"http://10.0.2.2:{PORT}"

# ---------------------------------------------------------------- QEMU
def read_ppm(path):
    d = open(path, "rb").read()
    _, dims, _, px = d.split(b"\n", 3)
    w, h = map(int, dims.split()); return w, h, px
def write_png(path, w, h, px):
    raw = b"".join(b"\0" + px[y * w * 3:(y + 1) * w * 3] for y in range(h))
    def ch(t, c): return struct.pack(">I", len(c)) + t + c + struct.pack(">I", zlib.crc32(t + c) & 0xFFFFFFFF)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw, 6)) + ch(b"IEND", b""))
def lit_ratio(px, w, box):
    x0, y0, x1, y1 = box; n = lit = 0
    for y in range(y0, y1, 2):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 2):
            n += 1
            if max(row[x * 3:x * 3 + 3]) > 150: lit += 1
    return lit / n
def dark_ratio(px, w, box):
    x0, y0, x1, y1 = box; n = dk = 0
    for y in range(y0, y1, 2):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 2):
            n += 1
            if max(row[x * 3:x * 3 + 3]) < 110: dk += 1
    return dk / n
def diff_ratio(a, b):
    n = len(a) // 3; step = 7
    return sum(1 for i in range(0, n, step) if a[i * 3:i * 3 + 3] != b[i * 3:i * 3 + 3]) / (n / step)

for f in (LOG, SOCK): 
    if os.path.exists(f): os.remove(f)
subprocess.run(["truncate", "-s", "16M", DISK], check=True)
if os.path.exists(DISK): open(DISK, "wb").close(); subprocess.run(["truncate", "-s", "16M", DISK], check=True)
qemu = subprocess.Popen(["qemu-system-x86_64", "-machine", "pc", "-cpu", "qemu64", "-m", os.environ.get("FER_QEMU_MEM", "1024M"), "-smp", os.environ.get("FER_QEMU_SMP", "1"),
    "-drive", f"file={DISK},format=raw,if=ide,index=0", "-cdrom", ISO, "-boot", "d", "-vga", "std", "-display", "none",
    "-serial", f"file:{LOG}", "-no-reboot", "-no-shutdown", "-nic", "user,model=e1000", "-monitor", f"unix:{SOCK},server,nowait"],
    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
sock = None
def log(): return open(LOG, errors="replace").read() if os.path.exists(LOG) else ""
def wait_for(pat, t=60, after=0):
    end = time.time() + t
    while time.time() < end:
        if pat in log()[after:]: return True
        if qemu.poll() is not None: return pat in log()[after:]
        time.sleep(0.3)
    return False
def mon(cmd, wait=0.2):
    sock.sendall(cmd.encode() + b"\n"); time.sleep(wait)
    try: return sock.recv(65536).decode(errors="replace")
    except OSError: return ""
def shot(name):
    p = f"{SHOTS}/{name}.ppm"; mon(f"screendump {p}", 1.0)
    w, h, px = read_ppm(p); write_png(f"{SHOTS}/{name}.png", w, h, px); os.remove(p); return w, h, px
KEYS = {":": "shift-semicolon", "/": "slash", ".": "dot", "-": "minus", "_": "shift-minus", " ": "spc"}
def type_text(t):
    for c in t:
        mon("sendkey " + KEYS.get(c, c), 0.12)
def navigate(url, after_pat, t=40):
    n0 = len(log())
    type_text(url); mon("sendkey ret", 0.3)
    return wait_for(after_pat, t, n0)

try:
    print("== boot")
    check(wait_for("[fer] primeiro quadro", 180), "o Fer desenhou o primeiro quadro")
    sock = socket.socket(socket.AF_UNIX); sock.connect(SOCK); sock.settimeout(5)
    check(wait_for("[net] e1000 pronto", 30), "net-svc achou a e1000 (PCI), mapeou a BAR0 e ligou o DMA")
    check(wait_for("[net] DHCP: ip 10.0.2.15", 40), "DHCP respondeu: 10.0.2.15 (pilha TCP/IP + DMA funcionando)")
    check(wait_for("[net] rede pronta", 10), "rede pronta")
    time.sleep(2)
    n0 = len(log()); mon("sendkey ret", 1.0)
    check(wait_for("tela: home", 20, n0), "Enter -> home")
    time.sleep(1.5)
    for k in "navegador": mon(f"sendkey {k}", 0.2)
    time.sleep(0.8); mon("sendkey ret", 3.0)
    w, h, base = shot("n0_navegador_https")
    check(lit_ratio(base, w, (150, 130, 900, 400)) > 0.001, "navegador aberto; a pagina inicial (https) explica que nao ha TLS")
    check(requests == [], "nenhuma requisicao saiu para https://www.google.com.br (recusado antes da rede)")

    if not ONLY_MOD:
        print("== pagina HTML")
        check(navigate(f"{BASE}/pagina.html", "pedido 2 -> status 200"), "pedido concluido com status 200")
        time.sleep(1.0)
        w, h, pg = shot("n1_pagina_html")
        check("/pagina.html" in requests, "o servidor recebeu GET /pagina.html")
        check(diff_ratio(base, pg) > 0.01, "a tela mudou para a pagina")
        check(lit_ratio(pg, w, (150, 130, 800, 310)) > 0.7, "a pagina e desenhada sobre papel claro")
        check(dark_ratio(pg, w, (150, 130, 800, 310)) > 0.01, "ha texto escuro sobre o papel")
        check("erro 0" in log().split("pedido 2 ->")[1].split("\n")[0], "sem erro de rede")

        print("== redirecionamento")
        check(navigate(f"{BASE}/ir", "pedido 3 -> status 200"), "GET /ir -> 302 -> /alvo.html -> 200")
        check(requests[-2:] == ["/ir", "/alvo.html"], f"o servidor viu os dois passos ({requests[-2:]})")
        w, h, rd = shot("n2_redirecionado")

        print("== texto puro")
        check(navigate(f"{BASE}/nota.txt", "pedido 4 -> status 200"), "GET /nota.txt")

        print("== erro 404 e porta fechada")
        check(navigate(f"{BASE}/nao-existe", "pedido 5 -> status 404"), "404 chega ao navegador")
        check(navigate("http://10.0.2.2:9/", "pedido 6 ->", 60), "porta fechada: erro, sem travar")
        check("pedido 6 -> status 0 erro 103" in log() or "pedido 6 -> status 0 erro 104" in log(), "erro de conexao (recusada/tempo esgotado) reportado")
        w, h, er = shot("n3_erro")

        print("== download (binario) para /downloads")
        check(navigate(f"{BASE}/dados.bin", "pedido 7 ->", 60), "GET /dados.bin")
        check("pedido 7 -> status 200 erro 0 tamanho 20000 nome 'dados.bin'" in log(), "conteudo nao-texto foi salvo como download: dados.bin, 20000 bytes")
        w, h, dl = shot("n4_download")
        time.sleep(1.0)
        disk = open(DISK, "rb").read()
        check(DADOS[5000:5512] in disk and DADOS[15000:15512] in disk, "os bytes do arquivo estao no disco (NextFS), identicos ao do servidor")

        print("== download grande (3 MiB: antes do NextFS novo era cortado em 512 KiB)")
        check(navigate(f"{BASE}/grande.bin", "pedido 8 ->", 240), "GET /grande.bin (3 MiB)")
        m = re.search(r"pedido 8 -> status (\d+) erro (\d+) tamanho (\d+) nome '([^']*)'", log())
        check(bool(m) and m.group(1) == "200" and m.group(2) == "0" and int(m.group(3)) == len(GRANDE), f"salvo INTEIRO, sem corte ({m.group(3) if m else '?'} bytes)")
        time.sleep(2.0)
        disk = open(DISK, "rb").read()
        check(all(GRANDE[o:o + 512] in disk for o in (0, 512 * 1000, 1024 * 1024 + 512 * 7, 2 * 1024 * 1024 + 512 * 33, len(GRANDE) - 512 - 123)), "bytes do inicio, do meio e do fim do arquivo de 3 MiB estao no disco")

        print("== download enorme (5 MiB > teto de 4 MiB): cortado e avisado")
        check(navigate(f"{BASE}/enorme.bin", "pedido 9 ->", 300), "GET /enorme.bin (5 MiB)")
        m = re.search(r"pedido 9 -> status (\d+) erro (\d+) tamanho (\d+) nome '([^']*)'", log())
        check(bool(m) and m.group(1) == "200" and m.group(2) == "109" and int(m.group(3)) == 4 * 1024 * 1024 - 512, f"cortado em 4 MiB e AVISADO (erro 109, {m.group(3) if m else '?'} bytes)")

        print("== imagens na pagina (PNG e JPEG pelo net-svc -> /cache/img.bin -> decodificador)")
        mon("sendkey esc", 1.0)
        for _ in range(12): mon("sendkey backspace", 0.12)
        for k in "navegador": mon(f"sendkey {k}", 0.2)
        time.sleep(0.8); mon("sendkey ret", 2.0)
        n0 = len(log())
        check(navigate(f"{BASE}/fotos.html", "pedido 10 -> status 200"), "pagina com 3 imagens carregada")
        check(wait_for("pedido 11 -> status 200", 40, n0) and wait_for("pedido 12 -> status 200", 40, n0) and wait_for("pedido 13 -> status 404", 40, n0), "as 3 imagens foram pedidas em sequencia (200, 200, 404)")
        time.sleep(1.5)
        w, h, im = shot("n6_imagens")
        check({"/vermelho.png", "/azul.jpg", "/sumiu.png"} <= set(requests), f"o servidor recebeu os 3 GETs de imagem ({requests[-3:]})")
        def count(px, w, box, near, tol=40):
            x0, y0, x1, y1 = box; n = 0
            for y in range(y0, y1, 2):
                row = px[y * w * 3:(y + 1) * w * 3]
                for x in range(x0, x1, 2):
                    c = row[x * 3:x * 3 + 3]
                    if all(abs(c[i] - near[i]) < tol for i in range(3)): n += 1
            return n
        check(count(im, w, (100, 120, 900, 400), (230, 30, 30)) > 800, "ha uma area vermelha (o PNG decodificado e desenhado)")
        check(count(im, w, (100, 120, 900, 400), (30, 60, 230)) > 800, "ha uma area azul (o JPEG decodificado e desenhado)")

        print("== conteudo grande (> 2 KiB) no arquivo temporario")
        GRANDE_HTML = open(os.path.join(WWW, "grande.html"), "rb").read()
        check(navigate(f"{BASE}/grande.html", "pedido 14 -> status 200"), f"pagina de {len(GRANDE_HTML)} bytes carregada")
        m = re.search(r"pedido 14 -> status (\d+) erro (\d+) tamanho (\d+)", log())
        check(bool(m) and m.group(2) == "0" and int(m.group(3)) == len(GRANDE_HTML), f"o net-svc gravou a pagina INTEIRA ({m.group(3) if m else '?'} de {len(GRANDE_HTML)} bytes, erro {m.group(2) if m else '?'})")
        time.sleep(1.0)
        w, h, gp = shot("n7_pagina_grande")
        check(dark_ratio(gp, w, (100, 120, 900, 300)) > 0.01, "a pagina grande foi desenhada")
        n0 = len(log())
        check(navigate(f"{BASE}/ruido.html", "pedido 15 -> status 200"), "pagina com uma imagem de ruido (PNG incompressivel)")
        check(wait_for("pedido 16 -> status 200", 40, n0), "a imagem foi baixada")
        m = re.search(r"pedido 16 -> status (\d+) erro (\d+) tamanho (\d+)", log())
        check(bool(m) and m.group(2) == "0" and int(m.group(3)) > 15000, f"imagem de {m.group(3) if m else '?'} bytes gravada inteira (> 2 KiB)")
        time.sleep(1.5)
        w, h, rp = shot("n8_ruido")
        cols = set()
        for y in range(160, 320, 3):
            row = rp[y * w * 3:(y + 1) * w * 3]
            for x in range(100, 300, 3): cols.add(bytes(row[x * 3:x * 3 + 3]))
        check(len(cols) > 600, f"a imagem de ruido foi decodificada e desenhada ({len(cols)} cores distintas na area)")

    print("== modulos ES (C31)")
    navigate(f"{BASE}/modulos.html", "\0nao-aparece", 2)
    t_end = time.time() + 60
    while time.time() < t_end and not any(r.startswith("/fim?") for r in requests): time.sleep(0.5)
    fim = next((r for r in requests if r.startswith("/fim?")), "")
    check(all(x in requests for x in ["/app.js", "/dep.js", "/lib.js"]), "os modulos e o que eles importam foram baixados (app.js, dep.js, lib.js)")
    import urllib.parse as _up
    check(_up.unquote(fim) == "/fim?15511210043330985984000000_1.234,5_1_42", f"os modulos rodaram com BigInt, Intl e DataView: {_up.unquote(fim) or 'nada'}")
    check("/nomodule-nao-devia" not in requests, "<script nomodule> nao rodou")
    for r in requests:
        if r.startswith("/console?"): print("     console da pagina:", _up.unquote(r[9:]))
    time.sleep(1.5)
    shot("n9_modulos")

    if not ONLY_MOD:
        print("== pasta /downloads no app Arquivos")
        mon("sendkey esc", 1.5)
        for _ in range(12): mon("sendkey backspace", 0.12)
        for k in "arquivos": mon(f"sendkey {k}", 0.2)
        time.sleep(0.8); mon("sendkey ret", 2.5)
        check(wait_for("arquivos: / -> ", 20), "o app Arquivos listou a raiz")
        shot("n5_arquivos")

    print("== seguranca")
    check("PANIC" not in log(), "sem PANIC")
    check(log().count("[FAULT]") <= 8, "sem faltas de Ring 3 alem das dos autotestes hostis do kernel")
finally:
    qemu.kill(); srv.shutdown()

print()
if fails:
    print(f"REDE: {len(fails)} FALHA(S)  (log: {LOG}; capturas: {SHOTS}/)"); sys.exit(1)
print("REDE: TODOS OS CHECKS OK")
