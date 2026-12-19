#!/usr/bin/env python3
"""C22.8: compositor (display-svc) como caminho padrao.

Boot da ISO com `fer.test.compositor=1`:
  - o display-svc nasce no boot e fica dono da tela; sem janelas, modo direto (a interface escreve na tela);
  - abre uma janela de aplicativo: o servidor volta a compor, a interface vai para a camada e manda dano por
    retangulo (bem menor que a tela inteira);
  - fecha a janela: volta ao modo direto. Sem PANIC.

Uso: python3 tools/qemu/test-compositor.py
"""
import os, re, subprocess, sys, time

OUT = "build/compositor"
os.makedirs(OUT, exist_ok=True)
fails = []


def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok: fails.append(msg)


tree = f"{OUT}/iso"; iso = f"{OUT}/teste.iso"
subprocess.run(["rm", "-rf", tree, iso], check=True)
subprocess.run(["cp", "-al", "build/iso", tree], check=True)
cfg = f"{tree}/boot/grub/grub.cfg"
t = open(cfg).read().replace("set default=1", "set default=0"); os.remove(cfg)  # C27.4: a entrada com autotestes
i = t.index("multiboot2 /boot/feros-x86_64.elf"); j = t.index("\n", i)
open(cfg, "w").write(t[:j] + " fer.test.compositor=1" + t[j:])
mk = next(c for c in ("grub-mkrescue", "grub2-mkrescue") if subprocess.run(["which", c], capture_output=True).returncode == 0)
subprocess.run([mk, "-o", iso, tree], check=True, capture_output=True)
log = f"{OUT}/serial.log"
if os.path.exists(log): os.remove(log)
q = subprocess.Popen(["qemu-system-x86_64", "-machine", "pc", "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M", "-smp", "2",
                      "-cdrom", iso, "-boot", "d", "-vga", "std", "-display", "none", "-serial", f"file:{log}", "-no-reboot", "-monitor", "none"],
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
text = ""
end = time.time() + 360
while time.time() < end:
    time.sleep(2)
    try: text = open(log, "rb").read().decode("utf-8", "replace")
    except FileNotFoundError: continue
    if "[cteste] depois de fechar" in text or "PANIC" in text or "[cteste] janela recusada" in text: break
q.kill(); q.wait()

check("[fer] display-svc (compositor) iniciado" in text, "display-svc iniciado no boot")
check("[app-server] DONO DA TELA" in text, "o display-svc ficou dono da tela")
check("[fer] compositor: sem janelas, interface direto na tela" in text, "sem janelas: modo direto (a interface escreve na tela, sem copia extra)")
check("[app-server] janela de aplicativo: compondo de novo" in text, "janela aberta: o servidor volta a compor")
check("[fer] compositor: janela aberta, interface na camada" in text, "janela aberta: a interface vai para a camada")
m = re.search(r"\[cteste\] com a janela: modo direto=(\w+) quadros de dano=(\d+) \(por retangulo (\d+)\), pixels de dano=(\d+)", text)
scr = re.search(r"\[app-server\] DONO DA TELA: (\d+)x(\d+)", text)
if m and scr:
    frames, rects, px = int(m.group(2)), int(m.group(3)), int(m.group(4))
    full = int(scr.group(1)) * int(scr.group(2))
    print(f"     quadros de dano: {frames}, por retangulo: {rects}, media {px // max(rects, 1)} px por quadro (tela inteira: {full} px)")
    check(m.group(1) == "false" and rects >= 1, "com a janela: fora do modo direto e com dano por retangulo")
    check(rects >= 2 and px // max(rects, 1) < full // 2, "o dano medio e menor que meia tela (so o que mudou vai para a tela)")
else:
    check(False, "medicao do dano com a janela: " + ("sem log do teste" if not m else "sem tamanho da tela"))
check(re.search(r"\[cteste\] depois de fechar: modo direto=true", text) is not None, "janela fechada: volta ao modo direto")
check("PANIC" not in text, "sem PANIC")
print("\nCOMPOSITOR: " + ("TUDO OK" if not fails else f"{len(fails)} falha(s)"))
sys.exit(1 if fails else 0)
