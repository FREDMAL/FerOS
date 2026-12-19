#!/usr/bin/env python3
"""C22: o kernel le a DMAR (mapa do IOMMU Intel VT-d) numa maquina q35 com `intel-iommu` e relata unidades,
dispositivos e regioes RMRR, sem ligar a traducao (etapa 6 do isolamento, primeiro passo)."""
import os, re, subprocess, sys, time
OUT = "build/iommu"; os.makedirs(OUT, exist_ok=True)
log = f"{OUT}/serial.log"
if os.path.exists(log): os.remove(log)
iso = subprocess.run(["bash", "tools/qemu/iso-autotestes.sh"], check=True, capture_output=True, text=True).stdout.strip()  # C27.4
q = subprocess.Popen(["qemu-system-x86_64", "-machine", "q35,kernel-irqchip=split", "-device", "intel-iommu,intremap=on", "-cpu", "max",
                      "-accel", "tcg,thread=multi", "-m", "1024M", "-smp", "2", "-cdrom", iso, "-boot", "d", "-display", "none",
                      "-serial", f"file:{log}", "-no-reboot", "-monitor", "none"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
text = ""
for _ in range(180):
    time.sleep(1)
    try: text = open(log, "rb").read().decode("utf-8", "replace")
    except FileNotFoundError: continue
    if "SELFTEST COMPLETE" in text: break
q.kill(); q.wait()
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok: fails.append(msg)
m = re.search(r"\[IOMMU\] DMAR: (\d+) unidade\(s\) VT-d, (\d+) dispositivo", text)
check(m is not None and int(m.group(1)) >= 1, "o kernel leu a DMAR: " + (m.group(0) if m else "nada"))
check(re.search(r"\[IOMMU\]   00:02\.0 dispositivo PCI -> unidade 0", text) is not None, "o video (00:02.0) aparece no escopo da unidade")
check("[IOMMU] traducao DESLIGADA" in text, "a traducao continua desligada (so leitura nesta etapa)")
s = re.search(r"SELFTEST COMPLETE: (\d+)/(\d+)", text)
check(s is not None and s.group(1) == s.group(2), "autotestes do kernel na q35 com IOMMU: " + (s.group(0) if s else "nao terminaram"))
check("PANIC" not in text, "sem PANIC")
print("\nIOMMU: " + ("TUDO OK" if not fails else f"{len(fails)} falha(s)"))
sys.exit(1 if fails else 0)
