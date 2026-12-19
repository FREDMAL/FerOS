#!/usr/bin/env python3
"""C17: chave de assinatura, manifesto assinado e repositorio de atualizacao do FerOS.

  feros_update.py pubkey                       -> imprime a chave publica (hex) e cria a chave se nao existir
  feros_update.py manifest --out M --build B --version V --kernel K --module NOME=ARQ ... [--boot EFI]
  feros_update.py repo --manifest M --out DIR --file ARQ ...   -> DIR/manifest.txt + DIR/blocks/<sha256>
  feros_update.py proteger                     -> cifra a chave privada com uma senha (C18; a chave continua a mesma)
  feros_update.py info                         -> chave protegida ou nao, e a impressao digital da publica
  feros_update.py conferir --manifest M        -> confere a assinatura de um manifesto com a chave publica

A chave privada fica FORA do repositorio: $FER_UPDATE_KEY ou ~/.config/feros/update-ed25519.key, permissao 0600.
C18: de preferencia CIFRADA com senha (PKCS#8, `feros_update.py proteger`); a senha vem de $FER_UPDATE_PASS ou e
perguntada no terminal. A chave publica fica ao lado (`.pub`), entao compilar nao pede senha; so assinar pede. Quem faz o build assina; a ISO gerada confia so nessa chave. O formato do manifesto e o de
sdk/fer-install/src/manifest.rs (os testes de la usam a mesma assinatura Ed25519 do RFC 8032).
"""
import argparse, getpass, hashlib, os, sys

# C19: o `cryptography` (python3-cryptography) e opcional: sem ele, a assinatura usa ed25519_puro.py (RFC 8032, Python
# puro, ao lado deste arquivo) e da a mesma assinatura. So a chave CIFRADA com senha precisa dele.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ed25519_puro
try:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
    from cryptography.hazmat.primitives import serialization
    HAVE_CRYPTO = True
except ImportError:
    HAVE_CRYPTO = False

PRECISA_CRYPTO = ("ERRO: {o} precisa do modulo Python 'cryptography'. Instale com:\n"
                  "  Fedora:        sudo dnf install python3-cryptography\n"
                  "  Debian/Ubuntu: sudo apt install python3-cryptography\n"
                  "  Arch:          sudo pacman -S python-cryptography")


class Key:
    """Chave privada Ed25519 (a semente de 32 bytes do RFC 8032)."""
    def __init__(self, seed):
        self.seed = bytes(seed)

    def sign(self, msg):
        if HAVE_CRYPTO:
            return Ed25519PrivateKey.from_private_bytes(self.seed).sign(msg)
        return ed25519_puro.sign(self.seed, msg)

    def public_bytes(self):
        if HAVE_CRYPTO:
            k = Ed25519PrivateKey.from_private_bytes(self.seed)
            return k.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
        return ed25519_puro.public_key(self.seed)


def verify_sig(public, sig, msg):
    if HAVE_CRYPTO:
        try:
            Ed25519PublicKey.from_public_bytes(public).verify(sig, msg)
            return True
        except Exception:
            return False
    return ed25519_puro.verify(public, msg, sig)

CHUNK = 1 << 20


def key_path():
    return os.environ.get("FER_UPDATE_KEY") or os.path.expanduser("~/.config/feros/update-ed25519.key")


PEM_ENC = "-----BEGIN ENCRYPTED PRIVATE KEY-----"


def _write_private(p, data, mode="w"):
    tmp = p + ".novo"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, mode) as f:
        f.write(data)
    os.replace(tmp, p)


def _passphrase(prompt="Senha da chave de assinatura do FerOS: "):
    pw = os.environ.get("FER_UPDATE_PASS")
    if pw:
        return pw.encode()
    if not sys.stdin.isatty():
        sys.exit("ERRO: a chave de assinatura esta protegida por senha: defina FER_UPDATE_PASS ou rode num terminal")
    return getpass.getpass(prompt).encode()


