#!/usr/bin/env python3
"""C22.8: servidor do repositorio de atualizacao (build/update) para os aparelhos na rede local.

Antes era `python3 -m http.server`: quando o aparelho fechava a conexao no meio de um bloco (Wi-Fi caiu, o aparelho
desistiu do pedido) ele despejava um traceback de ConnectionResetError. Este servidor faz o mesmo trabalho (GET de
arquivos, varios aparelhos ao mesmo tempo) e mostra uma linha por pedido:

    12:46:09 192.168.1.104  bloco 6b5d5a9b..  1024 KiB em 0,21 s (4,8 MiB/s)
    12:46:10 192.168.1.104  bloco 7cf14e3c..  CORTADO pelo aparelho depois de 384 de 1024 KiB (0,08 s)

Uso: python3 tools/update/serve.py [--porta 8090] [--pasta build/update]
"""
import argparse, datetime, http.server, os, socket, socketserver, sys, time


def br(x, d):
    """Numero com virgula decimal."""
    return f"{x:.{d}f}".replace(".", ",")


CUT = set()      # testes: numeros dos pedidos de bloco que o servidor corta no meio (--cortar 3,7)
COUNT = [0]


class Handler(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, fmt, *args):  # a linha de cada pedido sai em do_GET
        pass

    def log_error(self, fmt, *args):  # 404 sai em do_GET
        if args and args[0] != 404: self.say("erro: " + (fmt % args))

    def say(self, msg):
        t = datetime.datetime.now().strftime("%H:%M:%S")
        print(f"{t} {self.client_address[0]:<15} {msg}", flush=True)

    def send_response(self, code, message=None):
        self._code = code
        super().send_response(code, message)

    def end_headers(self):
        # C25.1: os blocos nunca vao para o cache do aparelho (sao 1 MiB cada e o /cache dele tem 32 MiB): sem isto, um
        # aparelho com o cache HTTP da C24/C25 enchia o /cache e ficava pedindo o mesmo bloco para sempre. O manifesto
        # pode ficar guardado, mas sempre e conferido ("mudou?"), e a resposta 304 e normal.
        if "/blocks/" in self.path: self.send_header("Cache-Control", "no-store")
        else: self.send_header("Cache-Control", "no-cache")
        super().end_headers()

    def what(self):
        p = self.path.split("?")[0]
        if "/blocks/" in p: return "bloco " + p.rsplit("/", 1)[-1][:8] + ".."
        return p.rsplit("/", 1)[-1] or p

    def do_GET(self):
        self._code = 0
        f = self.send_head()  # cabecalho (ou 404/304) como o http.server
        if not f:
            # C25.1: 304 = o aparelho ja tinha esta versao do arquivo e perguntou "mudou?"; nao e erro
            if self._code == 304: return self.say(f"{self.what()}  nao mudou (304): o aparelho ja tinha")
            return self.say(f"{self.what()}  nao encontrado ({self.path})")
        size = os.fstat(f.fileno()).st_size
        sent, t0 = 0, time.monotonic()
        cut = False
        if "/blocks/" in self.path:
            COUNT[0] += 1
            cut = COUNT[0] in CUT
        try:
            while True:
                b = f.read(64 << 10)
                if not b: break
                self.wfile.write(b)
                sent += len(b)
                if cut and sent >= 256 << 10:
                    self.say(f"{self.what()}  TESTE: servidor cortou de proposito o pedido de bloco {COUNT[0]} em {sent // 1024} KiB")
                    self.request.shutdown(socket.SHUT_RDWR)
                    self.close_connection = True
                    return
            dt = max(time.monotonic() - t0, 1e-6)
            self.say(f"{self.what()}  {size // 1024} KiB em {br(dt, 2)} s ({br(size / dt / (1 << 20), 1)} MiB/s)")
        except (ConnectionResetError, BrokenPipeError, socket.timeout, TimeoutError) as e:
            dt = time.monotonic() - t0
            why = "o aparelho fechou a conexao" if not isinstance(e, (socket.timeout, TimeoutError)) else "o aparelho parou de receber (60 s)"
            self.say(f"{self.what()}  CORTADO: {why} depois de {sent // 1024} de {size // 1024} KiB ({br(dt, 2)} s)"
                     + " -- o aparelho tenta de novo esse bloco sozinho; o motivo fica em /downloads/atualizacao.txt nele")
            self.close_connection = True
        finally:
            f.close()

    def handle(self):
        self.request.settimeout(60)
        try:
            super().handle()
        except (ConnectionResetError, BrokenPipeError, socket.timeout, TimeoutError):
            self.close_connection = True


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def handle_error(self, request, client_address):  # nada de traceback para conexao cortada
        e = sys.exc_info()[1]
        if isinstance(e, (ConnectionResetError, BrokenPipeError, socket.timeout, TimeoutError)): return
        super().handle_error(request, client_address)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--porta", type=int, default=int(os.environ.get("PORT", "8090")))
    ap.add_argument("--pasta", default="build/update")
    ap.add_argument("--cortar", default="", help="testes: corta no meio estes pedidos de bloco (ex.: 3,7)")
    a = ap.parse_args()
    CUT.update(int(x) for x in a.cortar.split(",") if x.strip())
    root = os.path.abspath(a.pasta)
    handler = lambda *x, **k: Handler(*x, directory=root, **k)
    with Server(("0.0.0.0", a.porta), handler) as s:
        print(f"Servindo {root} na porta {a.porta} (Ctrl+C para parar)", flush=True)
        try:
            s.serve_forever()
        except KeyboardInterrupt:
            print("\nparado")


if __name__ == "__main__":
    main()
