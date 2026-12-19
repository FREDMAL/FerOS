#!/usr/bin/env python3
"""Teste de ponta a ponta da interface grafica no QEMU (sem janela) -- reescrito na C17 para a interface atual.

Sobe a ISO, injeta TECLADO pelo monitor do QEMU (o mouse relativo do QEMU perde passos e fazia o teste antigo errar
alvos), tira capturas de tela e confere (1) as linhas que a interface imprime HOJE no serial e (2) os pixels.
A interface imprime uma linha `[fer] estado: tela .., app .., pagina ..` a cada mudanca de tela/app/pagina (C17):
e nela que o teste se apoia, em vez de mensagens de versoes antigas (o script anterior esperava textos da C3.201).

Fase 1: boot, arvore Root Manager -> Fer, bloqueio, busca, abrir/minimizar apps (Relogio, Configuracoes e paginas,
        Arquivos com readdir real, Instalador em modo live, Navegador), bloquear de novo, desbloquear com o mouse
        (arrasto vertical, tolerante), painel rapido, menu Energia (Cancelar nao faz nada) e REINICIAR.
Fase 2 (outro boot): menu Energia -> DESLIGAR.
Uso: tools/qemu/test-gui.py [ISO]   (capturas em build/gui-shots/*.png)
"""
import os, re, socket, struct, subprocess, sys, time, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
# C27.4: a ISO normal sobe sem os autotestes; este teste confere os dois
ISO = sys.argv[1] if len(sys.argv) > 1 else subprocess.run(["bash", "tools/qemu/iso-autotestes.sh"], check=True, capture_output=True, text=True).stdout.strip()
SHOTS = "build/gui-shots"
os.makedirs(SHOTS, exist_ok=True)
fails = []

def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok: fails.append(msg)
    return ok

# ───────────────────────────── imagens ─────────────────────────────
def read_ppm(path):
    d = open(path, "rb").read()
    _, dims, _, px = d.split(b"\n", 3)
    w, h = map(int, dims.split())
    return w, h, px

def write_png(path, w, h, px):
    raw = b"".join(b"\0" + px[y * w * 3:(y + 1) * w * 3] for y in range(h))
    def ch(t, c): return struct.pack(">I", len(c)) + t + c + struct.pack(">I", zlib.crc32(t + c) & 0xFFFFFFFF)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw, 6)) + ch(b"IEND", b""))

def diff_ratio(a, b):
    n = min(len(a), len(b)) // 3
    step = 7
    d = sum(1 for i in range(0, n, step) if a[i * 3:i * 3 + 3] != b[i * 3:i * 3 + 3])
    return d / (n / step)

def lit_ratio(px, w, box):
    x0, y0, x1, y1 = box
    n = lit = 0
    for y in range(y0, y1, 3):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 3):
            n += 1
            if max(row[x * 3:x * 3 + 3]) > 90: lit += 1
    return lit / max(n, 1)

def blue_ratio(px, w, box):
    x0, y0, x1, y1 = box
    n = hit = 0
    for y in range(y0, y1, 2):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 2):
            r, g, b = row[x * 3:x * 3 + 3]
            n += 1
            if b > 200 and r < 120 and 100 < g < 190: hit += 1
    return hit / max(n, 1)

def yellow_ratio(px, w, box):
    x0, y0, x1, y1 = box
    n = hit = 0
    for y in range(y0, y1, 2):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 2):
            r, g, b = row[x * 3:x * 3 + 3]
            n += 1
            if r > 180 and 120 < g < 220 and b < 110: hit += 1
    return hit / max(n, 1)

def mean_luma(px, w, box):
    x0, y0, x1, y1 = box
    t = n = 0
    for y in range(y0, y1, 3):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 3):
            r, g, b = row[x * 3:x * 3 + 3]
            t += r + g + b; n += 1
    return t / (3 * max(n, 1))