def load_key():
    p = key_path()
    if not os.path.exists(p):
        os.makedirs(os.path.dirname(p), exist_ok=True)
        seed = os.urandom(32)
        fd = os.open(p, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w") as f:
            f.write(seed.hex() + "\n")
        print(f"[update] chave de assinatura nova criada em {p} (guarde uma copia: so ela assina atualizacoes que os aparelhos aceitam)", file=sys.stderr)
        print("[update] proteja-a com senha: make proteger-chave", file=sys.stderr)
    raw = open(p).read().strip()
    if raw.startswith(PEM_ENC):
        if not HAVE_CRYPTO:
            sys.exit(PRECISA_CRYPTO.format(o="a chave protegida por senha"))
        try:
            k = serialization.load_pem_private_key(raw.encode(), password=_passphrase())
        except (ValueError, TypeError):
            sys.exit("ERRO: senha errada (ou arquivo de chave estragado)")
        if not isinstance(k, Ed25519PrivateKey):
            sys.exit("ERRO: a chave nao e Ed25519")
        k = Key(k.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw, serialization.NoEncryption()))
    else:
        k = Key(bytes.fromhex(raw))
    _save_pub(k)
    return k


def _save_pub(k):
    pub = key_path() + ".pub"
    h = pubkey_hex(k)
    if not os.path.exists(pub) or open(pub).read().strip() != h:
        with open(pub, "w") as f:
            f.write(h + "\n")


def public_hex():
    """A chave publica sem abrir a privada (sem senha): o `.pub` ao lado; se nao existe, abre a privada uma vez."""
    pub = key_path() + ".pub"
    if os.path.exists(pub) and os.path.exists(key_path()):
        h = open(pub).read().strip()
        if len(h) == 64:
            return h
    return pubkey_hex(load_key())


def protect(_args):
    if not HAVE_CRYPTO:
        sys.exit(PRECISA_CRYPTO.format(o="proteger a chave com senha"))
    k = load_key()
    if open(key_path()).read().startswith(PEM_ENC) and not os.environ.get("FER_UPDATE_PASS_NOVA"):
        print("[update] a chave ja esta protegida; para trocar a senha defina FER_UPDATE_PASS_NOVA")
        return
    new = os.environ.get("FER_UPDATE_PASS_NOVA")
    if new:
        new = new.encode()
    else:
        a = getpass.getpass("Senha nova (12+ caracteres): ").encode()
        b = getpass.getpass("Repita a senha: ").encode()
        if a != b:
            sys.exit("ERRO: as senhas nao conferem")
        new = a
    if len(new) < 12:
        sys.exit("ERRO: use pelo menos 12 caracteres")
    pem = Ed25519PrivateKey.from_private_bytes(k.seed).private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.BestAvailableEncryption(new))
    _write_private(key_path(), pem.decode())
    print(f"[update] chave protegida por senha em {key_path()} (a mesma chave: os aparelhos continuam aceitando). Impressao digital {pubkey_hex(k)[:16]}...")


def info(_args):
    p = key_path()
    if not os.path.exists(p):
        print(f"sem chave em {p} (o primeiro build cria uma)")
        return
    prot = open(p).read().startswith(PEM_ENC)
    print(f"chave: {p}\nprotegida por senha: {'sim' if prot else 'NAO (make proteger-chave)'}\npublica: {public_hex()}")


def verify_manifest(args):
    text = open(args.manifest).read()
    body, _, sig = text.rpartition("signature ")
    try:
        good = verify_sig(bytes.fromhex(public_hex()), bytes.fromhex(sig.strip()), body.encode())
    except ValueError:
        good = False
    if not good:
        sys.exit(f"ERRO: a assinatura de {args.manifest} NAO confere com a chave publica")
    build = next((l.split()[1] for l in text.splitlines() if l.startswith("build ")), "?")
    print(f"[update] {args.manifest}: build {build}, assinatura conferida")


def pubkey_hex(k):
    return k.public_bytes().hex()


def sha(b):
    return hashlib.sha256(b).hexdigest()


