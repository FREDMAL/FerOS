#!/usr/bin/env python3
"""C17: teste de ponta a ponta do Instalador no QEMU.

  1. LIVE (BIOS, pela ISO): disco de dados 16 MiB (mestre) + disco alvo 2 GiB (escravo). Abre o Instalador como uma
     pessoa (busca "instalador"), escolhe o sdb, confirma com dois toques e espera "[instalador] FIM instalacao ok".
  2. HOST: confere o disco gravado: GPT (EFI + FerOS), FAT32 da EFI (mtools), grub.cfg, grubenv (fer_slot=A) e o SHA-256
     de cada arquivo do slot A contra o manifesto da ISO.
  3. INSTALADO (UEFI, OVMF, so o disco alvo): o GRUB da EFI sobe o slot A; o kernel monta a particao FerOS como raiz;
     a interface abre o Instalador so com a aba Atualizar e confirma o boot.
  4. (--update) ATUALIZACAO PELA REDE: com build/update servido em :8090, "Procurar atualizacoes" -> "Atualizar agora" ->
     "Reiniciar agora"; o boot seguinte e o TESTE no slot B e a interface o confirma.
  5. VOLTA AUTOMATICA: arma um teste do outro slot pelo grubenv, derruba a maquina antes da confirmacao (como uma
     versao que trava) e confere que o boot seguinte voltou sozinho ao slot bom, com o outro em quarentena.
Requer: qemu-system-x86_64, OVMF (/usr/share/OVMF), mtools, a ISO (make iso). Saida 0 = tudo certo.
"""
import argparse, hashlib, os, re, shutil, socket, struct, subprocess, sys, time
os.environ.setdefault("MTOOLS_SKIP_CHECK", "1")

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
B = os.path.join(ROOT, "build", "install-test")
FAILS = []

def ok(cond, what):
    print(("  ok: " if cond else "  FALHA: ") + what)
    if not cond: FAILS.append(what)
    return cond

class Mon:
    def __init__(self, path):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX); self.s.connect(path); break
            except OSError: time.sleep(0.2)
        time.sleep(0.3); self.s.recv(65536)
    def c(self, x, w=0.2):
        self.s.send((x + "\n").encode()); time.sleep(w)
        self.s.setblocking(False)
        try: self.s.recv(65536)
        except Exception: pass
        self.s.setblocking(True)
    def goto(self, x, y):
        for _ in range(30): self.c("mouse_move -100 -100", 0.04)
        while x > 0 or y > 0:
            dx, dy = min(x, 50), min(y, 50); self.c(f"mouse_move {dx} {dy}", 0.04); x -= dx; y -= dy
    def tap(self, wait=0.6): self.c("mouse_button 1", 0.15); self.c("mouse_button 0", wait)
    def click(self, x, y, wait=1.0): self.goto(x, y); time.sleep(0.3); self.tap(wait)
    def shot(self, name): self.c(f"screendump {os.path.join(B, name)}.ppm", 1.5)
    def unlock(self):
        self.c("mouse_move 5 5", 1); self.c("sendkey shift", 4)
        self.c("mouse_move 0 200", 1); self.c("mouse_button 1", 0.5)
        for _ in range(12): self.c("mouse_move 0 -40", 0.15)
        self.c("mouse_button 0", 6)
    def key(self, k, wait=0.8): self.c("sendkey " + k, wait)
    def halted(self, timeout):
        t0 = time.time()
        while time.time() - t0 < timeout:
            self.s.send(b"info status\n"); time.sleep(0.5)
            self.s.setblocking(False)
            try: out = self.s.recv(65536).decode(errors="replace")
            except Exception: out = ""
            self.s.setblocking(True)
            if "shutdown" in out or "paused" in out: return True
            time.sleep(1)
        return False
    def open_installer(self):
        for k in "instalador": self.c("sendkey " + k, 0.6)
        self.c("sendkey ret", 12)