# ───────────────────────────── sessao do QEMU ─────────────────────────────
class Session:
    def __init__(self, tag):
        self.log_path = f"build/gui-test-{tag}.log"
        self.sock_path = f"build/gui-mon-{tag}.sock"
        for f in (self.log_path, self.sock_path):
            if os.path.exists(f): os.remove(f)
        disk = f"build/gui-test-{tag}.img"
        if os.path.exists(disk): os.remove(disk)  # disco novo: escolhas gravadas (papel de parede etc.) nao contaminam a rodada
        subprocess.run(["truncate", "-s", "16M", disk], check=True)
        # 1 GiB: a interface reserva ate 512 MiB de heap e o navegador/Arquivos/rede rodam em processos proprios
        # (com 768 MiB o navegador nao cabia: "[TREE] sem memoria para 'web-app'"); o Surface Go tem 4-8 GiB
        args = ["qemu-system-x86_64", "-machine", "pc", "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M",
                "-smp", os.environ.get("FER_QEMU_SMP", "2"),
                "-drive", f"file={disk},format=raw,if=ide,index=0", "-cdrom", ISO, "-boot", "d", "-vga", "std",
                "-nic", "user,model=e1000",
                "-display", "none", "-serial", f"file:{self.log_path}", "-no-reboot", "-no-shutdown",
                "-monitor", f"unix:{self.sock_path},server,nowait"]
        self.qemu = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.sock = None

    def log(self):
        try: return open(self.log_path, "rb").read().decode("utf-8", "replace")
        except FileNotFoundError: return ""
    def gui_log(self):
        # os autotestes do kernel provocam FAULTs de proposito; so o que vem depois do modulo da GUI interessa
        t = self.log(); i = t.find("[GUI] modulo"); return t[i:] if i >= 0 else ""
    def mark(self): return len(self.log())
    def wait_for(self, pat, t=60, after=0, regex=False):
        end = time.time() + t
        while time.time() < end:
            s = self.log()[after:]
            m = re.search(pat, s) if regex else (pat in s)
            if m: return m
            if self.qemu.poll() is not None:
                s = self.log()[after:]
                return re.search(pat, s) if regex else (pat in s)
            time.sleep(0.3)
        return None
    def connect(self):
        for _ in range(100):
            try:
                self.sock = socket.socket(socket.AF_UNIX); self.sock.connect(self.sock_path); self.sock.settimeout(5); return
            except OSError: time.sleep(0.2)
        raise RuntimeError("monitor do QEMU nao abriu")
    def mon(self, cmd, wait=0.35):
        try:
            self.sock.sendall(cmd.encode() + b"\n"); time.sleep(wait)
            return self.sock.recv(65536).decode(errors="replace")
        except OSError: return ""
    def key(self, k, wait=0.5): self.mon(f"sendkey {k}", wait)
    def type(self, text, wait=0.3):
        names = {".": "dot", " ": "spc", "/": "slash", "-": "minus"}
        for c in text: self.key(names.get(c, c), wait)
    def shot(self, name):
        p = f"{SHOTS}/{name}.ppm"
        if os.path.exists(p): os.remove(p)
        self.mon(f"screendump {p}", 1.0)
        end, last = time.time() + 20, -1
        while time.time() < end:  # o screendump e assincrono
            sz = os.path.getsize(p) if os.path.exists(p) else -1
            if sz > 0 and sz == last: break
            last = sz; time.sleep(0.3)
        w, h, px = read_ppm(p)
        write_png(f"{SHOTS}/{name}.png", w, h, px); os.remove(p)
        return w, h, px
    def kill(self):
        if self.qemu.poll() is None: self.qemu.kill(); self.qemu.wait()

    # ───── passos de interface ─────
    def state(self, after, pat, t=20):
        """Espera uma linha `[fer] estado: ...` que case com `pat` (regex) depois de `after`."""
        return self.wait_for(r"\[fer\] estado: " + pat, t, after, regex=True)
    def open_app(self, query, app, t=25):
        """Limpa a busca, digita, Enter: espera o app `app` (nome do AppId) em primeiro plano."""
        for _ in range(12): self.key("backspace", 0.12)
        self.type(query, 0.25)
        time.sleep(0.6)
        n0 = self.mark()
        self.key("ret", 1.5)
        return self.state(n0, rf"tela Home, app Some\({app}\)", t)
    def minimize(self, t=15, key="meta_l"):
        """Tecla Windows/Super (C17): volta ao inicio de qualquer app, inclusive dos que rodam em processo proprio
        (Arquivos, Navegador), que ficam com todas as outras teclas, Esc inclusive."""
        n0 = self.mark()
        self.key(key, 1.2)
        return self.state(n0, r"tela Home, app None", t)