def manifest(args):
    k = load_key()
    files = []  # (module, filename, bytes)
    kb = open(args.kernel, "rb").read()
    files.append(("kernel", os.path.basename(args.kernel), kb))
    for spec in args.module:
        name, path = spec.split("=", 1)
        files.append((name, os.path.basename(path), open(path, "rb").read()))
    t = f"feros-manifest 1\nbuild {args.build}\nversion {args.version}\nchunk {CHUNK}\n"
    for m, fn, b in files:
        t += f"file {m} {fn} {len(b)} {sha(b)}\n"
    boot = None
    if args.boot:
        boot = (os.path.basename(args.boot) if args.boot_name is None else args.boot_name, open(args.boot, "rb").read())
        t += f"boot {boot[0]} {len(boot[1])} {sha(boot[1])}\n"
    for fn, b in [(fn, b) for _, fn, b in files] + ([boot] if boot else []):
        n = max(1, (len(b) + CHUNK - 1) // CHUNK)
        for i in range(n):
            t += f"part {fn} {i} {sha(b[i * CHUNK:(i + 1) * CHUNK])}\n"
    sig = k.sign(t.encode())
    t += f"signature {sig.hex()}\n"
    with open(args.out, "w") as f:
        f.write(t)
    total = sum(len(b) for _, _, b in files)
    print(f"[update] manifesto {args.out}: build {args.build}, {len(files)} arquivo(s), {total} bytes, assinado (chave {pubkey_hex(k)[:16]}...)")


def repo(args):
    text = open(args.manifest).read()
    os.makedirs(os.path.join(args.out, "blocks"), exist_ok=True)
    with open(os.path.join(args.out, "manifest.txt"), "w") as f:
        f.write(text)
    wanted = {}
    boot_name = None
    for line in text.splitlines():
        w = line.split()
        if w and w[0] == "part":
            wanted.setdefault(w[1], []).append(w[3])
        if w and w[0] == "boot":
            boot_name = w[1]
    new = 0
    done = set()
    for path in args.file:
        fn = os.path.basename(path)
        # C22.8: o arquivo de boot se chama efiboot.img no build e BOOTX64.EFI no manifesto (antes nunca entrava no
        # repositorio; passava porque o GRUB era igual entre versoes e o aparelho copiava o dele)
        if fn == "efiboot.img" and boot_name:
            fn = boot_name
        if fn not in wanted:
            continue
        done.add(fn)
        b = open(path, "rb").read()
        for i, h in enumerate(wanted[fn]):
            part = b[i * CHUNK:(i + 1) * CHUNK]
            if sha(part) != h:
                sys.exit(f"ERRO: {fn} bloco {i} nao confere com o manifesto")
            dst = os.path.join(args.out, "blocks", h)
            if not os.path.exists(dst):
                with open(dst, "wb") as f:
                    f.write(part)
                new += 1
    # C22.8: todo bloco do manifesto tem que estar no repositorio (senao o aparelho para num 404 no meio)
    missing = [p for parts in wanted.values() for p in parts if not os.path.exists(os.path.join(args.out, "blocks", p))]
    if missing:
        sys.exit(f"ERRO: {len(missing)} bloco(s) do manifesto sem arquivo de origem ({', '.join(sorted(set(wanted) - done))}): "
                 "o aparelho nao conseguiria baixar. Repositorio NAO publicado.")
    print(f"[update] repositorio {args.out}: manifesto + {new} bloco(s) novo(s) (blocos iguais entre versoes sao guardados uma vez); "
          f"{sum(len(v) for v in wanted.values())} bloco(s) do manifesto, todos presentes")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("pubkey")
    sub.add_parser("proteger")
    sub.add_parser("info")
    sub.add_parser("abrir")
    c = sub.add_parser("conferir")
    c.add_argument("--manifest", required=True)
    m = sub.add_parser("manifest")
    m.add_argument("--out", required=True)
    m.add_argument("--build", required=True)
    m.add_argument("--version", required=True)
    m.add_argument("--kernel", required=True)
    m.add_argument("--module", action="append", default=[])
    m.add_argument("--boot")
    m.add_argument("--boot-name", dest="boot_name", default="BOOTX64.EFI")
    r = sub.add_parser("repo")
    r.add_argument("--manifest", required=True)
    r.add_argument("--out", required=True)
    r.add_argument("--file", action="append", default=[])
    a = ap.parse_args()
    if a.cmd == "pubkey":
        print(public_hex())
    elif a.cmd == "proteger":
        protect(a)
    elif a.cmd == "info":
        info(a)
    elif a.cmd == "abrir":
        load_key()  # so confere a senha (antes de um build longo)
    elif a.cmd == "conferir":
        verify_manifest(a)
    elif a.cmd == "manifest":
        manifest(a)
    else:
        repo(a)


if __name__ == "__main__":
    main()
