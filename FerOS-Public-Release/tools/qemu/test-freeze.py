#!/usr/bin/env python3
"""C18: reproduz os travamentos da multitarefa relatados no aparelho e prova que a interface continua respondendo.

Cenario (o do relato): navegador aberto, digitar `www.youtube.com.br` na barra, Enter, e logo em seguida mexer na
barra/janela, minimizar, reabrir e FECHAR a janela -- varias vezes, com a pagina ainda carregando. Repete com uma
pagina local pesada (HTML grande + scripts) servida pelo host, que deixa o processo do navegador ocupado de verdade.

Como saber se a interface travou: a tecla Scroll Lock e um "pulso" -- o laco da interface imprime
`[fer] vivo em N ms` quando a le. Depois de cada passo o teste manda o pulso e espera a resposta (3 s). Tambem coleta
as linhas `[fer] travada:` (etapas do laco > 120 ms) e `[LAT]` (latencias medidas pelo kernel).

Uso: tools/qemu/test-freeze.py [ISO] [--rounds N]
"""
import http.server, os, re, socket, socketserver, subprocess, sys, threading, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
argv = sys.argv[1:]
args = [a for i, a in enumerate(argv) if not a.startswith("--") and not (i > 0 and argv[i - 1] == "--rounds")]
ISO = args[0] if args else "build/feros-v0.25.0.iso"
ROUNDS = int(sys.argv[sys.argv.index("--rounds") + 1]) if "--rounds" in sys.argv else 3
# --sem-disco: raiz na memoria, como no Surface Go pelo pendrive (sem disco ATA)
NODISK = "--sem-disco" in sys.argv
OUT = "build/freeze"
os.makedirs(OUT, exist_ok=True)
fails = []

def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok: fails.append(msg)
    return ok

# ───────────────────────── pagina pesada no host ─────────────────────────
def heavy_page():
    rows = "".join(f"<div class='c'><h3>Video {i}</h3><p>{'descricao longa ' * 20}</p><a href='/v{i}'>abrir</a></div>" for i in range(1500))
    js = "<script>var t=0; for (var i=0;i<400000;i++){t+=i%7;} document.title='pronto '+t; setInterval(function(){var a=[];for(var k=0;k<20000;k++)a.push(k*2);},50);</script>"
    css = "<style>.c{display:flex;flex-direction:column;padding:8px;margin:4px;border:1px solid #888} h3{font-size:18px}</style>"
    return ("<!doctype html><html><head><title>pesada</title>" + css + "</head><body>" + rows + js + "</body></html>").encode()

class H(http.server.BaseHTTPRequestHandler):
    page = heavy_page()
    def do_GET(self):
        self.send_response(200); self.send_header("Content-Type", "text/html"); self.send_header("Content-Length", str(len(self.page))); self.end_headers()
        try: self.wfile.write(self.page)
        except OSError: pass
    def log_message(self, *a): pass

class TS(socketserver.ThreadingMixIn, http.server.HTTPServer): daemon_threads = True; allow_reuse_address = True

# ───────────────────────── QEMU ─────────────────────────
class Vm:
    def __init__(self):
        self.log_path = f"{OUT}/serial.log"; self.sock_path = f"{OUT}/mon.sock"; disk = f"{OUT}/disk.img"
        for f in (self.log_path, self.sock_path, disk):
            if os.path.exists(f): os.remove(f)
        subprocess.run(["truncate", "-s", "16M", disk], check=True)
        cmd = ["qemu-system-x86_64", "-machine", "pc", "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M",
               "-smp", os.environ.get("FER_QEMU_SMP", "2")] + ([] if NODISK else ["-drive", f"file={disk},format=raw,if=ide,index=0"]) + [
               "-cdrom", ISO, "-boot", "d", "-vga", "std", "-nic", "user,model=e1000", "-display", "none",
               "-serial", f"file:{self.log_path}", "-no-reboot", "-monitor", f"unix:{self.sock_path},server,nowait"]
        self.q = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=open(f"{OUT}/qemu.err", "w"))
        self.s = None
    def log(self):
        try: return open(self.log_path, "rb").read().decode("utf-8", "replace")
        except FileNotFoundError: return ""
    def mark(self): return len(self.log())
    def wait(self, pat, t, after=0, regex=False):
        end = time.time() + t
        while time.time() < end:
            s = self.log()[after:]
            m = re.search(pat, s) if regex else (pat in s)
            if m: return m
            if self.q.poll() is not None: return None
            time.sleep(0.25)
        return None
    def connect(self):
        for _ in range(100):
            try: self.s = socket.socket(socket.AF_UNIX); self.s.connect(self.sock_path); self.s.settimeout(5); return
            except OSError: time.sleep(0.2)
        raise RuntimeError("monitor")
    def mon(self, c, w=0.25):
        try: self.s.sendall(c.encode() + b"\n"); time.sleep(w); return self.s.recv(65536).decode(errors="replace")
        except OSError: return ""
    def key(self, k, w=0.35): self.mon("sendkey " + k, w)
    def type(self, text, w=0.15):
        names = {".": "dot", " ": "spc", "/": "slash", "-": "minus", ":": "shift-semicolon"}
        for c in text: self.key(names.get(c, c), w)
    def move_to(self, x, y):
        """Mouse relativo com referencia absoluta: encosta no canto (0,0) e anda ate (x, y)."""
        for _ in range(6): self.mon("mouse_move -400 -400", 0.05)
        while x > 0 or y > 0:
            dx, dy = min(x, 200), min(y, 200)
            self.mon(f"mouse_move {dx} {dy}", 0.05); x -= dx; y -= dy
    def click(self, x, y, w=0.6):
        self.move_to(x, y); self.mon("mouse_button 1", 0.12); self.mon("mouse_button 0", w)
    def alive(self, what, t=3.0):
        """Pulso: Scroll Lock -> `[fer] vivo em`. Tenta 2 vezes (uma tecla pode cair no meio de um quadro longo)."""
        for _ in range(2):
            n0 = self.mark()
            self.key("scroll_lock", 0.1)
            if self.wait("[fer] vivo em", t, n0): return True
        return False
    def shot(self, name):
        p = f"{OUT}/{name}.ppm"
        self.mon(f"screendump {p}", 1.0)
    def kill(self):
        if self.q.poll() is None: self.q.kill(); self.q.wait()

