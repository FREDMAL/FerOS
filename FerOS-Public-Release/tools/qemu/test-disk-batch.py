#!/usr/bin/env python3
"""C22: compara o disco com e sem lote de setores no mesmo build.

Dois boots no QEMU (disco IDE de 16 MiB, NextFS na raiz):
  - `fer.disk.batch=1`: um setor por ida ao driver em Ring 3 (como ate a C21);
  - padrao: ate 16 setores por ida (C22).
Em cada um le do serial o autoteste do kernel que grava, confere e apaga um arquivo de 6 MiB, e as idas ao driver.
Passa se os dois boots fecham todos os autotestes, o lote leva mais de 4 setores por ida e o arquivo fica mais rapido.
"""
import os, re, subprocess, sys, time

OUT = "build/disk-batch"
os.makedirs(OUT, exist_ok=True)
fails = []


def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok:
        fails.append(msg)


def make_iso(name, params):
    tree = f"{OUT}/iso-{name}"; iso = f"{OUT}/{name}.iso"
    subprocess.run(["rm", "-rf", tree, iso], check=True)
    subprocess.run(["cp", "-al", "build/iso", tree], check=True)
    cfg = f"{tree}/boot/grub/grub.cfg"
    t = open(cfg).read().replace("set default=1", "set default=0")  # C27.4: a entrada com autotestes
    os.remove(cfg)
    i = t.index("multiboot2 /boot/feros-x86_64.elf")
    j = t.index("\n", i)
    open(cfg, "w").write(t[:j] + (" " + params if params else "") + t[j:])
    mk = next((c for c in ("grub-mkrescue", "grub2-mkrescue") if subprocess.run(["which", c], capture_output=True).returncode == 0), None)
    subprocess.run([mk, "-o", iso, tree], check=True, capture_output=True)
    return iso


def boot(name, params):
    iso = make_iso(name, params)
    log = f"{OUT}/{name}.log"; disk = f"{OUT}/{name}.img"
    for f in (log, disk):
        if os.path.exists(f):
            os.remove(f)
    subprocess.run(["truncate", "-s", "16M", disk], check=True)
    cmd = ["qemu-system-x86_64", "-machine", "pc", "-cpu", "max", "-accel", "tcg,thread=multi", "-m", "1024M", "-smp", "2",
           "-drive", f"file={disk},format=raw,if=ide,index=0", "-cdrom", iso, "-boot", "d", "-vga", "std", "-display", "none",
           "-serial", f"file:{log}", "-no-reboot", "-monitor", "none"]
    q = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    text = ""
    end = time.time() + 300
    while time.time() < end:
        time.sleep(1)
        try:
            text = open(log, "rb").read().decode("utf-8", "replace")
        except FileNotFoundError:
            continue
        if "SELFTEST COMPLETE" in text and "[DISK] C22:" in text:
            break
    q.kill(); q.wait()
    st = re.search(r"SELFTEST COMPLETE: (\d+)/(\d+)", text)
    ms = re.search(r"arquivo de 6 MiB gravado, conferido e apagado em (\d+) ms", text)
    trips = re.search(r"\[DISK\] C22: (\d+) idas ao driver levaram (\d+) setores", text)
    return st, ms, trips


def main():
    res = {}
    for name, params in (("um-setor", "fer.disk.batch=1"), ("lote", "")):
        print(f"== boot '{name}' {params or '(padrao)'}", flush=True)
        st, ms, trips = boot(name, params)
        check(st is not None and st.group(1) == st.group(2), f"{name}: autotestes do kernel " + (st.group(0) if st else "nao terminaram"))
        check(ms is not None, f"{name}: arquivo de 6 MiB " + (f"em {ms.group(1)} ms" if ms else "sem medida"))
        if trips:
            t, s = int(trips.group(1)), int(trips.group(2))
            print(f"  {name}: {t} idas ao driver, {s} setores ({s / max(t, 1):.1f} por ida)", flush=True)
        res[name] = (int(ms.group(1)) if ms else None, trips)
    (a, ta), (b, tb) = res["um-setor"], res["lote"]
    if tb:
        t, s = int(tb.group(1)), int(tb.group(2))
        check(s / max(t, 1) > 4, f"o lote leva {s / max(t, 1):.1f} setores por ida (mais de 4)")
    if a and b:
        check(b < a, f"arquivo de 6 MiB: {a} ms -> {b} ms ({100 - b * 100 // a}% menos)")
        if ta and tb:
            print(f"== idas ao driver: {ta.group(1)} -> {tb.group(1)}", flush=True)
    print("\nDISCO EM LOTE: " + ("TUDO OK" if not fails else f"{len(fails)} falha(s)"))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
