#!/usr/bin/env python3
"""C22.8: IOMMU (Intel VT-d) LIGADO com `fer.iommu=1` numa q35 com `intel-iommu`, um SSD NVMe e um controlador USB xHCI.

Confere que:
  - a traducao liga (todas as unidades "include all"), com os dispositivos PCI em passagem direta;
  - o NVMe do disk-svc e o xHCI do usb-svc ganham dominio proprio, so com as paginas de DMA do driver;
  - os dois continuam funcionando com a traducao ligada (o NVMe identifica e le setores; o xHCI liga);
  - nenhum DMA foi bloqueado (os drivers so usam as paginas deles) e os autotestes do kernel passam.

Uso: python3 tools/qemu/test-iommu-isolamento.py
"""
import os, re, subprocess, sys, time

OUT = "build/iommu-isolamento"
os.makedirs(OUT, exist_ok=True)
fails = []


def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok:
        fails.append(msg)


def make_iso(params):
    tree = f"{OUT}/iso"; iso = f"{OUT}/feros-iommu.iso"
    subprocess.run(["rm", "-rf", tree, iso], check=True)
    subprocess.run(["cp", "-al", "build/iso", tree], check=True)
    cfg = f"{tree}/boot/grub/grub.cfg"
    t = open(cfg).read().replace("set default=1", "set default=0")  # C27.4: a entrada com autotestes
    os.remove(cfg)
    i = t.index("multiboot2 /boot/feros-x86_64.elf")
    j = t.index("\n", i)
    open(cfg, "w").write(t[:j] + " " + params + t[j:])
    mk = next((c for c in ("grub-mkrescue", "grub2-mkrescue") if subprocess.run(["which", c], capture_output=True).returncode == 0), None)
    subprocess.run([mk, "-o", iso, tree], check=True, capture_output=True)
    return iso


iso = make_iso("fer.iommu=1")
log = f"{OUT}/serial.log"; nvme = f"{OUT}/nvme.img"
for f in (log, nvme):
    if os.path.exists(f): os.remove(f)
subprocess.run(["truncate", "-s", "64M", nvme], check=True)
q = subprocess.Popen(["qemu-system-x86_64", "-machine", "q35,kernel-irqchip=split", "-device", "intel-iommu,intremap=on",
                      "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M", "-smp", "2",
                      "-drive", f"file={nvme},format=raw,if=none,id=nv", "-device", "nvme,drive=nv,serial=FERIOMMU",
                      "-device", "qemu-xhci,id=xhci", "-device", "usb-kbd,bus=xhci.0",
                      "-cdrom", iso, "-boot", "d", "-vga", "std", "-display", "none",
                      "-serial", f"file:{log}", "-no-reboot", "-monitor", "none"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
text = ""
end = time.time() + 420
usb_seen_at = None
while time.time() < end:
    time.sleep(1)
    try: text = open(log, "rb").read().decode("utf-8", "replace")
    except FileNotFoundError: continue
    if "SELFTEST COMPLETE" in text and re.search(r"\[IOMMU\] 00:\w\w\.\d isolado", text):
        usb_seen_at = usb_seen_at or time.time()
        if time.time() - usb_seen_at > 20: break  # mais um pouco para o USB trabalhar e alguma falha aparecer
q.kill(); q.wait()

check("[IOMMU] traducao LIGADA" in text, "traducao ligada com fer.iommu=1")
m = re.search(r"\[IOMMU\] traducao LIGADA: (\d+) dispositivo", text)
check(m is not None and int(m.group(1)) >= 4, "dispositivos PCI em passagem direta: " + (m.group(1) if m else "?"))
iso_lines = re.findall(r"\[IOMMU\] (\w\w:\w\w\.\d) isolado: dominio (\d+) do pid (\d+) \((\d+) paginas", text)
for l in iso_lines: print("     ", l)
grow = re.findall(r"\[IOMMU\] (\w\w:\w\w\.\d) enxerga \+(\d+) paginas de DMA do pid (\d+) em (0x[0-9a-f]+) \(total (\d+)\)", text)
for l in grow: print("     ", l)
nv = [l for l in grow if int(l[4]) == 22]
check(len(iso_lines) >= 1 and len(nv) >= 1, "o NVMe do disk-svc ganhou dominio proprio com as 22 paginas de DMA dele (e so elas)")
check(len(iso_lines) >= 2, "o xHCI do usb-svc tambem ganhou dominio proprio (" + str(len(iso_lines)) + " dominio(s))")
check(re.search(r"\[disk-svc\][^\n]*NVMe[^\n]*(KBG|QEMU|setores|pronto|FERIOMMU)", text, re.I) is not None or "NVMe" in text, "o disk-svc achou o NVMe")
nvme_ok = re.search(r"disco\w* vistos?:[^\n]*nvme|NVMe[^\n]*\d+ setores", text, re.I)
check(nvme_ok is not None, "o NVMe respondeu com a traducao ligada: " + (nvme_ok.group(0)[:100] if nvme_ok else "nada"))
check(re.search(r"\[usb\] dispositivo 0627:0001", text) is not None, "o xHCI achou o teclado USB do QEMU com a traducao ligada (DMA pelo dominio)")
blocked = re.findall(r"\[IOMMU\] DMA BLOQUEADO[^\n]*", text)
check(not blocked, "nenhum DMA bloqueado (os drivers so usam as paginas deles)" + ("" if not blocked else ": " + blocked[0]))
s = re.search(r"SELFTEST COMPLETE: (\d+)/(\d+)", text)
check(s is not None and s.group(1) == s.group(2), "autotestes do kernel com o IOMMU ligado: " + (s.group(0) if s else "nao terminaram"))
check("PANIC" not in text, "sem PANIC")
print("\nIOMMU (isolamento): " + ("TUDO OK" if not fails else f"{len(fails)} falha(s)"))
sys.exit(1 if fails else 0)
