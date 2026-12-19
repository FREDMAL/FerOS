#!/usr/bin/env python3
"""C22.5: o video guardado no disco do sistema INSTALADO comeca logo (antes: o arquivo inteiro era lido para a RAM antes
do primeiro quadro).

Usa o disco instalado pelo `make test-install`, liga `fer.test.video=1` no boot.cfg do slot ativo com um video H.264 + AAC de ~30 MB (gerado pelo ffmpeg). O video e gravado em /downloads (NextFS do disco) pelo host; o shell mede
quanto levaria ler o arquivo inteiro (o atraso de antes) e toca pelo app Videos; o player conta o tempo do clique ao
primeiro quadro na tela.

Uso: python3 tools/qemu/test-video-disco.py [--alvo nvme|ide] [--ritmo] [--pendrive]  (padrao nvme: o SSD do Surface Go de 128 GB;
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
    ap.add_argument("--codec", choices=["h264", "vp8", "hevc"], default="h264")  # C27.6: hevc = filme em MKV (HEVC de 10 bits + AC-3, indice aos poucos)
    # C22.9: cadência do vídeo preso ao vblank: um vídeo leve de 15 q/s (o QEMU decodifica por software emulado) tocado
    # até o fim; o shell imprime o ritmo (quadros, cadência regular, atrasados, bordas perdidas)
    ap.add_argument("--ritmo", action="store_true")
    # C22.9: o mesmo vídeo no modo antigo (escolhe a cada volta, copia na hora), só medido: a referência
    ap.add_argument("--solto", action="store_true")
    # C22.9: sem faixa de som: o relógio vem do player (no QEMU o HDA emulado anda aos saltos e o relógio do som pula;
    # sem som, o que se mede é só a apresentação)
    ap.add_argument("--sem-som", action="store_true")
    # C27.5: o vídeo fica num pendrive (FAT32): a interface serve os blocos e o FerMedia os pede antes de fazerem falta
    ap.add_argument("--pendrive", action="store_true")
    # C27.7: com --pendrive: o pendrive trava 6 s e falha 5 vezes no meio do video; o video tem de seguir sem perder amostra
    ap.add_argument("--estol", action="store_true")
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
    mp4 = os.path.join(B, ("ritmo-mudo.mp4" if a.sem_som else "ritmo.mp4") if a.ritmo else {"h264": "grande.mp4", "vp8": "grande.webm", "hevc": "grande.mkv"}[a.codec])
    if a.ritmo and not os.path.exists(mp4):
        som = [] if a.sem_som else ["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]
        somc = ["-an"] if a.sem_som else ["-c:a", "aac", "-b:a", "96k"]
        subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=15"] + som + ["-t", "14",
                        "-c:v", "libx264", "-profile:v", "baseline", "-pix_fmt", "yuv420p", "-b:v", "600k", "-g", "60"] + somc + ["-movflags", "+faststart", mp4], check=True)
    if not os.path.exists(mp4):
        src = ["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25" if a.codec != "hevc" else "testsrc2=size=640x360:rate=24,noise=alls=30:allf=t", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", "40"]
        if a.codec == "h264":
            enc = ["-c:v", "libx264", "-profile:v", "main", "-pix_fmt", "yuv420p", "-b:v", "6M", "-maxrate", "6M", "-bufsize", "12M", "-g", "50", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart"]
        elif a.codec == "hevc":
            # mais de 24 MiB: o indice do MKV e feito aos poucos (Cues), como num filme de verdade
            enc = ["-c:v", "libx265", "-preset", "veryfast", "-pix_fmt", "yuv420p10le", "-b:v", "6M", "-x265-params", "log-level=error:keyint=48", "-c:a", "ac3", "-b:a", "192k"]
        else:
            enc = ["-c:v", "libvpx", "-b:v", "5M", "-g", "50", "-deadline", "realtime", "-cpu-used", "8", "-c:a", "libopus", "-b:a", "96k"]
        subprocess.run(src + enc + [mp4], check=True)
    size = os.path.getsize(mp4)
    ok(size > (100 << 10 if a.ritmo else 20 << 20), f"video de teste com {size >> 10} KiB")
    # o video vai direto para /downloads no NextFS do disco instalado (ferramenta do host: o NextFS do proprio kernel)
    parts = ti.gpt_parts(d1)
    data = [p for p in parts if p[1] != parts[0][1]][0]
    env = dict(os.environ, FER_IMG=d1, FER_IMG_LBA=str(data[1]), FER_IMG_SECTORS=str(data[2] - data[1] + 1), FER_PUT=mp4, FER_PUT_DST="downloads/" + os.path.basename(mp4),
               RUSTUP_TOOLCHAIN=os.environ.get("RUSTUP_TOOLCHAIN", "stable-x86_64-unknown-linux-gnu"))
    pen = os.path.join(B, "pendrive.img")
    if a.pendrive:
        mb = max(64, (size >> 20) + 48)
        with open(pen, "wb") as f: f.truncate(mb << 20)
        subprocess.run(["mkfs.vfat", "-F", "32", "-n", "PEN", pen], check=True, capture_output=True)
        subprocess.run(["mcopy", "-i", pen, mp4, "::/" + os.path.basename(mp4)], check=True)
        ok(True, f"video no pendrive FAT32 de {mb} MiB")
    else:
        r = subprocess.run(["cargo", "test", "--ignore-rust-version", "--release", "-p", "fer-kernel", "--lib", "c225_grava_arquivo_na_imagem", "--", "--ignored", "--nocapture"],
                           cwd=ROOT, env=env, capture_output=True, text=True)
        ok(r.returncode == 0 and ("gravado downloads/" + os.path.basename(mp4)) in r.stdout, "video gravado em /downloads no disco instalado" + ("" if r.returncode == 0 else ": " + r.stderr[-400:]))
    # liga o teste no boot.cfg do slot ativo
    esp = parts[0][1] * 512
    env = (ti.mtype(d1, esp, "/boot/grub/grubenv") or b"").decode("latin-1")
    slot = (re.search(r"^fer_slot=([AB])", env, re.M) or [None, "A"])[1]
    cfg = (ti.mtype(d1, esp, f"/feros/{slot}/boot.cfg") or b"").decode()
    extra = (" fer.test.video.arq=" + os.path.basename(mp4) + " fer.test.video.ritmo=1" + (" fer.video_vsync=0" if a.solto else "")) if a.ritmo else ("" if a.codec == "h264" else " fer.test.video.arq=" + os.path.basename(mp4))
    extra += (" " + os.environ["FER_EXTRA_CMDLINE"]) if os.environ.get("FER_EXTRA_CMDLINE") else ""
    if a.pendrive: extra += " fer.test.video.usb=1"
    if a.estol: extra += " fer.test.video.estol=1"
    cfg = re.sub(rf"(fer\.slot={slot})", r"\1 fer.test.video=1" + extra, cfg, count=1)
    tmp = os.path.join(B, "boot.cfg"); open(tmp, "w").write(cfg)
    ok(ti.mput(d1, esp, tmp, f"/feros/{slot}/boot.cfg"), f"teste ligado no boot.cfg do slot {slot}")
    # o kernel e a interface desta compilacao no slot (o disco pode ter vindo de um test-install mais antigo)
    # C22.9: todos os módulos (o audio-svc publica o instante do relógio; o media-svc, etc.)
    for f in sorted(x for x in os.listdir(os.path.join(ROOT, "build", "iso", "boot")) if x.endswith(".nximg") or x == "feros-x86_64.elf"):
        ok(ti.mput(d1, esp, os.path.join(ROOT, "build", "iso", "boot", f), f"/feros/{slot}/{f}"), f"{f} desta compilacao no slot {slot}")
    usb = ["-audiodev", "none,id=snd0", "-device", "intel-hda", "-device", "hda-output,audiodev=snd0"]
    if a.pendrive: usb += ["-device", "qemu-xhci,id=xhci", "-drive", f"if=none,id=pen,format=raw,file={pen}", "-device", "usb-storage,bus=xhci.0,drive=pen"]
    vm = ti.Vm("video", ti.alvo_args(a.alvo, d1, False) + usb, uefi=True)
    r = vm.wait(r"\[vteste\] \S+ ja no disco", 600)
    ok(r is not None, "o sistema instalado ve o video em /downloads")
    if vm.wait(r"\[vteste\] esperando desbloquear", 60):
        for _ in range(4):
            ti.Mon(vm.mon).unlock()
            if vm.wait(r"\[vteste\] tocando", 30): break
    first = vm.wait(r"\[fer\] video: primeiro quadro na tela (\d+) ms depois do clique([^\n]*)", 300)
    ok(first is not None, "o video comecou: " + (first.group(0) if first else "nada"))
    if a.ritmo:
        pres = vm.wait(r"\[fer\] video C22\.9: (preso ao vblank \(([^)]*)\)|solto)", 120)
        ok(pres is not None, "o video tocou no plano direto da tela: " + (pres.group(0) if pres else "nada"))
        r = vm.wait(r"\[fer\] video C22\.9: ritmo do video: (\d+) quadros, cadencia regular ([\d.]+)%, (\d+) atrasados, (\d+) bordas perdidas, copia ([\d.]+) ms", 240)
        ok(r is not None, "ritmo medido ate o fim: " + (r.group(0) if r else "nada"))
        if r:
            n, reg, late, lost = int(r.group(1)), float(r.group(2)), int(r.group(3)), int(r.group(4))
            # 15 q/s: no QEMU sem aceleração o decodificador por software emulado mal passa de 30 q/s (no Surface o H.264
            # vai pela GPU); a 15 q/s ele tem folga e o que se mede é o ritmo da apresentação (4 varreduras por quadro)
            ok(n >= 110, f"{n} quadros na tela (contados desde que o video foi para o plano direto, ~4 s depois de comecar)")
            if a.solto: print(f"  (referencia, modo antigo: {n} quadros, cadencia regular {reg}%)")
            elif not a.sem_som: print(f"  (com som no QEMU: cadencia {reg}%; o HDA emulado anda aos saltos e o relogio do som pula; no Surface o DMA anda amostra a amostra)")
            # C22.9: no QEMU sem aceleração a mesma compilação dá de 93% a 99% de uma rodada para outra (o anfitrião
            # acorda a VM atrasada: dezenas de "acordaram depois da borda" por rodada); o piso pega regressão grande
            # (o modo antigo, sem vblank, ficava abaixo disso com som), não o ruído. O número real é o do Surface.
            else: ok(reg >= 92.0, f"cadencia regular {reg}% (>= 92% no QEMU: cada quadro 4 varreduras de 60 Hz)")
        if not a.sem_som and not a.solto:
            # C22.9: o som (preso ao processador dos drivers) acorda na hora: antes o despertar ia sempre para o ocioso de
            # menor numero e as voltas de 5 ms do audio-svc atrasavam 40-120 ms aqui (no Surface, ate 300 ms)
            late = re.findall(r"\[audio-svc\] volta atrasada (\d+) ms", vm.text())
            ok(not late, "voltas do som no prazo (nenhuma passou de 40 ms)" + (f": {late}" if late else ""))
        vm.wait(r"desenhos da interface durante o video|\[fer\] video C22\.9: ritmo final", 5)
        open(os.path.join(B, "video-ritmo-serial.txt"), "w").write(vm.text())
        print("  (serial em build/video-ritmo-serial.txt)")
        vm.kill()
        print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
        sys.exit(1 if FAILS else 0)
    if a.estol:
        e0 = vm.wait(r"\[vteste\] estol: bloco (\d+) do pendrive parado por 6 s", 240)
        ok(e0 is not None, "o pendrive travou no meio do video: " + (e0.group(0) if e0 else "nada"))
        e1 = vm.wait(r"\[vteste\] estol: fim[^\n]*", 120)
        ok(e1 is not None, "e voltou depois de 6 s e 5 erros: " + (e1.group(0) if e1 else "nada"))
        e2 = vm.wait(r"\[vteste\] estol: o video seguiu \((\d+) quadros[^\n]*", 240)
        ok(e2 is not None, "o video seguiu depois do estol: " + (e2.group(0) if e2 else "nada"))
        t = vm.text()
        perdas = re.findall(r"\[fermedia\] amostra (?:\d+ )?ilegivel[^\n]*", t)
        ok(not perdas, "nenhuma amostra perdida (antes: todas as leituras seguintes falhavam)" + (f": {perdas[:3]}" if perdas else ""))
        ok("recomecando limpo" not in t, "nenhum recomeco forcado (nada se perdeu)")
        # C27.7: o som do filme lendo o mesmo pendrive (numa tarefa de fundo) deixava o cliente USB ocupado e a leitura do
        # bloco do video voltava como erro: agora espera a vez
        nl = re.findall(r"\[fer\] video: bloco \d+ do arquivo nao leu[^\n]*", t)
        ok(not nl, "nenhum bloco do pendrive falhou de verdade (fora o estol de proposito)" + (f": {nl[:3]}" if nl else ""))
        ok("panic" not in t.lower(), "nenhum servico caiu")
        open(os.path.join(B, "video-estol-serial.txt"), "w").write(t)
        vm.kill()
        print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
        sys.exit(1 if FAILS else 0)
    old = vm.wait(r"\[vteste\] ler o arquivo inteiro \((\d+) bytes\) do disco: (\d+) ms", 600)
    ok(old is not None, "tempo de ler o arquivo inteiro medido: " + (old.group(0) if old else "nada"))
    if a.codec == "hevc":
        ok(size > 24 << 20, "filme maior que o limite do indice inteiro (24 MiB)")
        ok(re.search(r"\[fermedia\] \S+ HEVC 640x360 perfil 2 10 bits", vm.text()) is not None, "o FerMedia reconheceu HEVC Main 10")
        ok("panic" not in vm.text().lower(), "nenhum servico caiu")
    if a.codec in ("vp8", "hevc"):
        fs = re.search(r"\[fermedia\] lendo \S+ direto do disco", vm.text())
        if a.pendrive: ok(fs is None, "do pendrive, os blocos vieram pela interface (o driver USB mora la)")
        else: ok(fs is not None, "o FerMedia leu o video direto do disco (a GUI nao serviu blocos)")
    if old and first:
        t_old, t_new = int(old.group(2)), int(first.group(1))
        print(f"\n  antes (so a leitura do arquivo inteiro, sem contar a decodificacao): {t_old} ms")
        print(f"  agora (do clique ao primeiro quadro, decodificacao inclusa):        {t_new} ms")
        if a.codec == "h264" and not a.pendrive:
            ok(t_new < t_old, "o primeiro quadro chega antes do que so a leitura do arquivo inteiro levava")
        elif a.pendrive:
            # C27.7: do pendrive a medida "de antes" le pelo disco do sistema (o arquivo nao esta la): nao compara
            print("  (pendrive: a leitura do arquivo inteiro e medida no disco do sistema, onde ele nao esta; nao comparado)")
        else:
            # VP8 1280x720 por software no QEMU (sem KVM) decodifica muito devagar: aqui so vale o caminho (Fs)
            print("  (vp8: o tempo ate o primeiro quadro no QEMU e o da decodificacao por software emulada; nao comparado)")
    vm.kill()
    print("\nRESULTADO:", "TUDO OK" if not FAILS else f"{len(FAILS)} falha(s)")
    sys.exit(1 if FAILS else 0)

if __name__ == "__main__":
    main()
