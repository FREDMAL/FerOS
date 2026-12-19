#!/usr/bin/env python3
"""C22.9: APIC local desligada pelo firmware.

No Surface Go o Monitor mostrou "1 de 4 processadores ligados: sem APIC local". Um firmware pode entregar a APIC local
desligada pelo IA32_APIC_BASE (bit 11), e aí o CPUID.01H:EDX[9] diz "sem APIC". Antes o kernel desistia ali: 1
processador, sem MSI, sem o relógio da APIC. Este teste liga o QEMU com `fer.test.apic_off=1` (o kernel desliga a
APIC como um firmware faria, antes de iniciá-la) e confere que ela é religada e os outros processadores sobem.

Uso: python3 tools/qemu/test-apic-religada.py [build/feros-v0.25.0.iso]
"""
import os, re, subprocess, sys, time

ISO = sys.argv[1] if len(sys.argv) > 1 else "build/feros-v0.25.0.iso"
OUT = "build/apic-test"
os.makedirs(OUT, exist_ok=True)
fails = []

def check(ok, msg):
    print(("  ok    " if ok else "  FALHA ") + msg, flush=True)
    if not ok: fails.append(msg)

def make_iso():
    tree = f"{OUT}/iso"; iso = f"{OUT}/teste.iso"
    subprocess.run(["rm", "-rf", tree, iso], check=True)
    subprocess.run(["cp", "-al", "build/iso", tree], check=True)
    cfg = f"{tree}/boot/grub/grub.cfg"
    t = open(cfg).read().replace("set default=1", "set default=0")  # C27.4: a entrada com autotestes
    os.remove(cfg)
    i = t.index("multiboot2 /boot/feros-x86_64.elf")
    j = t.index("\n", i)
    open(cfg, "w").write(t[:j] + " fer.test.apic_off=1" + t[j:])
    mk = next((c for c in ("grub-mkrescue", "grub2-mkrescue") if subprocess.run(["which", c], capture_output=True).returncode == 0), None)
    subprocess.run([mk, "-o", iso, tree], check=True, capture_output=True)
    return iso

def main():
    iso = make_iso()
    log = f"{OUT}/serial.log"
    if os.path.exists(log): os.remove(log)
    cmd = ["qemu-system-x86_64", "-machine", "pc", "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M", "-smp", "4",
           "-cdrom", iso, "-boot", "d", "-vga", "std", "-display", "none", "-serial", f"file:{log}", "-no-reboot"]
    q = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    text = ""
    try:
        end = time.time() + 240
        while time.time() < end:
            try: text = open(log, "rb").read().decode("utf-8", "replace")
            except FileNotFoundError: text = ""
            if re.search(r"\[SMP\] kernel em \d+ processador", text) or "[SMP] sem APIC local" in text: break
            if q.poll() is not None: break
            time.sleep(0.5)
        time.sleep(3)
        text = open(log, "rb").read().decode("utf-8", "replace")
    finally:
        q.kill()
    print("== C22.9: APIC local desligada pelo firmware", flush=True)
    m = re.search(r"\[APIC\] teste: APIC local desligada .*EDX\[9\] = (\d)", text)
    check(m is not None and m.group(1) == "0", "o teste desligou a APIC e o CPUID passou a dizer 'sem APIC' (" + (m.group(0) if m else "nada") + ")")
    m = re.search(r"\[APIC\] o firmware deixou a APIC local desligada \(IA32_APIC_BASE (0x[0-9a-f]+)\): (religada|o processador nao deixou religar)", text)
    check(m is not None, "o kernel viu a APIC desligada e tentou religar pelo IA32_APIC_BASE (" + (m.group(0) if m else "nada") + ")")
    smp = re.search(r"\[SMP\] kernel em (\d+) processador", text)
    if m and m.group(2) == "religada":
        # hardware (ou um QEMU que deixe religar): tem que subir tudo
        check(smp is not None and int(smp.group(1)) == 4, "religada: os 4 processadores sobem (" + (smp.group(0) if smp else "nada") + ")")
    else:
        # o QEMU (TCG) nao deixa religar uma APIC desligada pelo MSR ("if disabled, cannot be enabled again"); o Surface
        # deixa. Aqui o que se confere e que o kernel segue com 1 processador, sem travar, e diz o motivo certo.
        print("  (o QEMU nao deixa religar a APIC pelo MSR; o hardware deixa)", flush=True)
        check("APIC local desligada e o processador nao deixou religar" in text, "o motivo exato vai para o log (e para o Monitor)")
        check(smp is not None and int(smp.group(1)) == 1, "segue com 1 processador sem travar (" + (smp.group(0) if smp else "nada") + ")")
    print("RESULTADO: " + ("TUDO OK" if not fails else f"{len(fails)} FALHA(S)"), flush=True)
    sys.exit(1 if fails else 0)

main()
