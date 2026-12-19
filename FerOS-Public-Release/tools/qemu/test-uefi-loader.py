#!/usr/bin/env python3
"""C22.8: carregador UEFI do FerOS (sem GRUB) no disco instalado pelo `make test-install`.

Monta uma copia do disco com `\\EFI\\BOOT\\BOOTX64.EFI` = carregador do FerOS e o GRUB em `\\feros\\A\\grubx64.efi`
(como o Instalador da C22.8 grava) e confere, no OVMF:
  1. o carregador sobe o slot A direto (sem GRUB): mensagem dele, `fer.boot=uefi` na linha do kernel, framebuffer da
     GOP, mapa EFI aceito (pool automatico de frames), interface no ar e boot confirmado (contador zerado no grubenv);
  2. versao nova (`fer_try=B` sem slot B instalado): o carregador nao acha o kernel do B e passa ao GRUB;
  3. duas falhas seguidas do carregador (`fer_uefi_fail=2`): passa ao GRUB, que sobe o FerOS do mesmo jeito.

Uso: python3 tools/qemu/test-uefi-loader.py   (depois de make iso e make test-install)
"""
import importlib.util, os, re, shutil, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
spec = importlib.util.spec_from_file_location("ti", "tools/qemu/test-install.py")
ti = importlib.util.module_from_spec(spec)
sys.argv = [sys.argv[0]]
B = "build/uefi-loader"
os.makedirs(B, exist_ok=True)
fails = []


def ok(c, msg):
    print(("  ok   " if c else "  FALHA ") + msg, flush=True)
    if not c: fails.append(msg)


def mtools(*a, inp=None):
    return subprocess.run(list(a), capture_output=True, input=inp)


src = "build/install-test/alvo.img"
if not os.path.exists(src): sys.exit("rode make test-install antes (disco instalado em " + src + ")")
r = subprocess.run(["bash", "tools/build/build-uefi-loader.sh"], capture_output=True, text=True)
ok(r.returncode == 0, "carregador compilado: " + (r.stdout.strip().splitlines()[-1] if r.stdout.strip() else r.stderr[-300:]))

# parte do test-install sem rodar o teste: so as funcoes
src_code = open("tools/qemu/test-install.py").read()
head = src_code[:src_code.index("\ndef main():")]
g = {"__file__": os.path.abspath("tools/qemu/test-install.py")}
exec(compile(head, "test-install-head", "exec"), g)
g["B"] = B
gpt_parts = g["gpt_parts"]; Vm = g["Vm"]; VARS = g.get("VARS")


def prepare(name, env_extra="", drop_b=False):
    d = f"{B}/{name}.img"
    shutil.copy(src, d)
    esp = gpt_parts(d)[0][1] * 512
    i = f"{d}@@{esp}"
    grub = f"{B}/grubx64.efi"
    if not os.path.exists(grub) or os.path.getsize(grub) < 100000:
        mtools("mcopy", "-o", "-i", i, "::/EFI/BOOT/BOOTX64.EFI", grub)
        if os.path.getsize(grub) < 100000:  # o disco ja tem o carregador do FerOS: o GRUB esta no slot
            mtools("mcopy", "-o", "-i", i, "::/feros/A/grubx64.efi", grub)
    for a, b in (("build/FERLOAD.EFI", "::/EFI/BOOT/BOOTX64.EFI"), (grub, "::/feros/A/grubx64.efi"),
                 ("target/x86_64-unknown-none/release/feros-x86_64-boot", "::/feros/A/feros-x86_64.elf"),
                 ("build/gui.nximg", "::/feros/A/gui.nximg"), ("build/display.nximg", "::/feros/A/display.nximg")):
        r = mtools("mcopy", "-o", "-i", i, a, b)
        assert r.returncode == 0, r.stderr
    if drop_b:  # slot B sem kernel (ou com um kernel antigo, sem a entrada de 64 bits): o carregador passa ao GRUB
        mtools("mdel", "-i", i, "::/feros/B/feros-x86_64.elf")
    env = mtools("mtype", "-i", i, "::/boot/grub/grubenv").stdout.decode("latin1")
    lines = [l for l in env.split("\n") if l and not l.startswith("#")]
    for kv in env_extra.split():
        k = kv.split("=")[0]
        lines = [l for l in lines if not l.startswith(k + "=")] + ([kv] if not kv.endswith("=") else [])
    text = "# GRUB Environment Block\n" + "".join(l + "\n" for l in lines)
    blk = text.encode() + b"#" * (1024 - len(text))
    open(f"{B}/grubenv", "wb").write(blk)
    mtools("mcopy", "-o", "-i", i, f"{B}/grubenv", "::/boot/grub/grubenv")
    return d, i


