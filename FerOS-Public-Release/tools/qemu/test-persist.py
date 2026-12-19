#!/usr/bin/env python3
"""C22.4: as configuracoes do FerOS INSTALADO sobrevivem ao reinicio.

Usa o disco que o `make test-install` (ou `--alvo nvme`) deixou instalado em build/install-test, copia para
build/persist-test e liga o teste de persistencia do shell (`fer.test.persist=1`, acrescentado ao boot.cfg do slot ativo
na EFI pelo mtools). Cada boot o shell conta o que voltou do disco, muda tudo pelos mesmos caminhos da interface e
reinicia pelo SYS_POWER (antes, o cache dos discos e descarregado pelo SYS_BLK_IO):

  boot 0: padrao; muda papel de parede (predefinido 3), brilho 42 %, volume 27 %, apagar a tela "Nunca"
  boot 1: confere os quatro; troca o papel de parede por uma FOTO (640x400) e o brilho para 77 %
  boot 2: confere a foto (mesmos pixels: hash FNV) e o brilho 77 %; volume e "apagar" continuam

Uso: python3 tools/qemu/test-persist.py [--alvo ide|nvme]
"""
import argparse, os, re, shutil, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SRC = os.path.join(ROOT, "build", "install-test")
B = os.path.join(ROOT, "build", "persist-test")
sys.path.insert(0, os.path.join(ROOT, "tools", "qemu"))
FAILS = []

def ok(cond, what):
    print(("  ok   " if cond else "  FALHA ") + what)
    if not cond: FAILS.append(what)

