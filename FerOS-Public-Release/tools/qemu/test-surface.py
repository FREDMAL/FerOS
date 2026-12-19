#!/usr/bin/env python3
"""C27.4: o boot parava em 0% no Surface Go. Imita no QEMU (UEFI, q35, 4 processadores, 4 GB, midia USB) o que o
aparelho tem de diferente e confere que o FerOS chega a interface em cada caso:

  1. rapido     a ISO como ela sai do `make iso`
  2. sem-pit    o 8254 nao interrompe (o chipset Sunrise Point pode vir com ele desligado)
  3. tsc        relogio sob demanda pelo TSC (o do Surface) com os autotestes: um teste de tempo reprovado nao segura a tela
  4. sem-pit-autotestes   os dois juntos: o teste do ping-pong infinito tem prazo
  5. vetores    interrupcao espuria do PIC, vetor sem dono e NMI no kernel
  6. parada     um panico aparece na TELA (o aparelho nao tem serial)

Uso: python3 tools/qemu/test-surface.py [caso ...]   (depois de `make iso`; capturas em build/surface/*.ppm)
Nao substitui o aparelho: o QEMU nao tem o TSC-deadline, o C6 nem o firmware do Surface.
"""
import os, re, shutil, socket, subprocess, sys, time

os.chdir(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
OUT = "build/surface"
os.makedirs(OUT, exist_ok=True)
OVMF = [("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"), ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"),
        ("/usr/share/edk2/ovmf/OVMF_CODE.fd", "/usr/share/edk2/ovmf/OVMF_VARS.fd"), ("/usr/share/edk2/x64/OVMF_CODE.4m.fd", "/usr/share/edk2/x64/OVMF_VARS.4m.fd")]
fw = next((p for p in OVMF if all(map(os.path.exists, p))), None)
if not fw: sys.exit("falta o OVMF (Fedora: edk2-ovmf; Debian/Ubuntu: ovmf)")
MK = next((c for c in ("grub-mkrescue", "grub2-mkrescue") if shutil.which(c)), None)
if not MK or not os.path.exists("build/iso/boot/grub/grub.cfg"): sys.exit("rode `make iso` antes")
fails = []


def check(ok, msg):
    print(("  ok    " if ok else "  FALHA ") + msg, flush=True)
    if not ok: fails.append(msg)


def make_iso(name, args, default):
    tree, iso = f"{OUT}/iso-{name}", f"{OUT}/{name}.iso"
    subprocess.run(["rm", "-rf", tree, iso], check=True)
    subprocess.run(["cp", "-al", "build/iso", tree], check=True)
    cfg = f"{tree}/boot/grub/grub.cfg"
    t = open(cfg).read()
    os.remove(cfg)
    t = re.sub(r"(?m)^set default=.*", f"set default={default}", t).replace("multiboot2 /boot/feros-x86_64.elf", f"multiboot2 /boot/feros-x86_64.elf {args}")
    open(cfg, "w").write(t)
    subprocess.run([MK, "-o", iso, tree], check=True, capture_output=True)
    subprocess.run(["rm", "-rf", tree], check=True)
    return iso


def boot(name, iso, machine, stop, timeout=180):
    log, mon, var = f"{OUT}/{name}.log", f"{OUT}/{name}.sock", f"{OUT}/{name}.vars"
    for f in (log, mon):
        if os.path.exists(f): os.remove(f)
    shutil.copy(fw[1], var)
    q = subprocess.Popen(["qemu-system-x86_64", "-accel", "tcg,thread=multi", "-machine", machine, "-cpu", "max", "-smp", "4", "-m", "4G",
                          "-drive", f"if=pflash,format=raw,readonly=on,file={fw[0]}", "-drive", f"if=pflash,format=raw,file={var}",
                          "-device", "qemu-xhci", "-drive", f"if=none,id=u,format=raw,readonly=on,file={iso}", "-device", "usb-storage,drive=u",
                          "-display", "none", "-serial", f"file:{log}", "-monitor", f"unix:{mon},server,nowait", "-no-reboot"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    t0, text = time.time(), ""
    while time.time() - t0 < timeout and q.poll() is None:
        try: text = open(log, "rb").read().decode("utf-8", "replace")
        except FileNotFoundError: pass
        if re.search(stop, text): break
        time.sleep(0.5)
    time.sleep(1)
    shot = os.path.abspath(f"{OUT}/{name}.ppm")
    try:
        s = socket.socket(socket.AF_UNIX); s.connect(mon); time.sleep(0.2)
        s.sendall(f"screendump {shot}\n".encode()); time.sleep(1.5)
    except OSError: pass
    q.kill(); q.wait()
    return open(log, "rb").read().decode("utf-8", "replace") if os.path.exists(log) else "", shot


def bright_red(ppm):
    """Pixels avermelhados (o titulo da tela de parada) na captura."""
    b = open(ppm, "rb").read()
    m = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", b)
    px = b[m.end():]
    return sum(1 for i in range(0, len(px) - 2, 3) if px[i] > 220 and 60 < px[i + 1] < 130 and px[i + 2] < 120)


UP = r"\[fer\] boot: animacao terminou|\[FER PANIC\]|\[PANIC\]"
CASES = {
    "rapido": ("", None, "q35"), "sem-pit": ("", None, "q35,pit=off"), "tsc": ("fer.tickless=1", 0, "q35"),
    "sem-pit-autotestes": ("", 0, "q35,pit=off"), "vetores": ("fer.test.stray=1", None, "q35"), "parada": ("fer.test.panic=1", None, "q35"),
}
for name in sys.argv[1:] or CASES:
    args, default, machine = CASES[name]
    print(f"== {name} ({machine}{'; ' + args if args else ''})", flush=True)
    text, shot = boot(name, make_iso(name, args, 1 if default is None else default), machine, UP)
    if name == "parada":
        check("[FER PANIC]" in text, "o kernel entrou em panico de proposito")
        check(os.path.exists(shot) and bright_red(shot) > 200, "o motivo aparece na tela")
        continue
    check("[fer] boot: animacao terminou" in text, "a interface subiu")
    check("PANIC" not in text, "sem panico")
    m = re.search(r"\[TEMPO\] TSC a (\d+) kHz medido pelo ([^;\n]*); PIT (\w+)", text)
    check(m is not None and "timer do ACPI" in m.group(2), "relogio medido sem o PIT: " + (m.group(0) if m else "nada"))
    if name.startswith("sem-pit"):
        check(m is not None and m.group(3) == "MUDO" and "[TEMPO] relogio sob demanda: TSC" in text, "PIT mudo percebido; o TSC assumiu")
    check(re.search(r"\[SMP\] 4 de 4 processador", text) is not None, "4 processadores")
    if default == 0:
        s = re.search(r"SELFTEST COMPLETE: (\d+)/(\d+)", text)
        check(s is not None, "autotestes terminaram: " + (s.group(0) if s else "NAO"))
    if name == "vetores": check("0x27, 0x91 e NMI sem dono atendidas" in text, "interrupcoes sem dono nao derrubam o kernel")
print("\nSURFACE (imitado no QEMU): " + ("TUDO OK" if not fails else f"{len(fails)} FALHA(S)"))
sys.exit(1 if fails else 0)