def boot(s, tag):
    check(s.wait_for("[GUI] modulo 'gui'", 240) is not None, f"[{tag}] o kernel carregou o modulo da GUI")
    check(s.wait_for("[fer] primeiro quadro em", 240) is not None, f"[{tag}] a interface desenhou o primeiro quadro")
    check(s.wait_for(r"\[fer\] estado: tela Lock, app None", 30, regex=True) is not None, f"[{tag}] a interface comecou na tela de bloqueio")
    s.connect()
    time.sleep(2.0)

def unlock_with_keyboard(s, tag):
    n0 = s.mark()
    s.key("ret", 1.5)
    ok = s.wait_for("[fer] tela: home", 20, n0) is not None
    check(ok and s.state(n0, r"tela Home, app None") is not None, f"[{tag}] Enter desbloqueia (tela: home)")
    time.sleep(1.5)

def power_menu(s, choice_downs):
    """Painel (Tab) -> Enter abre o menu Energia (foco em Cancelar) -> `choice_downs` x Baixo -> Enter."""
    s.key("tab", 1.5)
    s.key("ret", 1.5)
    for _ in range(choice_downs): s.key("down", 0.5)
    s.key("ret", 1.0)

def phase1():
    s = Session("main")
    try:
        print("== boot", flush=True)
        boot(s, "boot")
        lg = s.log()
        check("TODOS OS TESTES PASSARAM" in lg, "os autotestes do kernel passaram")
        check("mouse PS/2: ok" in lg, "mouse PS/2 iniciado")
        check("[fer] relogio (RTC)" in lg, "o relogio (RTC) foi lido")
        check("PANIC" not in lg and "FAULT" not in s.gui_log(), "sem PANIC/FAULT depois do inicio da interface")

        print("== arvore: o Root Manager lanca o Fer e delega as capabilities", flush=True)
        gl = s.gui_log() or lg
        check("[RootManager] lancou o Fer por spawn" in lg, "o Root Manager (Ring 3) lancou o Fer com spawn")
        m = re.search(r"\[TREE\] pid (\d+) criou pid (\d+) 'fer' \(caps (0x[0-9a-f]+), endpoint (\d+), profundidade 1\)", lg)
        check(bool(m), "o kernel registrou o Fer como FILHO do Root Manager (profundidade 1)")
        if m:
            caps = int(m.group(3), 16)
            # FS|IPC|FB|INPUT|POWER + SPAWN|PCI|DMA + C17 BLOCK (bit 11, para o Instalador)
            check(caps & 0x1bf == 0x1bf and caps & (1 << 11), f"o Fer recebeu FS|IPC|FB|INPUT|POWER|SPAWN|PCI|DMA e CAP_BLOCK (caps {caps:#x})")
            # C22.8: + CAP_SANDBOX (bit 13), para delegar ao navegador em sandbox
            check(caps & ~(1 << 13) < (1 << 12) and caps & (1 << 13), "nenhum bit reservado foi delegado (so o de sandbox, bit 13, para o navegador)")

        print("== bloqueio", flush=True)
        w, h, lock = s.shot("1_bloqueio")
        check((w, h) == (1024, 768), f"modo de video {w}x{h}")
        check(lit_ratio(lock, w, (330, 120, 700, 280)) > 0.02, "o relogio grande aparece na tela de bloqueio")

        print("== teclado: Enter desbloqueia", flush=True)
        unlock_with_keyboard(s, "home")
        w, h, home = s.shot("2_home")
        check(diff_ratio(lock, home) > 0.05, "a tela mudou do bloqueio para a home")
        check(lit_ratio(home, w, (30, 100, 1000, 700)) > 0.05, "a grade de icones aparece")

        print("== busca e janelas", flush=True)
        s.type("relogio", 0.25); time.sleep(1.0)
        w, h, found = s.shot("3_busca_relogio")
        check(diff_ratio(home, found) > 0.02, "digitar filtrou a grade (a tela mudou)")
        n0 = s.mark(); s.key("ret", 1.5)
        check(s.state(n0, r"tela Home, app Some\(Clock\)") is not None, "Enter abriu o Relogio (unico resultado)")
        w, h, win = s.shot("3b_relogio")
        check(diff_ratio(found, win) > 0.05, "a janela do Relogio aparece")
        check(s.minimize(key="esc") is not None, "Esc minimiza um app da interface (volta para a home)")

        print("== C22.9: Monitor (processador, partes da atualizacao, quem pede quadros)", flush=True)
        check(re.search(r"\[CPU\] desempenho: ", s.log()) is not None, "o kernel informou o pedido de desempenho do processador")
        check(s.open_app("monitor", "Tasks") is not None, "o Monitor abre")
        time.sleep(4.0)
        w, h, mon = s.shot("3c_monitor")
        check(lit_ratio(mon, w, (20, 100, 1000, 700)) > 0.02, "o Monitor desenhou os numeros")
        check(s.minimize(key="esc") is not None, "Esc fecha o Monitor")

        print("== Configuracoes: paginas pelo teclado", flush=True)
        check(s.open_app("config", "Settings") is not None, "abrir Configuracoes pela busca")
        w, h, cfg = s.shot("4_configuracoes")
        check(lit_ratio(cfg, w, (0, 80, 320, 600)) > 0.02, "a lista lateral de paginas aparece")
        n0 = s.mark(); s.key("down", 1.2)
        check(s.state(n0, r"tela Home, app Some\(Settings\), pagina 1") is not None, "Baixo -> pagina 1")
        n0 = s.mark(); s.key("down", 1.2)
        check(s.state(n0, r"tela Home, app Some\(Settings\), pagina 2") is not None, "Baixo -> pagina 2")
        w, h, cfg2 = s.shot("4b_configuracoes_pagina2")
        check(diff_ratio(cfg, cfg2) > 0.01, "o conteudo da pagina mudou")
        n0 = s.mark(); s.key("up", 1.2)
        check(s.state(n0, r"tela Home, app Some\(Settings\), pagina 1") is not None, "Cima -> volta a pagina 1")
        check(s.minimize() is not None, "Esc minimiza as Configuracoes")

        print("== Arquivos (processo proprio; listagem REAL do NextFS)", flush=True)
        n0 = s.mark()
        check(s.open_app("arquivos", "Files") is not None, "abrir Arquivos pela busca")
        check(s.wait_for(r"\[arquivos\] processo proprio: PID \d+", 20, 0, regex=True) is not None, "o Arquivos roda em processo proprio")
        time.sleep(2.0)
        check("arquivos: / -> erro" not in s.log()[n0:] and "[arquivos] nao abriu" not in s.log()[n0:], "a leitura da raiz nao falhou")
        w, h, fil = s.shot("5_arquivos")
        check(lit_ratio(fil, w, (0, 90, 205, 500)) > 0.01, "a barra lateral do Arquivos aparece")
        check(yellow_ratio(fil, w, (215, 215, 1000, 480)) > 0.003, "a grade mostra as pastas da raiz (icones amarelos)")
        check(s.minimize() is not None, "a tecla Windows minimiza o Arquivos (processo proprio)")

        print("== Instalador (modo live: abas Instalar e Atualizar)", flush=True)
        check("[instalador] boot: live=true" in s.log(), "o Instalador sabe que o boot e live (ISO)")
        n0 = s.mark()
        check(s.open_app("instalador", "Installer") is not None, "abrir o Instalador pela busca")
        check(s.wait_for(r"\[instalador\] discos: ", 20, n0 if "[instalador] discos" not in s.log() else 0, regex=True) is not None, "o Instalador listou os discos")
        w, h, ins = s.shot("6_instalador")
        check(blue_ratio(ins, w, (200, 80, 520, 120)) > 0.3, "abas Instalar | Atualizar com Instalar marcada (azul)")
        check("sdb" not in (re.findall(r"\[instalador\] discos: [^\n]*", s.log()) or [""])[-1], "nenhum disco fantasma (so o sda do QEMU)")
        s.key("right", 1.2)
        w, h, ins2 = s.shot("6b_instalador_atualizar")
        check(diff_ratio(ins, ins2) > 0.01 and blue_ratio(ins2, w, (520, 80, 800, 120)) > 0.3, "Direita troca para a aba Atualizar (azul do outro lado)")
        check(s.minimize() is not None, "a tecla Windows minimiza o Instalador")

        print("== Navegador", flush=True)
        check(s.open_app("naveg", "Web") is not None, "abrir o Navegador pela busca")
        w, h, nav = s.shot("7_navegador")
        s.type("example.com", 0.2); s.key("ret", 2.5)
        w, h, nav2 = s.shot("7b_navegador_endereco")
        check(diff_ratio(nav, nav2) > 0.003, "digitar um endereco + Enter mudou a pagina")
        check(s.minimize() is not None, "a tecla Windows minimiza o Navegador")

        print("== bloquear e desbloquear com o mouse", flush=True)
        for _ in range(12): s.key("backspace", 0.12)
        n0 = s.mark()
        s.key("esc", 0.6); s.key("esc", 0.6)   # sai do foco da busca (se houver) e bloqueia
        check(s.wait_for("[fer] tela: bloqueio", 20, n0) is not None, "Esc na home sem busca -> bloqueia")
        time.sleep(1.5)
        s.mon("mouse_move 40 150", 0.3); s.mon("mouse_button 1", 0.3)
        n0 = s.mark()
        for _ in range(14): s.mon("mouse_move 0 -60", 0.12)
        s.mon("mouse_button 0", 0.3)
        check(s.wait_for("[fer] tela: home", 25, n0) is not None, "arrastar para cima com o mouse -> home")
        time.sleep(1.5)

        print("== painel rapido e menu Energia", flush=True)
        w, h, before = s.shot("8_home")
        s.key("tab", 1.5)
        w, h, qs = s.shot("8b_painel")
        check(diff_ratio(before, qs) > 0.10, "Tab abriu o painel rapido sobre a home")
        n0 = s.mark()
        s.key("ret", 1.5)
        w, h, menu = s.shot("8c_menu_energia")
        check(diff_ratio(qs, menu) > 0.05, "Enter no painel abriu o menu Energia")
        s.key("ret", 2.0)   # o foco abre em Cancelar
        check("[fer] pedindo ao kernel" not in s.log()[n0:], "Enter sozinho so cancela (nao pediu nada ao kernel)")

        print("== energia: REINICIAR", flush=True)
        n0 = s.mark()
        power_menu(s, 2)    # Cancelar -> Desligar -> Reiniciar
        check(s.wait_for("[fer] pedindo ao kernel para reiniciar", 20, n0) is not None, "o Fer pediu ao kernel para REINICIAR")
        time.sleep(3.0)
        st = s.mon("info status", 0.5)
        check("shutdown" in st or s.qemu.poll() is not None, "a maquina reiniciou (QEMU com -no-reboot para no reset)")
        gl = s.gui_log()
        check("PANIC" not in s.log() and "FAULT" not in gl and "WATCHDOG" not in gl, "sem PANIC/FAULT/WATCHDOG em toda a interacao")
        check("power falhou" not in s.log(), "power() nao falhou por falta de capability")
    finally:
        s.kill()

def phase2():
    print("== fase 2 (novo boot): energia -> DESLIGAR", flush=True)
    s = Session("off")
    try:
        boot(s, "fase2")
        unlock_with_keyboard(s, "fase2")
        n0 = s.mark()
        power_menu(s, 1)    # Cancelar -> Desligar
        check(s.wait_for("[fer] pedindo ao kernel para desligar", 20, n0) is not None, "o Fer pediu ao kernel para DESLIGAR")
        time.sleep(3.0)
        st = s.mon("info status", 0.5)
        check("shutdown" in st or s.qemu.poll() is not None, f"a maquina desligou (status do QEMU: {st.strip()[-60:]!r})")
        check("PANIC" not in s.log(), "sem PANIC")
    finally:
        s.kill()

phase1()
phase2()
print()
if fails:
    print(f"GUI: {len(fails)} FALHA(S)"); sys.exit(1)
print("GUI: TODOS OS CHECKS OK (capturas em build/gui-shots/)")