def load_install_helpers():
    import importlib.util
    spec = importlib.util.spec_from_file_location("ti", os.path.join(ROOT, "tools", "qemu", "test-install.py"))
    m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
    m.B = B  # logs e variaveis UEFI desta rodada em build/persist-test
    return m

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--alvo", choices=["ide", "nvme"], default="ide")
    a = ap.parse_args()
    ti = load_install_helpers()
    os.makedirs(B, exist_ok=True)
    name = "alvo.img" if a.alvo == "ide" else f"alvo-{a.alvo}.img"
    src = os.path.join(SRC, name)
    if not os.path.exists(src): sys.exit(f"falta {src}: rode antes o make test-install{'' if a.alvo == 'ide' else '-' + a.alvo}")
    d1 = os.path.join(B, name)
    shutil.copy(src, d1)
    vars_name = "OVMF_VARS.fd" if a.alvo == "ide" else f"OVMF_VARS-{a.alvo}.fd"
    ti.VARS[0] = vars_name
    if os.path.exists(os.path.join(SRC, vars_name)): shutil.copy(os.path.join(SRC, vars_name), os.path.join(B, vars_name))
    parts = ti.gpt_parts(d1)
    ok(parts is not None and len(parts) >= 2, f"disco instalado com GPT ({len(parts or [])} particoes)")
    esp = parts[0][1] * 512
    env = (ti.mtype(d1, esp, "/boot/grub/grubenv") or b"").decode("latin-1")
    slot = (re.search(r"^fer_slot=([AB])", env, re.M) or [None, "A"])[1]
    cfg = (ti.mtype(d1, esp, f"/feros/{slot}/boot.cfg") or b"").decode()
    ok(f"fer.slot={slot}" in cfg, f"boot.cfg do slot {slot} lido da EFI")
    cfg = re.sub(rf"(fer\.slot={slot})", r"\1 fer.test.persist=1", cfg, count=1)
    tmp = os.path.join(B, "boot.cfg"); open(tmp, "w").write(cfg)
    ok(ti.mput(d1, esp, tmp, f"/feros/{slot}/boot.cfg"), "teste de persistencia ligado no boot.cfg (fer.test.persist=1)")
    # C22.8: uma configuracao no lugar antigo (/downloads, como ate a C22.7) tem que ir para /config no 1o boot
    data = [p for p in parts if p[1] != parts[0][1]][0]
    legacy = os.path.join(B, "nucleos.cfg"); open(legacy, "w").write("auxiliares=1\n")
    penv = dict(os.environ, FER_IMG=d1, FER_IMG_LBA=str(data[1]), FER_IMG_SECTORS=str(data[2] - data[1] + 1), FER_PUT=legacy,
                FER_PUT_DST="downloads/nucleos.cfg", RUSTUP_TOOLCHAIN=os.environ.get("RUSTUP_TOOLCHAIN", "stable-x86_64-unknown-linux-gnu"))
    r = subprocess.run(["cargo", "test", "--ignore-rust-version", "--release", "-p", "fer-kernel", "--lib", "c225_grava_arquivo_na_imagem", "--", "--ignored", "--nocapture"],
                       cwd=ROOT, env=penv, capture_output=True, text=True)
    ok(r.returncode == 0 and "gravado downloads/nucleos.cfg" in r.stdout, "configuracao antiga gravada em /downloads (formato C22.7)" + ("" if r.returncode == 0 else ": " + r.stderr[-400:]))
    # o disco veio do test-install: o estado de teste (contador) comeca do zero, mas as configuracoes de antes ficam
    pat = r"\[persist\] boot (\d+): papel=(\d+) foto=(\S+) brilho=(\d+) volume=(\d+) apagar=(\d+)"
    seen = []
    for n in range(3):
        print(f"== boot {n}")
        vm = ti.Vm(f"boot{n}", ti.alvo_args(a.alvo, d1, False), uefi=True)
        r = vm.wait(pat, 600)
        ok(r is not None, "o shell contou o que voltou do disco: " + (r.group(0) if r else "nada"))
        if r is None: vm.kill(); break
        seen.append(r)
        root = re.search(r"\[prefs\] armazenamento: raiz=(\S+) (PERSISTE|NAO persiste)", vm.text())
        ok(root is not None and root.group(2) == "PERSISTE", "raiz no disco: " + (root.group(0) if root else "sem log"))
        if n == 0:
            mig = re.search(r"\[fer\] configuracoes: (\d+) movidas de /downloads para /config, \d+ sobras apagadas, (\d+) falharam", vm.text())
            ok(mig is not None and int(mig.group(1)) >= 1 and mig.group(2) == "0", "configuracoes migradas para /config: " + (mig.group(0) if mig else "sem log"))
            nuc = re.search(r"\[fer\] nucleos: (\d+) auxiliar", vm.text())
            ok(nuc is not None and nuc.group(1) == "1", "a configuracao antiga (nucleos.cfg, auxiliares=1) foi lida de /config: " + (nuc.group(0) if nuc else "sem log"))
            mud = vm.wait(r"\[persist\] mudou: papel=3 brilho=42 volume=27 apagar=9", 120)
            ok(mud is not None, "mudou papel de parede, brilho, volume e apagar a tela")
            ok(vm.wait(r"\[prefs\] gravado: brilho 42% volume 27%", 60) is not None, "brilho e volume gravados depois de parar de mudar")
        elif n == 1:
            g = r.groups()
            ok(g[0] == "1" and g[1] == "3" and g[3] == "42" and g[4] == "27" and g[5] == "9",
               f"tudo voltou depois de reiniciar: papel {g[1]} (3) brilho {g[3]} (42) volume {g[4]} (27) apagar {g[5]} (9)")
            mud = vm.wait(r"\[persist\] mudou: foto=(\S+) brilho=77", 120)
            ok(mud is not None, "trocou para uma foto: " + (mud.group(0) if mud else "nada"))
            foto = mud.group(1) if mud else "?"
            g2 = vm.wait(r"\[fer\] papel de parede: \d+ \(foto\), gravado no disco", 60)
            ok(g2 is not None, "a foto foi gravada no disco (wallpaper.qoi)")
        else:
            g = r.groups()
            ok(g[2] == foto, f"a mesma foto voltou depois de reiniciar: {g[2]} (esperado {foto})")
            ok(g[3] == "77" and g[4] == "27" and g[5] == "9", f"brilho {g[3]} (77), volume {g[4]} (27), apagar {g[5]} (9)")
            ok(vm.wait(r"\[persist\] fim", 60) is not None, "teste terminou")
            vm.kill()
            break
        ok(vm.wait(r"\[POWER\] pid \d+ pediu reiniciar", 60) is not None, "reiniciou pelo SYS_POWER")
        d = re.search(r"\[prefs\] discos descarregados antes de reiniciar em \d+ ms:([^\n]*)", vm.text())
        disk_ok = d is not None and "erro" not in d.group(1) and (" 0=ok" if a.alvo == "ide" else " 2=ok") in d.group(1)
        ok(disk_ok,
           "o cache do disco foi descarregado antes de reiniciar: " + (d.group(0) if d else "sem log"))
        time.sleep(2)
        vm.kill()
    print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
    sys.exit(1 if FAILS else 0)

if __name__ == "__main__":
    main()
