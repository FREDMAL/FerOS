#!/usr/bin/env python3
"""C21: teste de AUTO-RECUPERACAO no QEMU.

Gera uma copia da ISO com parametros de teste no GRUB e derruba servicos de proposito:
  - fer.test.disk_crash=400   o 400o pedido ao driver de disco (Ring 3) faz o driver cair (escrita em endereco nulo);
                              o kernel recria o driver e repete o pedido;
  - fer.test.crash=acpi,net   a interface manda o acpi-svc (bateria/botoes) cair aos ~8 s e derruba o net-svc aos ~15 s;
                              o supervisor dela recria os dois.
Durante e depois das quedas a interface tem de responder ao pulso (Scroll Lock -> "[fer] vivo em") e nao pode cair.

Uso: python3 tools/qemu/test-selfheal.py [build/feros-v0.25.0.iso]
"""
import struct, os, re, socket, subprocess, sys, time

ISO = sys.argv[1] if len(sys.argv) > 1 else "build/feros-v0.25.0.iso"
OUT = "build/selfheal"
PARAMS = "fer.test.disk_crash=400 fer.test.crash=acpi,net,usb,audio,input,toque" + (" " + os.environ["FER_EXTRA"] if os.environ.get("FER_EXTRA") else "")
os.makedirs(OUT, exist_ok=True)
fails = []

def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok: fails.append(msg)

def make_iso():
    """ISO com os parametros de teste na 1a entrada do GRUB (a padrao): a arvore build/iso do ultimo `make iso` com o
    grub.cfg trocado, gravada pelo grub-mkrescue (como o build-iso.sh)."""
    tree = f"{OUT}/iso"; iso = f"{OUT}/teste.iso"
    subprocess.run(["rm", "-rf", tree, iso], check=True)
    subprocess.run(["cp", "-al", "build/iso", tree], check=True)
    cfg = f"{tree}/boot/grub/grub.cfg"
    t = open(cfg).read().replace("set default=1", "set default=0")  # C27.4: a entrada com autotestes
    os.remove(cfg)  # era um link para o original: grava um arquivo novo
    i = t.index("multiboot2 /boot/feros-x86_64.elf")
    j = t.index("\n", i)
    open(cfg, "w").write(t[:j] + " " + PARAMS + t[j:])
    mk = next((c for c in ("grub-mkrescue", "grub2-mkrescue") if subprocess.run(["which", c], capture_output=True).returncode == 0), None)
    subprocess.run([mk, "-o", iso, tree], check=True, capture_output=True)
    return iso

class Vm:
    def __init__(self, iso):
        self.log_path = f"{OUT}/serial.log"; self.sock_path = f"{OUT}/mon.sock"; disk = f"{OUT}/disk.img"
        for f in (self.log_path, self.sock_path, disk):
            if os.path.exists(f): os.remove(f)
        subprocess.run(["truncate", "-s", "16M", disk], check=True)
        # C22: um pendrive FAT no xHCI (o driver USB agora roda no usb-svc, em processo proprio)
        pen = f"{OUT}/pendrive.img"
        if os.path.exists(pen): os.remove(pen)
        # como um pendrive de verdade: tabela MBR com uma particao FAT32 pequena (tipo 0x0C, como o mkfs.fat -F 32 grava; ate a C21 o fatcore a lia como FAT16) a partir de 1 MiB
        subprocess.run(["truncate", "-s", "64M", pen], check=True)
        mbr = bytearray(512)
        mbr[446:462] = bytes([0, 0, 0, 0, 0x0C, 0, 0, 0]) + struct.pack("<II", 2048, 64 * 2048 - 2048)
        mbr[510:512] = b"\x55\xaa"
        with open(pen, "r+b") as f: f.write(mbr)
        part = pen + "@@1M"
        subprocess.run(["mformat", "-i", part, "-T", str(64 * 2048 - 2048), "-h", "64", "-s", "32", "-F", "-c", "8", "-v", "PENTESTE", "::"], check=True, capture_output=True)
        leia = f"{OUT}/LEIAME.TXT"
        open(leia, "w").write("arquivo de teste do pendrive (C22)\n" * 200)
        subprocess.run(["mcopy", "-i", part, leia, "::LEIAME.TXT"], check=True, capture_output=True)
        cmd = ["qemu-system-x86_64", "-machine", "pc", "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M", "-smp", os.environ.get("FER_SMP", "2"),
               "-drive", f"file={disk},format=raw,if=ide,index=0", "-cdrom", iso, "-boot", "d", "-vga", "std", "-display", "none",
               "-netdev", "user,id=n0", "-device", "e1000,netdev=n0",
               "-audiodev", "none,id=snd0", "-device", "intel-hda", "-device", "hda-output,audiodev=snd0",
               "-device", "qemu-xhci,id=xhci", "-drive", f"if=none,id=pen,format=raw,file={pen}", "-device", "usb-storage,bus=xhci.0,drive=pen",
               "-serial", f"file:{self.log_path}", "-no-reboot", "-monitor", f"unix:{self.sock_path},server,nowait"]
        self.q = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=open(f"{OUT}/qemu.err", "w"))
        self.s = None
    def log(self):
        try: return open(self.log_path, "rb").read().decode("utf-8", "replace")
        except FileNotFoundError: return ""
    def mark(self): return len(self.log())
    def wait(self, pat, t, after=0):
        end = time.time() + t
        while time.time() < end:
            m = re.search(pat, self.log()[after:])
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
    def alive(self, t=3.0):
        for _ in range(2):
            n0 = self.mark()
            self.mon("sendkey scroll_lock", 0.1)
            if self.wait(r"\[fer\] vivo em", t, n0): return True
        return False
    def kill(self):
        if self.q.poll() is None: self.q.kill(); self.q.wait()