def ovmf():
    """Firmware UEFI do QEMU (Debian/Ubuntu: pacote ovmf; Fedora/Arch: edk2-ovmf)."""
    for code, var in (("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
                      ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"),
                      ("/usr/share/edk2/ovmf/OVMF_CODE.fd", "/usr/share/edk2/ovmf/OVMF_VARS.fd"),
                      ("/usr/share/edk2/x64/OVMF_CODE.4m.fd", "/usr/share/edk2/x64/OVMF_VARS.4m.fd")):
        if os.path.exists(code) and os.path.exists(var): return code, var
    sys.exit("OVMF (firmware UEFI do QEMU) nao encontrado: instale o pacote ovmf / edk2-ovmf (tools/build/setup-host.sh)")

class Vm:
    def __init__(self, name, args, uefi=False):
        self.log = os.path.join(B, name + ".log"); self.mon = os.path.join(B, name + ".mon")
        for p in (self.log, self.mon):
            if os.path.exists(p): os.remove(p)
        cmd = ["qemu-system-x86_64", "-machine", "pc", "-cpu", os.environ.get("FER_QEMU_CPU", "max"), "-accel", "tcg,thread=multi", "-m", os.environ.get("FER_QEMU_MEM", "768M"), "-smp", "4",
               "-nic", "user,model=e1000", "-serial", "file:" + self.log, "-display", "none", "-vga", "std",
               "-no-reboot", "-no-shutdown", "-monitor", f"unix:{self.mon},server,nowait"] + args
        if uefi:
            code, vars_src = ovmf()
            vars_fd = os.path.join(B, VARS[0])
            if not os.path.exists(vars_fd): shutil.copy(vars_src, vars_fd)
            cmd += ["-drive", f"if=pflash,format=raw,readonly=on,file={code}", "-drive", f"if=pflash,format=raw,file={vars_fd}"]
        self.p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    def text(self):
        try: return open(self.log, "rb").read().decode("utf-8", "replace")
        except FileNotFoundError: return ""
    def wait(self, pattern, timeout):
        t0 = time.time()
        while time.time() - t0 < timeout:
            m = re.search(pattern, self.text())
            if m: return m
            if self.p.poll() is not None: return re.search(pattern, self.text())
            time.sleep(1)
        return None
    def wait_exit(self, timeout):
        try: self.p.wait(timeout); return True
        except subprocess.TimeoutExpired: return False
    def kill(self):
        if self.p.poll() is None: self.p.kill(); self.p.wait()

def sha(b): return hashlib.sha256(b).hexdigest()

# C19: o disco alvo pode ser IDE (o de sempre), NVMe (o SSD do Surface Go de 128/256 GB) ou cartao SD no SDHCI (o mesmo
# driver do eMMC do Surface Go de 64 GB; o QEMU nao emula eMMC). Nome que o Instalador mostra para cada um:
ALVO_NOME = {"ide": "sdb", "nvme": "nvme0n1", "sd": "mmcblk0"}
# variaveis UEFI por alvo: as de uma rodada IDE guardam entradas de boot que fazem o OVMF cair no shell com so o NVMe
VARS = ["OVMF_VARS.fd"]

def alvo_args(kind, path, live):
    if kind == "nvme":
        return ["-drive", f"file={path},format=raw,if=none,id=alvo", "-device", "nvme,serial=FERC19NV,drive=alvo"]
    if kind == "sd":
        return ["-device", "sdhci-pci", "-drive", f"file={path},format=raw,if=none,id=alvo", "-device", "sd-card,drive=alvo"]
    return ["-drive", f"file={path},format=raw,if=ide,index={1 if live else 0}"]

def gpt_parts(img):
    with open(img, "rb") as f:
        f.seek(512); h = f.read(92)
        if h[:8] != b"EFI PART": return None
        lba, n, size = struct.unpack_from("<QII", h, 72)
        f.seek(lba * 512); t = f.read(n * size)
    out = []
    for i in range(n):
        e = t[i * size:(i + 1) * size]
        if e[:16] == b"\0" * 16: continue
        first, last = struct.unpack_from("<QQ", e, 32)
        out.append((e[:16], first, last, e[56:128].decode("utf-16-le").rstrip("\0")))
    return out

def mtype(img, off, path):
    r = subprocess.run(["mtype", "-i", f"{img}@@{off}", "::" + path], capture_output=True)
    return r.stdout if r.returncode == 0 else None

def mput(img, off, local, path):
    return subprocess.run(["mcopy", "-o", "-i", f"{img}@@{off}", local, "::" + path], capture_output=True).returncode == 0

def grubenv(env):
    s = "# GRUB Environment Block\n" + "".join(f"{k}={v}\n" for k, v in env.items() if v)
    return (s + "#" * (1024 - len(s))).encode()

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--iso", default=os.path.join(ROOT, "build", "feros-v0.25.0.iso"))
    ap.add_argument("--update", action="store_true", help="testa tambem a atualizacao pela rede (build/update servido em :8090)")
    ap.add_argument("--auto", action="store_true", help="C18: na fase 4, a atualizacao AUTOMATICA (procura e baixa sozinho em segundo plano; instala so quando mandar)")
    ap.add_argument("--keep", action="store_true", help="reaproveita o disco ja instalado (pula o passo 1)")
    ap.add_argument("--alvo", choices=sorted(ALVO_NOME), default="ide", help="C19: disco alvo IDE, NVMe ou cartao SD (SDHCI)")
    a = ap.parse_args()
    nome = ALVO_NOME[a.alvo]
    # o OVMF nao inicia por SDHCI: com --alvo sd o disco instalado e conferido no host e por um segundo boot live
    def alvo(path): return alvo_args(a.alvo, path, False)
    VARS[0] = "OVMF_VARS.fd" if a.alvo == "ide" else f"OVMF_VARS-{a.alvo}.fd"
    # C18: um QEMU de uma rodada anterior que caiu no meio ainda segura os discos (trava de imagem): encerra
    subprocess.run(["pkill", "-f", os.path.join(ROOT, "build", "install-test") + "/"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    os.makedirs(B, exist_ok=True)
    d0, d1 = os.path.join(B, "dados.img"), os.path.join(B, "alvo.img" if a.alvo == "ide" else f"alvo-{a.alvo}.img")
    # o manifesto que vale e o da ISO testada (pode ser uma ISO mais velha que a do build atual, no teste de atualizacao)
    out = os.path.join(B, "manifest-iso.txt")
    subprocess.run(["xorriso", "-osirrox", "on", "-indev", a.iso, "-extract", "/boot/manifest.txt", out], capture_output=True)
    manifest = open(out).read()
    built = re.search(r"^build (\S+)", manifest, re.M).group(1)

    if not a.keep:
        if os.path.exists(os.path.join(B, VARS[0])): os.remove(os.path.join(B, VARS[0]))   # disco novo, firmware novo
        print(f"== 1. LIVE: instalar pela ISO no disco de 2 GiB ({a.alvo}: {nome})")
        for p, size in ((d0, 16 << 20), (d1, 2 << 30)):
            with open(p, "wb") as f: f.truncate(size)
        vm = Vm("1-live", ["-cdrom", a.iso, "-boot", "d", "-drive", f"file={d0},format=raw,if=ide,index=0"] + alvo_args(a.alvo, d1, True))
        ok(vm.wait(rf"\[instalador\] discos: .*{nome}=Ok", 600) is not None, f"a interface subiu e o Instalador viu o {nome} livre")
        if a.alvo != "ide":
            ok(re.search(r"\[disk-svc\] (NVMe|SDHCI) [0-9a-f]{4}: ", vm.text()) is not None, "o driver de disco achou o controlador")
        ok(re.search(r"\[instalador\] boot: live=true", vm.text()) is not None, "modo live (abas Instalar e Atualizar)")
        m = Mon(vm.mon); time.sleep(5)
        m.unlock(); m.open_installer(); m.shot("1a-discos")
        # pelo teclado (o mouse relativo do QEMU perde passos): Baixo = sda (em uso), Baixo = o alvo, Enter
        m.key("down"); m.key("down"); m.key("ret", 2)
        m.shot("1b-confirmar")
        m.key("ret", 0.8); m.key("ret", 2)         # "Apagar o disco e instalar" + segundo toque dentro de 5 s
        r = vm.wait(r"\[instalador\] FIM instalacao (ok|erro)[^\n]*", 1800)
        m.shot("1c-fim")
        ok(r is not None and r.group(1) == "ok", "instalacao concluida: " + (r.group(0) if r else "sem FIM no log"))
        steps = re.findall(r"\[instalador\] passo (\d+):", vm.text())
        ok(steps[:8] == [str(i) for i in range(1, 9)] or len(set(steps)) >= 7, f"passou pelos passos {steps}")
        vm.kill()

    print("== 2. HOST: o disco instalado")
    parts = gpt_parts(d1)
    ok(parts is not None and len(parts) == 2, f"GPT com 2 particoes: {[(p[3], p[1], p[2]) for p in parts or []]}")
    esp_off = parts[0][1] * 512 if parts else 1 << 20
    cfg = mtype(d1, esp_off, "/boot/grub/grub.cfg") or b""
    ok(b"load_env" in cfg and b"save_env fer_try fer_trying" in cfg, "grub.cfg com o cao de guarda de boot")
    env = mtype(d1, esp_off, "/boot/grub/grubenv") or b""
    ok(len(env) == 1024 and b"fer_slot=A" in env, "grubenv de 1024 bytes com fer_slot=A")
    ok((mtype(d1, esp_off, "/EFI/BOOT/BOOTX64.EFI") or b"")[:2] == b"MZ", "carregador UEFI em /EFI/BOOT/BOOTX64.EFI")
    bad = []
    for line in manifest.splitlines():
        w = line.split()
        if w and w[0] == "file":
            data = mtype(d1, esp_off, f"/feros/A/{w[2]}")
            if data is None or sha(data) != w[4]: bad.append(w[2])
    ok(not bad, f"slot A identico ao manifesto da ISO (diferentes: {bad})")
    installed = re.search(r"^build (\S+)", (mtype(d1, esp_off, "/feros/A/manifest.txt") or b"").decode(), re.M)
    installed = installed.group(1) if installed else "?"

    if a.alvo == "sd":
        print("== 3. LIVE de novo: o cartao SD instalado e reconhecido (o OVMF nao inicia por SDHCI)")
        vm = Vm("3-sd-live", ["-cdrom", a.iso, "-boot", "d"] + alvo_args("sd", d1, True))
        r = vm.wait(r"\[instalador\] discos: [^\n]*mmcblk0=\w+\(FerOS (\S+)\)", 600)
        ok(r is not None and r.group(1) == installed, "o Instalador leu o FerOS do cartao pelo driver SDHCI: " + (r.group(0) if r else "nada"))
        ok(re.search(r"\[DISK\] disco 3 \(eMMC/SD\)", vm.text()) is not None, "disco 3 (eMMC/SD) no kernel")
        vm.kill()
        print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
        sys.exit(1 if FAILS else 0)

    print("== 3. INSTALADO: boot por UEFI so com o disco alvo")
    vm = Vm("3-uefi", alvo(d1), uefi=True)
    ok(vm.wait(r"\[BOOT\] modo instalado, slot A", 300) is not None, "o GRUB da EFI subiu o slot A (fer.slot=A)")
    r = vm.wait(r"\[NEXTFS\] particao FerOS \(GPT\) montada[^\n]*disco (\d)", 120)
    ok(r is not None and r.group(1) == {"ide": "0", "nvme": "2"}[a.alvo], "raiz = particao FerOS do GPT: " + (r.group(0) if r else "nada"))
    ok(vm.wait(r"\[instalador\] boot: live=false slot=Some\('A'\)[^\n]*so Atualizar", 600) is not None, "Instalador em modo instalado: so a aba Atualizar")
    ok(vm.wait(r"\[instalador\] boot no slot A confirmado", 240) is not None, "a interface confirmou o boot")
    if a.update:
        print("== 4. ATUALIZACAO pela rede (build/update em :8090)")
        repo = os.path.join(ROOT, "build", "update", "feros", "stable", "manifest.txt")
        newb = re.search(r"^build (\S+)", open(repo).read(), re.M).group(1) if os.path.exists(repo) else None
        ok(newb is not None and newb > installed, f"repositorio com build mais novo ({newb}) que o instalado ({installed})")
        # C22.8: o servidor do make atualizacao; FER_CORTAR=1 corta esses pedidos de bloco no meio (o aparelho tem que
        # tentar de novo e terminar)
        srv_log = open(os.path.join(B, "servidor.log"), "w")
        srv = subprocess.Popen([sys.executable, os.path.join(ROOT, "tools", "update", "serve.py"), "--porta", "8090", "--pasta", os.path.join(ROOT, "build", "update"),
                                "--cortar", os.environ.get("FER_CORTAR", "")], stdout=srv_log, stderr=subprocess.STDOUT)
        try:
            m = Mon(vm.mon); time.sleep(3)
            if a.auto:
                # C18: ninguem toca em nada: a interface procura sozinha (90 s depois do boot), baixa em segundo plano
                # e so avisa; o boot de teste NAO e armado ate a pessoa mandar instalar
                ok(vm.wait(r"\[instalador\] procura automatica", 400) is not None, "procurou sozinho (sem ninguem tocar)")
                r = vm.wait(r"\[instalador\] servidor: versao nova (\S+) \((\d+) bytes a baixar\)", 300)
                ok(r is not None and r.group(1) == newb, "o servidor ofereceu a versao nova: " + (r.group(0) if r else "nada"))
                r = vm.wait(r"\[instalador\] FIM download (ok|erro)[^\n]*", 1800)
                ok(r is not None and r.group(1) == "ok", "baixou e conferiu em segundo plano: " + (r.group(0) if r else "sem FIM"))
                time.sleep(2)
                envnow = mtype(d1, esp_off, "/boot/grub/grubenv") or b""
                ok(b"fer_try=" not in envnow, "baixou mas NAO armou o boot de teste (instala so quando mandar)")
                m.unlock(); m.open_installer(); m.shot("4b-pronta")
                m.key("ret", 2)                          # "Instalar agora e reiniciar" (primeiro botao)
                r2 = vm.wait(r"\[instalador\] FIM instalar baixada (ok|erro)[^\n]*", 900)
                m.shot("4c-fim")
                ok(r2 is not None and r2.group(1) == "ok", "conferiu de novo e armou: " + (r2.group(0) if r2 else "sem FIM"))
            else:
                m.unlock(); m.open_installer(); m.shot("4a-atualizar")
                m.key("ret", 2)                              # Procurar atualizacoes (primeiro botao)
                r = vm.wait(r"\[instalador\] servidor: versao nova (\S+) \((\d+) bytes a baixar\)", 300)
                ok(r is not None and r.group(1) == newb, "o servidor ofereceu a versao nova: " + (r.group(0) if r else "nada"))
                m.shot("4b-encontrada")
                m.key("ret", 2)                              # Atualizar agora
                r = vm.wait(r"\[instalador\] FIM atualizacao (ok|erro)[^\n]*", 1800)
                m.shot("4c-fim")
                ok(r is not None and r.group(1) == "ok", "atualizacao gravada no slot B: " + (r.group(0) if r else "sem FIM"))
            # so os pedacos (1 MiB) que mudaram vem da rede: o esperado sai da comparacao dos dois manifestos
            def parts(t): return {(l.split()[1], l.split()[2]): l.split()[3] for l in t.splitlines() if l.startswith("part ")}
            def sizes(t):
                out = {l.split()[2]: int(l.split()[3]) for l in t.splitlines() if l.startswith("file ")}
                out.update({l.split()[1]: int(l.split()[2]) for l in t.splitlines() if l.startswith("boot ")})
                return out
            new_t = open(repo).read(); po, pn, sz = parts(manifest), parts(new_t), sizes(new_t)
            chunk = int(re.search(r"^chunk (\d+)", new_t, re.M).group(1))
            want = sum(min(chunk, sz[f] - int(i) * chunk) for (f, i), h in pn.items() if po.get((f, i)) != h)
            got = re.search(r"baixados (\d+) bytes", r.group(0) if r else "")
            ok(got is not None and int(got.group(1)) == want,
               f"baixou so os pedacos que mudaram: {got.group(1) if got else '?'} bytes (esperado {want} de {sum(sz.values())})")
            if os.environ.get("FER_CORTAR"):
                rt = re.findall(r"\[instalador\] bloco \w+: [^\n]*tento de novo[^\n]*", vm.text())
                ok(len(rt) >= 1, f"C22.8: conexao cortada no meio de um bloco: o aparelho tentou de novo ({len(rt)}x) e terminou: " + (rt[0] if rt else "nada"))
            if not a.auto: m.key("ret", 2)            # Reiniciar agora (no automatico o "Instalar" ja reinicia)
            ok(vm.wait(r"\[POWER\] pid \d+ pediu reiniciar", 60) is not None and m.halted(60),
               "reiniciou (com -no-reboot -no-shutdown o QEMU para em 'shutdown' no reset)")
        finally:
            srv.kill()
        vm.kill()
        env = mtype(d1, esp_off, "/boot/grub/grubenv") or b""
        ok(b"fer_try=B" in env, "grubenv armado: fer_try=B")
        vm = Vm("4-teste-b", alvo(d1), uefi=True)
        ok(vm.wait(r"\[BOOT\] modo instalado, slot B, TESTE", 300) is not None, "o GRUB subiu o slot B como TESTE (fer.trial=1)")
        ok(vm.wait(r"\[instalador\] boot no slot B confirmado", 600) is not None, "a versao nova subiu e foi confirmada")
        vm.kill()
        env = mtype(d1, esp_off, "/boot/grub/grubenv") or b""
        ok(b"fer_slot=B" in env and b"fer_trying" not in env, "grubenv: fer_slot=B, sem teste pendente")
        good, other = "B", "A"
    else:
        vm.kill()
        # sem repositorio: o slot B recebe uma copia do A (como uma atualizacao que nunca chega a subir)
        for line in manifest.splitlines():
            w = line.split()
            if w and w[0] == "file":
                tmp = os.path.join(B, w[2]); open(tmp, "wb").write(mtype(d1, esp_off, f"/feros/A/{w[2]}")); mput(d1, esp_off, tmp, f"/feros/B/{w[2]}"); os.remove(tmp)
        bc = (mtype(d1, esp_off, "/feros/A/boot.cfg") or b"").replace(b"/feros/A/", b"/feros/B/").replace(b"fer.slot=A", b"fer.slot=B")
        tmp = os.path.join(B, "boot.cfg"); open(tmp, "wb").write(bc); mput(d1, esp_off, tmp, "/feros/B/boot.cfg")
        good, other = "A", "B"

    print(f"== 5. VOLTA AUTOMATICA: teste do slot {other} que nunca confirma")
    tmp = os.path.join(B, "grubenv"); open(tmp, "wb").write(grubenv({"fer_slot": good, "fer_try": other}))
    ok(mput(d1, esp_off, tmp, "/boot/grub/grubenv"), f"grubenv armado pelo host: fer_slot={good} fer_try={other}")
    vm = Vm("5-trava", alvo(d1), uefi=True)
    ok(vm.wait(rf"\[BOOT\] modo instalado, slot {other}, TESTE", 300) is not None, f"o GRUB tentou o slot {other} uma vez")
    vm.kill()   # "travou" antes da interface confirmar
    vm = Vm("5-volta", alvo(d1), uefi=True)
    ok(vm.wait(rf"\[BOOT\] modo instalado, slot {good}(?!, TESTE)", 300) is not None, f"o boot seguinte voltou sozinho ao slot {good}")
    r = vm.wait(r"\[instalador\] instalado: slot (\S) build \S+ grubenv fer_try=(\S*) fer_trying=(\S*) fer_bad=(\S*)", 600)
    ok(r is not None and r.group(1) == good and r.group(4) == other, "slot com problema em quarentena: " + (r.group(0) if r else "sem log"))
    vm.kill()
    print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
    sys.exit(1 if FAILS else 0)

if __name__ == "__main__":
    main()