def grubenv(i):
    return mtools("mtype", "-i", i, "::/boot/grub/grubenv").stdout.decode("latin1")


def boot(name, disk, wait, timeout=240):
    if VARS:
        vf = os.path.join(B, VARS[0])
        if os.path.exists(vf): os.remove(vf)
    vm = Vm(name, ["-drive", f"file={disk},format=raw,if=ide"], uefi=True)
    m = vm.wait(wait, timeout)
    time.sleep(8)
    vm.kill()
    return vm.text(), m


print("== 1. carregador do FerOS sobe o slot A direto")
d, i = prepare("direto", "fer_uefi_fail=")
t0 = time.time()
text, m = boot("1-direto", d, r"boot no slot A confirmado|PANIC", 360)
ok("FerOS: subindo o slot A pelo carregador UEFI" in text, "mensagem do carregador (sem GRUB no caminho)")
ok("GNU GRUB" not in text and "passando ao GRUB" not in text, "o GRUB nao rodou")
cmd = re.search(r"\[BOOT\] carregador: FerOS UEFI[^\n]*fer\.slot=A[^\n]*fer\.boot=uefi", text)
ok(cmd is not None, "linha do kernel montada pelo carregador: " + (cmd.group(0)[:80] if cmd else "nao achei fer.boot=uefi"))
fb = re.search(r"\[PANEL\] modo ativo do firmware: (\d+)x(\d+)", text)
ok(fb is not None, "framebuffer da GOP entregue ao kernel: " + (fb.group(0) if fb else "nenhum"))
pool = re.search(r"\[MM\] RAM: pool de frames (\d+) MiB \(C3\.128", text)
ok(pool is not None, "mapa EFI aceito: pool automatico de frames " + (pool.group(1) + " MiB" if pool else "BLOQUEADO"))
ok(re.search(r"\[fer\] boot: animacao terminou", text) is not None, "a interface subiu")
ok("PANIC" not in text, "sem PANIC")
time.sleep(1)
env = grubenv(i)
conf = "boot no slot A confirmado" in text
ok(conf and "fer_uefi_fail" not in env, "boot confirmado pelo FerOS: contador do carregador zerado no grubenv" + ("" if conf else " (sem confirmacao no log)"))

print("== 2. versao nova sem kernel no slot B: o carregador passa ao GRUB")
d, i = prepare("sem-b", "fer_try=B fer_uefi_fail=", drop_b=True)
text, m = boot("2-sem-b", d, r"\[fer\] boot: animacao terminou|PANIC", 300)
ok("passando ao GRUB" in text, "carregador passou ao GRUB quando o slot B nao tem kernel")
ok(re.search(r"\[fer\] boot: animacao terminou", text) is not None, "o FerOS subiu pelo GRUB de reserva")

print("== 3. duas falhas seguidas do carregador: GRUB")
d, i = prepare("falhas", "fer_uefi_fail=2")
text, m = boot("3-falhas", d, r"\[fer\] boot: animacao terminou|PANIC", 300)
ok("nao confirmou os ultimos boots" in text and "passando ao GRUB" in text, "carregador passou ao GRUB depois de 2 boots sem confirmacao")
ok(re.search(r"\[fer\] boot: animacao terminou", text) is not None and re.search(r"\[BOOT\] carregador: GRUB", text) is not None, "o FerOS subiu pelo GRUB (carregador: GRUB)")

print("\nCARREGADOR UEFI: " + ("TUDO OK" if not fails else f"{len(fails)} falha(s)"))
sys.exit(1 if fails else 0)
