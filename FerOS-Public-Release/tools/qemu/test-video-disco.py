#!/usr/bin/env python3
"""C22.5: o video guardado no disco do sistema INSTALADO comeca logo (antes: o arquivo inteiro era lido para a RAM antes
do primeiro quadro).

Usa o disco instalado pelo `make test-install`, liga `fer.test.video=1` no boot.cfg do slot ativo com um video H.264 + AAC de ~30 MB (gerado pelo ffmpeg). O video e gravado em /downloads (NextFS do disco) pelo host; o shell mede
quanto levaria ler o arquivo inteiro (o atraso de antes) e toca pelo app Videos; o player conta o tempo do clique ao
primeiro quadro na tela.

Uso: python3 tools/qemu/test-video-disco.py [--alvo nvme|ide]  (padrao nvme: o SSD do Surface Go de 128 GB;
no IDE emulado o QEMU le ~0,6 MB/s e tudo fica lento)
"""
import argparse, importlib.util, os, re, shutil, struct, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SRC = os.path.join(ROOT, "build", "install-test")
B = os.path.join(ROOT, "build", "video-test")
FAILS = []

def ok(cond, what):
    print(("  ok   " if cond else "  FALHA ") + what)
    if not cond: FAILS.append(what)

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--alvo", choices=["ide", "nvme"], default="nvme")
    # C22.7: vp8 = o FerMedia decodifica por software no QEMU (H.264 no QEMU cai para a GUI: sem a GPU Intel), e então
    # le o arquivo direto do disco (origem Fs), sem a GUI servir blocos
    ap.add_argument("--codec", choices=["h264", "vp8"], default="h264")
    a = ap.parse_args()
    spec = importlib.util.spec_from_file_location("ti", os.path.join(ROOT, "tools", "qemu", "test-install.py"))
    ti = importlib.util.module_from_spec(spec); spec.loader.exec_module(ti)
    ti.B = B
    # o Surface Go tem 4/8 GB; com 768 MB a GUI (heap de 510 MiB) deixa pouco para o media-svc e o app Videos
    os.environ.setdefault("FER_QEMU_MEM", "2048M")
    os.makedirs(B, exist_ok=True)
    name = "alvo.img" if a.alvo == "ide" else f"alvo-{a.alvo}.img"
    src = os.path.join(SRC, name)
    if not os.path.exists(src): sys.exit(f"falta {src}: rode antes o make test-install" + ("" if a.alvo == "ide" else "-" + a.alvo))
    d1 = os.path.join(B, name); shutil.copy(src, d1)
    vars_name = "OVMF_VARS.fd" if a.alvo == "ide" else f"OVMF_VARS-{a.alvo}.fd"
    ti.VARS[0] = vars_name
    if os.path.exists(os.path.join(SRC, vars_name)): shutil.copy(os.path.join(SRC, vars_name), os.path.join(B, vars_name))
    # video: 1280x720 H.264 (main) + AAC, 40 s, ~6 Mbit/s
    mp4 = os.path.join(B, "grande.mp4" if a.codec == "h264" else "grande.webm")
    if not os.path.exists(mp4):
        src = ["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", "40"]
        if a.codec == "h264":
            enc = ["-c:v", "libx264", "-profile:v", "main", "-pix_fmt", "yuv420p", "-b:v", "6M", "-maxrate", "6M", "-bufsize", "12M", "-g", "50", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart"]
        else:
            enc = ["-c:v", "libvpx", "-b:v", "5M", "-g", "50", "-deadline", "realtime", "-cpu-used", "8", "-c:a", "libopus", "-b:a", "96k"]
        subprocess.run(src + enc + [mp4], check=True)
    size = os.path.getsize(mp4)
    ok(size > 20 << 20, f"video de teste com {size >> 20} MB")
    # o video vai direto para /downloads no NextFS do disco instalado (ferramenta do host: o NextFS do proprio kernel)
    parts = ti.gpt_parts(d1)
    data = [p for p in parts if p[1] != parts[0][1]][0]
    env = dict(os.environ, FER_IMG=d1, FER_IMG_LBA=str(data[1]), FER_IMG_SECTORS=str(data[2] - data[1] + 1), FER_PUT=mp4, FER_PUT_DST="downloads/" + os.path.basename(mp4),
               RUSTUP_TOOLCHAIN=os.environ.get("RUSTUP_TOOLCHAIN", "stable-x86_64-unknown-linux-gnu"))
    r = subprocess.run(["cargo", "test", "--ignore-rust-version", "--release", "-p", "fer-kernel", "--lib", "c225_grava_arquivo_na_imagem", "--", "--ignored", "--nocapture"],
                       cwd=ROOT, env=env, capture_output=True, text=True)
    ok(r.returncode == 0 and ("gravado downloads/" + os.path.basename(mp4)) in r.stdout, "video gravado em /downloads no disco instalado" + ("" if r.returncode == 0 else ": " + r.stderr[-400:]))
    # liga o teste no boot.cfg do slot ativo
    esp = parts[0][1] * 512
    env = (ti.mtype(d1, esp, "/boot/grub/grubenv") or b"").decode("latin-1")
    slot = (re.search(r"^fer_slot=([AB])", env, re.M) or [None, "A"])[1]
    cfg = (ti.mtype(d1, esp, f"/feros/{slot}/boot.cfg") or b"").decode()
    cfg = re.sub(rf"(fer\.slot={slot})", r"\1 fer.test.video=1" + ("" if a.codec == "h264" else " fer.test.video.arq=grande.webm"), cfg, count=1)
    tmp = os.path.join(B, "boot.cfg"); open(tmp, "w").write(cfg)
    ok(ti.mput(d1, esp, tmp, f"/feros/{slot}/boot.cfg"), f"teste ligado no boot.cfg do slot {slot}")
    # o kernel e a interface desta compilacao no slot (o disco pode ter vindo de um test-install mais antigo)
    for f in ("feros-x86_64.elf", "gui.nximg"):
        ok(ti.mput(d1, esp, os.path.join(ROOT, "build", "iso", "boot", f), f"/feros/{slot}/{f}"), f"{f} desta compilacao no slot {slot}")
    usb = ["-audiodev", "none,id=snd0", "-device", "intel-hda", "-device", "hda-output,audiodev=snd0"]
    vm = ti.Vm("video", ti.alvo_args(a.alvo, d1, False) + usb, uefi=True)
    r = vm.wait(r"\[vteste\] \S+ ja no disco", 600)
    ok(r is not None, "o sistema instalado ve o video em /downloads")
    if vm.wait(r"\[vteste\] esperando desbloquear", 60):
        for _ in range(4):
            ti.Mon(vm.mon).unlock()
            if vm.wait(r"\[vteste\] tocando", 30): break
    first = vm.wait(r"\[fer\] video: primeiro quadro na tela (\d+) ms depois do clique([^\n]*)", 300)
    ok(first is not None, "o video comecou: " + (first.group(0) if first else "nada"))
    old = vm.wait(r"\[vteste\] ler o arquivo inteiro \((\d+) bytes\) do disco: (\d+) ms", 600)
    ok(old is not None, "tempo de ler o arquivo inteiro medido: " + (old.group(0) if old else "nada"))
    if a.codec == "vp8":
        fs = re.search(r"\[fermedia\] lendo \S+ direto do disco", vm.text())
        ok(fs is not None, "o FerMedia leu o video direto do disco (a GUI nao serviu blocos)")
    if old and first:
        t_old, t_new = int(old.group(2)), int(first.group(1))
        print(f"\n  antes (so a leitura do arquivo inteiro, sem contar a decodificacao): {t_old} ms")
        print(f"  agora (do clique ao primeiro quadro, decodificacao inclusa):        {t_new} ms")
        if a.codec == "h264":
            ok(t_new < t_old, "o primeiro quadro chega antes do que so a leitura do arquivo inteiro levava")
        else:
            # VP8 1280x720 por software no QEMU (sem KVM) decodifica muito devagar: aqui so vale o caminho (Fs)
            print("  (vp8: o tempo ate o primeiro quadro no QEMU e o da decodificacao por software emulada; nao comparado)")
    vm.kill()
    print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
    sys.exit(1 if FAILS else 0)

if __name__ == "__main__":
    main()