def main():
    iso = make_iso()
    print(f"== ISO de teste: {iso} ({PARAMS})", flush=True)
    vm = Vm(iso)
    try:
        r = vm.wait(r"\[DISK\] auto-recuperacao: o driver caiu \(([^)]*)\) e foi recriado como pid (\d+) em (\d+) ms", 240)
        check(r is not None, "driver de disco: caiu de proposito e o kernel o recriou" + (f" ({r.group(3)} ms)" if r else ""))
        check(vm.wait(r"\[DISK\] teste: este pedido derruba o driver de proposito", 1) is not None, "a queda foi a do teste (pedido 400)")
        s = vm.wait(r"\[FER\] SELFTEST COMPLETE: (\d+)/(\d+)", 300)
        check(s is not None and s.group(1) == s.group(2), "autotestes do kernel todos ok DEPOIS da queda do disco: " + (s.group(0) if s else "nada"))
        check(vm.wait(r"\[fer\] primeiro quadro em", 200) is not None, "a interface subiu")
        vm.connect(); time.sleep(1)
        check(vm.wait(r"\[fer\] acpi-svc lancado", 60) is not None, "acpi-svc lancado pela interface (bateria e botoes fora dela)")
        # pulsos continuos enquanto os servicos caem: a interface nunca pode parar
        t_end = time.time() + 110
        pulses = misses = 0
        while time.time() < t_end:
            pulses += 1
            if not vm.alive(): misses += 1
            time.sleep(0.7)
            log = vm.log()
            if "acpi-svc recriado" in log and "net-svc recriado" in log and "usb-svc recriado" in log and log.count("[usb] pendrive:") >= 2 and "audio-svc recriado" in log and log.count("[fer] teste som:") >= 2 and "input-svc recriado" in log and pulses > 40: break
        log = vm.log()
        check(misses == 0, f"a interface respondeu a todos os {pulses} pulsos durante as quedas ({misses} sem resposta)")
        a = re.search(r"\[supervisor\] acpi-svc recriado em (\d+) ms depois da queda", log)
        check("teste: derrubando o acpi-svc de proposito" in log and a is not None, "acpi-svc caiu e foi recriado" + (f" em {a.group(1)} ms" if a else ""))
        check(log.count("[acpi-svc] bateria e botoes em processo proprio") >= 2, "o acpi-svc recriado subiu de novo")
        n = re.search(r"\[supervisor\] net-svc recriado em (\d+) ms depois da queda", log)
        check("teste: derrubando o net-svc de proposito" in log and n is not None, "net-svc caiu e foi recriado" + (f" em {n.group(1)} ms" if n else ""))
        check(log.count("[fer] net-svc lancado") >= 2, "o net-svc recriado subiu de novo")
        ok = vm.wait(r"\[net\] rede pronta[\s\S]*\[net\] rede pronta", 60) is not None
        check(ok, "a rede recriada pegou IP de novo (DHCP)")
        # C22: driver USB em processo proprio
        check("[fer] usb-svc lancado" in log, "usb-svc lancado pela interface (driver USB fora dela)")
        check(log.count("[usb] pendrive:") >= 1, "o usb-svc achou o pendrive")
        u = re.search(r"\[supervisor\] usb-svc recriado em (\d+) ms depois da queda", log)
        check("teste: derrubando o usb-svc de proposito" in log and u is not None, "usb-svc caiu e foi recriado" + (f" em {u.group(1)} ms" if u else ""))
        check(log.count("[usb] pendrive:") >= 2, "o pendrive voltou depois da queda (montado de novo pelo usb-svc recriado)")
        lidas = re.findall(r"\[fer\] teste usb: (\S+) -> (\d+) entradas; LEIAME.TXT -> (\d+) bytes 'arquivo de teste do pendrive", log)
        check(len(lidas) >= 2, f"a interface listou o pendrive e leu o LEIAME.TXT pelo usb-svc antes e depois da queda ({len(lidas)} vez(es))")
        grav = re.findall(r"\[fer\] teste usb: gravou Ok\(307200\) bytes em \S+; leu de volta 307200 bytes, IGUAIS", log)
        check(len(grav) >= 1, f"a interface gravou 300 KiB no pendrive pelo usb-svc e leu de volta igual ({len(grav)} vez(es))")
        # C22: som em processo proprio
        check("[fer] audio-svc lancado" in log, "audio-svc lancado pela interface (som fora dela)")
        check(re.search(r"\[audio-svc\] som em processo proprio \(C22\): som: ", log) is not None and "driver de som: NÃO" not in log, "o audio-svc ligou o HD Audio")
        s2 = re.search(r"\[supervisor\] audio-svc recriado em (\d+) ms depois da queda", log)
        check("teste: derrubando o audio-svc de proposito" in log and s2 is not None, "audio-svc caiu e foi recriado" + (f" em {s2.group(1)} ms" if s2 else ""))
        check(log.count("[audio-svc] som em processo proprio") >= 2, "o audio-svc recriado ligou o som de novo")
        tocou = [float(x) for x in re.findall(r"\[fer\] teste som: faixa embutida pelo audio-svc: posicao ([\d.]+) s, relogio [\d.]+ s", log)]
        # o HD Audio do QEMU (TCG, saida "none") consome bem mais devagar que o tempo real: basta a posicao andar
        # (o regex exige o relogio do audio: so existe com o fluxo rodando no HD Audio)
        check(len(tocou) >= 2 and min(tocou) > 0.0, f"a musica tocou pelo audio-svc (fluxo pela area compartilhada) antes e depois da queda: posicoes {tocou} s")
        # C22: toque e sensor de rotacao em processo proprio (o QEMU nao tem painel I2C: o servico procura e responde)
        check("[fer] input-svc lancado" in log, "input-svc lancado pela interface (toque e sensor fora dela)")
        i2 = re.search(r"\[supervisor\] input-svc recriado em (\d+) ms depois da queda", log)
        check("teste: derrubando o input-svc de proposito" in log and i2 is not None, "input-svc caiu e foi recriado" + (f" em {i2.group(1)} ms" if i2 else ""))
        check(log.count("[input-svc] toque e sensor de rotacao em processo proprio") >= 2, "o input-svc recriado subiu de novo")
        # C22.1: toque pelo anel compartilhado (painel sintetico no input-svc): cada gesto chega inteiro, na ordem,
        # sem toque fantasma depois de soltar
        gestos = len(re.findall(r"\[input-svc\] teste: gesto \d+ gerado", log))
        ev = re.findall(r"\[toque\] teste: interface recebeu (TOCA|SOLTA)", log)
        alterna = all(ev[i] != ev[i + 1] for i in range(len(ev) - 1)) and (not ev or ev[0] == "TOCA")
        toca, solta = ev.count("TOCA"), ev.count("SOLTA")
        check(gestos >= 5 and solta >= gestos - 1 and alterna, f"toque pelo anel: {gestos} gestos gerados, interface recebeu {toca} TOCA e {solta} SOLTA, sempre alternando")
        pos = re.findall(r"\[toque\] teste: interface recebeu TOCA em \((\d+),", log)
        check(pos and all(p == "20000" for p in pos), f"cada TOCA chega onde o dedo encostou (x=20000), nao no ultimo movimento: {sorted(set(pos))}")
        sem = len(re.findall(r"gerado \(60 movimentos, sem soltar", log))
        check(sem >= 2 and "a interface soltou por tempo" not in log, f"arrastos de meio segundo sem 'soltou' do painel ({sem}): quem solta e o input-svc; a interface nunca soltou no meio")
        gaps = [int(g) for g in re.findall(r"SOLTA em \(\d+,\d+\); \d+ movimentos no arrasto, maior intervalo (\d+) ms", log)]
        print(f"   intervalos maximos entre movimentos nos arrastos (ms): {gaps}")
        check(gaps and sorted(gaps)[len(gaps) // 2] <= 60, f"arrasto continuo: mediana do maior intervalo entre movimentos {sorted(gaps)[len(gaps) // 2] if gaps else '-'} ms (ate 60 ms)")
        check("[input-svc] toque na prioridade 100" in log, "toque acima da interface na fila do processador (prioridade 100)")
        check(vm.alive(), "a interface responde no fim")
        check("[GUI] a interface caiu" not in log, "a interface nunca caiu (o kernel nao precisou recria-la)")
        check("PANIC" not in log, "sem PANIC")
        trav = [int(x) for x in re.findall(r"\[fer\] travada: [^\n]* (\d+) ms", log[log.find("[fer] primeiro quadro em"):])]
        print(f"== travadas do laco da interface depois do primeiro quadro: {len(trav)}; pior {max(trav) if trav else 0} ms", flush=True)
        for l in re.findall(r"\[fer\] travada: [^\n]*", log)[:20]: print("   ", l)
    finally:
        vm.kill()
    print()
    if fails: print(f"AUTO-RECUPERACAO: {len(fails)} FALHA(S)"); sys.exit(1)
    print("AUTO-RECUPERACAO: TUDO OK")

if __name__ == "__main__":
    main()
