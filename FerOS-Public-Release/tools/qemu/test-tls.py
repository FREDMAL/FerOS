#!/usr/bin/env python3
"""HTTPS ponta a ponta no QEMU: navegador -> net-svc -> rustls (TLS 1.2/1.3) -> servidor HTTPS REAL (Python ssl).

As raizes embutidas sao as do Mozilla, entao o servidor local nao seria confiavel. Este teste gera uma CA propria e
compila uma imagem de TESTE do net-svc (`--features test-root`) que confia nela; a ISO normal NAO contem essa CA.
Casos: certificado valido (TLS 1.3 e TLS 1.2), CA desconhecida, nome errado, expirado, e HTTPS->HTTP rebaixado.
O QEMU roda com `-cpu max` (precisa de RDRAND); tambem confere que SEM RDRAND (`-cpu qemu64`) o HTTPS e recusado.
Uso: tools/qemu/test-tls.py     (saida: build/tls-shots/*.png)
"""
import os, re, socket, ssl, struct, subprocess, sys, tempfile, threading, time, zlib, datetime, http.server, socketserver
from cryptography import x509
from cryptography.x509.oid import NameOID, ExtendedKeyUsageOID
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
import ipaddress

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
LOG, SOCK, SHOTS, DISK = "build/tls-test.log", "build/tls-mon.sock", "build/tls-shots", "build/tls-test.img"
TEST_ISO, TEST_NET = "build/fer-test-tls.iso", "build/net-test.nximg"
os.makedirs(SHOTS, exist_ok=True)
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg)
    if not ok: fails.append(msg)

# ------------------------------------------------------------ PKI de teste
tmp = tempfile.mkdtemp(prefix="fer-pki-")
now = datetime.datetime.now(datetime.timezone.utc)
def key(): return ec.generate_private_key(ec.SECP256R1())
def name(cn): return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, cn)])
def make_ca(cn):
    k = key()
    c = (x509.CertificateBuilder().subject_name(name(cn)).issuer_name(name(cn)).public_key(k.public_key())
         .serial_number(x509.random_serial_number()).not_valid_before(now - datetime.timedelta(days=1)).not_valid_after(now + datetime.timedelta(days=30))
         .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
         .add_extension(x509.KeyUsage(False, False, False, False, False, True, True, False, False), critical=True)
         .sign(k, hashes.SHA256()))
    return k, c
def make_leaf(ca_key, ca_cert, ip, nb=None, na=None):
    k = key()
    c = (x509.CertificateBuilder().subject_name(name("fer-test")).issuer_name(ca_cert.subject).public_key(k.public_key())
         .serial_number(x509.random_serial_number()).not_valid_before(nb or now - datetime.timedelta(days=1)).not_valid_after(na or now + datetime.timedelta(days=30))
         .add_extension(x509.SubjectAlternativeName([x509.IPAddress(ipaddress.ip_address(ip))]), critical=False)
         .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), critical=False)
         .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
         .sign(ca_key, hashes.SHA256()))
    return k, c