def state(vm, after, pat, t=10): return vm.wait(r"\[fer\] estado: " + pat, t, after, regex=True)

RETRIES = []
def open_browser(vm):
    """Busca "naveg" + Enter. O teclado PS/2 do QEMU as vezes perde teclas quando o kernel demora a esvaziar o 8042:
    tenta ate 3 vezes (as tentativas extras ficam no relatorio; o que reprova e a interface nao responder ao pulso)."""
    for k in range(3):
        if k: RETRIES.append("abrir o navegador")
        for _ in range(14): vm.key("backspace", 0.08)
        vm.type("naveg", 0.15); time.sleep(0.5)
        n0 = vm.mark(); vm.key("ret", 1.2)
        if state(vm, n0, r"tela Home, app Some\(Web\)", 8) is not None: return True
    return False

def minimize(vm):
    for k in range(3):
        if k: RETRIES.append("minimizar")
        n0 = vm.mark(); vm.key("meta_l", 0.6)
        if state(vm, n0, r"tela Home, app None", 5) is not None: return True
    return False

def main():
    srv = TS(("0.0.0.0", 8091), H); threading.Thread(target=srv.serve_forever, daemon=True).start()
    vm = Vm()
    try:
        print("== boot", flush=True)
        check(vm.wait("[fer] primeiro quadro em", 300) is not None, "a interface subiu")
        check(vm.wait(r"\[fer\] estado: tela Lock", 30, regex=True) is not None, "tela de bloqueio")
        vm.connect(); time.sleep(2)
        n0 = vm.mark(); vm.key("ret", 1.5)
        check(vm.wait("[fer] tela: home", 15, n0) is not None, "desbloqueou")
        check(vm.alive("home"), "pulso respondido na home")
        for url, tag in (("www.youtube.com.br", "youtube"), ("http://10.0.2.2:8091/", "pesada")):
            for r in range(ROUNDS):
                print(f"== {tag}, rodada {r + 1}", flush=True)
                check(open_browser(vm), f"[{tag} {r+1}] navegador na frente")
                check(vm.wait(r"\[navegador\] processo proprio", 20, 0, regex=True) is not None, f"[{tag} {r+1}] processo do navegador vivo")
                time.sleep(1.0)
                vm.click(512, 104, 0.3)                  # barra de endereco
                for _ in range(45): vm.key("backspace", 0.03)
                vm.type(url, 0.12); vm.key("ret", 0.2)
                # logo em seguida: mexe na barra da janela e na barra de endereco, digita de novo
                vm.click(512, 56, 0.2); vm.click(512, 104, 0.2); vm.type("abc", 0.05)
                check(vm.alive("barra"), f"[{tag} {r+1}] interface responde depois de Enter + toques na barra")
                minimize(vm)
                check(vm.alive("minimizar"), f"[{tag} {r+1}] interface responde depois de minimizar")
                check(open_browser(vm), f"[{tag} {r+1}] reabriu o navegador")
                vm.click(993, 56, 0.4)   # X da janela (o navegador fecha a aba / pede para fechar)
                vm.click(993, 56, 0.4)
                check(vm.alive("fechar"), f"[{tag} {r+1}] interface responde depois de fechar a janela")
                n1 = vm.mark()
                vm.key("meta_l", 0.8)
                vm.shot(f"{tag}-{r+1}")
        gl = vm.log()
        trav = re.findall(r"\[fer\] travada: ([^\n]*)", gl)
        lat = re.findall(r"\[LAT\][^\n]*", gl)
        print(f"== travadas do laco (> 120 ms): {len(trav)}", flush=True)
        for t in trav[:40]: print("   ", t)
        print(f"== latencias do kernel: {len(lat)}", flush=True)
        for t in lat[:60]: print("   ", t)
        print(f"== teclas/cliques repetidos (PS/2 do QEMU): {len(RETRIES)} {RETRIES}", flush=True)
        check("PANIC" not in gl, "sem PANIC")
        check("WATCHDOG" not in gl[gl.find("[GUI] modulo"):], "sem WATCHDOG depois da interface subir")
    finally:
        vm.kill(); srv.shutdown()
    print()
    if fails: print(f"TRAVAMENTO: {len(fails)} FALHA(S)"); sys.exit(1)
    print("TRAVAMENTO: a interface respondeu a todos os pulsos")

main()