def save(prefix, k, c, chain=()):
    cp, kp = f"{tmp}/{prefix}.crt", f"{tmp}/{prefix}.key"
    open(cp, "wb").write(c.public_bytes(serialization.Encoding.PEM) + b"".join(x.public_bytes(serialization.Encoding.PEM) for x in chain))
    open(kp, "wb").write(k.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    return cp, kp
ca_k, ca_c = make_ca("Fer Test CA")
open(f"{tmp}/ca.der", "wb").write(ca_c.public_bytes(serialization.Encoding.DER))
other_k, other_c = make_ca("Outra CA (nao confiavel)")
good = save("good", *make_leaf(ca_k, ca_c, "10.0.2.2"))
untrusted = save("untrusted", *make_leaf(other_k, other_c, "10.0.2.2"))
wrongname = save("wrongname", *make_leaf(ca_k, ca_c, "10.0.2.99"))
expired = save("expired", *make_leaf(ca_k, ca_c, "10.0.2.2", now - datetime.timedelta(days=10), now - datetime.timedelta(days=2)))

# ------------------------------------------------------------ servidores HTTPS
WWW = tempfile.mkdtemp(prefix="fer-www-")
open(f"{WWW}/segura.html", "w").write("<html><head><title>Pagina segura</title></head><body><h1>Conexao TLS ok</h1><p>Esta pagina veio por HTTPS, com certificado validado.</p></body></html>")
BIG = os.urandom(1024 * 1024 + 321)
open(f"{WWW}/dados.bin", "wb").write(BIG)
requests = []
class H(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    def __init__(self, *a, **k): super().__init__(*a, directory=WWW, **k)
    def do_GET(self):
        requests.append((self.server.server_address[1], self.path, getattr(self.connection, "version", lambda: "plain")()))
        if self.path == "/rebaixa":
            self.send_response(302); self.send_header("Location", f"http://10.0.2.2:{HTTP_PORT}/segura.html"); self.end_headers(); return
        return super().do_GET()
    def log_message(self, *a): pass
socketserver.TCPServer.allow_reuse_address = True
def serve(cert, tls_max=None):
    srv = http.server.ThreadingHTTPServer(("0.0.0.0", 0), H)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); ctx.load_cert_chain(*cert)
    if tls_max: ctx.maximum_version = tls_max
    srv.socket = ctx.wrap_socket(srv.socket, server_side=True)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv.server_address[1]
P_GOOD = serve(good)
P_TLS12 = serve(good, ssl.TLSVersion.TLSv1_2)
P_UNTRUSTED, P_NAME, P_EXPIRED = serve(untrusted), serve(wrongname), serve(expired)
plain = http.server.ThreadingHTTPServer(("0.0.0.0", 0), H); HTTP_PORT = plain.server_address[1]
threading.Thread(target=plain.serve_forever, daemon=True).start()

# ------------------------------------------------------------ imagem de teste
print("== compilando a imagem de TESTE do net-svc (com a CA de teste) e a ISO de teste")
env = dict(os.environ, FER_TEST_ROOT_DER=f"{tmp}/ca.der", RUSTC_BOOTSTRAP="1")
subprocess.run(["cargo", "build", "--profile", "userland", "--ignore-rust-version", "-Z", "build-std=core,alloc,compiler_builtins", "-Z", "build-std-features=compiler-builtins-mem",
    "-Z", "json-target-spec", "--target", "system/runtime/fer-rt/x86_64-fer-user.json", "-p", "net-svc", "--features", "test-root", "--target-dir", "target-test"],
    env=env, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
subprocess.run(["python3", "tools/fer-pack/pack-image.py", "target-test/x86_64-fer-user/userland/net-svc", TEST_NET, "--heap-pages", "1024", "--stack-pages", "64"], check=True, stdout=subprocess.DEVNULL)
subprocess.run(["bash", "tools/build/build-iso.sh"], env=dict(os.environ, NET_IMG=TEST_NET, ISO_OUT=TEST_ISO), check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

# ------------------------------------------------------------ QEMU
def read_ppm(path):
    d = open(path, "rb").read(); _, dims, _, px = d.split(b"\n", 3); w, h = map(int, dims.split()); return w, h, px
def write_png(path, w, h, px):
    raw = b"".join(b"\0" + px[y * w * 3:(y + 1) * w * 3] for y in range(h))
    def ch(t, c): return struct.pack(">I", len(c)) + t + c + struct.pack(">I", zlib.crc32(t + c) & 0xFFFFFFFF)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw, 6)) + ch(b"IEND", b""))
KEYS = {":": "shift-semicolon", "/": "slash", ".": "dot", "-": "minus", "_": "shift-minus", " ": "spc"}

class Vm:
    def __init__(self, cpu):
        for f in (LOG, SOCK):
            if os.path.exists(f): os.remove(f)
        open(DISK, "wb").close(); subprocess.run(["truncate", "-s", "16M", DISK], check=True)
        self.q = subprocess.Popen(["qemu-system-x86_64", "-machine", "pc", "-cpu", cpu, "-m", "256M", "-smp", os.environ.get("FER_QEMU_SMP", "1"), "-drive", f"file={DISK},format=raw,if=ide,index=0",
            "-cdrom", TEST_ISO, "-boot", "d", "-vga", "std", "-display", "none", "-serial", f"file:{LOG}", "-no-reboot", "-no-shutdown",
            "-nic", "user,model=e1000", "-monitor", f"unix:{SOCK},server,nowait"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.sock = None
    def log(self): return open(LOG, errors="replace").read() if os.path.exists(LOG) else ""
    def wait_for(self, pat, t=60, after=0):
        end = time.time() + t
        while time.time() < end:
            if pat in self.log()[after:]: return True
            if self.q.poll() is not None: return pat in self.log()[after:]
            time.sleep(0.3)
        return False
    def mon(self, cmd, wait=0.2):
        self.sock.sendall(cmd.encode() + b"\n"); time.sleep(wait)
        try: return self.sock.recv(65536).decode(errors="replace")
        except OSError: return ""
    def shot(self, n):
        p = f"{SHOTS}/{n}.ppm"; self.mon(f"screendump {p}", 1.0); w, h, px = read_ppm(p); write_png(f"{SHOTS}/{n}.png", w, h, px); os.remove(p)
    def boot_browser(self):
        assert self.wait_for("[fer] primeiro quadro", 180)
        self.sock = socket.socket(socket.AF_UNIX); self.sock.connect(SOCK); self.sock.settimeout(5)
        assert self.wait_for("[net] rede pronta", 60)
        time.sleep(2); n0 = len(self.log()); self.mon("sendkey ret", 1.0); assert self.wait_for("tela: home", 20, n0)
        time.sleep(1.5)
        for k in "navegador": self.mon(f"sendkey {k}", 0.2)
        time.sleep(0.8); self.mon("sendkey ret", 3.0)
    def go(self, url, t=90):
        n0 = len(self.log())
        for c in url: self.mon("sendkey " + KEYS.get(c, c), 0.1)
        self.mon("sendkey ret", 0.3)
        # o primeiro pedido pode ser o da pagina inicial (https://www.google.com.br): espera o NOSSO
        key = f"GET {url}"
        if not self.wait_for(key, 20, n0): return None
        start = self.log().index(key, n0)
        end = time.time() + t
        while time.time() < end:
            m = re.search(r"rede: pedido (\d+) -> status (\d+) erro (-?\d+) tamanho (\d+) nome '([^']*)'", self.log()[start:])
            if m: return tuple(int(x) if x.lstrip('-').isdigit() else x for x in m.groups())
            time.sleep(0.4)
        return None
    def kill(self): self.q.kill()

BASE = "https://10.0.2.2"
vm = Vm("max")
try:
    print("== boot (-cpu max: com RDRAND)")
    vm.boot_browser()
    check("HTTPS: disponivel" in vm.log(), "net-svc anuncia HTTPS disponivel (RDRAND + relogio)")
    print("== certificado valido")
    r = vm.go(f"{BASE}:{P_GOOD}/segura.html")
    check(r is not None and r[1] == 200 and r[2] == 0, f"HTTPS TLS1.3 -> 200 sem erro ({r})")
    check(any(p == P_GOOD and path == "/segura.html" and v == "TLSv1.3" for p, path, v in requests), "o servidor registrou a requisicao sobre TLSv1.3")
    check("ATENCAO: imagem de TESTE com CA extra" in vm.log(), "a imagem de TESTE (CA extra) foi a carregada")
    time.sleep(1.0); vm.shot("t1_segura")
    r = vm.go(f"{BASE}:{P_TLS12}/segura.html")
    check(r is not None and r[1] == 200 and r[2] == 0, f"HTTPS TLS1.2 -> 200 ({r})")
    check(any(p == P_TLS12 and v == "TLSv1.2" for p, _, v in requests), "o servidor registrou TLSv1.2")
    print("== download grande por TLS (1 MiB, bytes conferidos no disco)")
    r = vm.go(f"{BASE}:{P_GOOD}/dados.bin", 240)
    check(r is not None and r[1] == 200 and r[2] == 0 and r[3] == len(BIG) and r[4] == "dados.bin", f"download TLS completo ({r})")
    time.sleep(2.0); disk = open(DISK, "rb").read()
    check(all(BIG[o:o + 512] in disk for o in (0, 512 * 700, len(BIG) - 321 - 512)), "bytes do inicio/meio/fim do arquivo decifrado estao no disco")
    print("== validacao de certificado: tudo isto DEVE ser recusado")
    for label, port in (("CA desconhecida", P_UNTRUSTED), ("nome errado (SAN != host)", P_NAME), ("certificado expirado", P_EXPIRED)):
        before = len([x for x in requests if x[0] == port])
        r = vm.go(f"{BASE}:{port}/segura.html")
        check(r is not None and r[2] == 111 and r[1] == 0, f"{label}: recusado com erro 111 ({r})")
        check(len([x for x in requests if x[0] == port]) == before, f"{label}: NENHUMA requisicao HTTP chegou ao servidor (recusou no handshake)")
    vm.shot("t2_cert_recusado")
    print("== nunca rebaixa de https para http")
    r = vm.go(f"{BASE}:{P_GOOD}/rebaixa")
    check(r is not None and r[2] == 107, f"redirecionamento https -> http recusado (erro 107) ({r})")
    check(not any(p == HTTP_PORT for p, _, _ in requests), "o servidor http nunca foi contactado")
    check("PANIC" not in vm.log(), "sem PANIC")
finally:
    vm.kill()

print("== sem RDRAND (-cpu qemu64): HTTPS recusado, HTTP continua")
vm = Vm("qemu64")
try:
    vm.boot_browser()
    check("INDISPONIVEL" in vm.log(), "net-svc anuncia HTTPS INDISPONIVEL")
    r = vm.go(f"{BASE}:{P_GOOD}/segura.html")
    check(r is not None and r[2] == 110 and r[1] == 0, f"HTTPS recusado com erro 110 ({r})")
    r = vm.go(f"http://10.0.2.2:{HTTP_PORT}/segura.html")
    check(r is not None and r[1] == 200, f"HTTP puro continua funcionando ({r})")
    vm.shot("t3_sem_rdrand")
finally:
    vm.kill()
print()
if fails: print(f"TLS: {len(fails)} FALHA(S)"); sys.exit(1)
print("TLS: TODOS OS CHECKS OK")
