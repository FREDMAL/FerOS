#!/usr/bin/env python3
"""Cria uma imagem NTFS real (mkntfs + ntfs-3g) e um manifesto (caminho, tipo, tamanho, crc32) para o teste de oraculo do fatcore.
Uso: make_ntfs_fixture.py <pasta de saida> [tamanho_em_MB]. Precisa de root, ntfs-3g e /dev/fuse."""
import os, subprocess, sys, zlib, random, time

out = sys.argv[1]; mb = int(sys.argv[2]) if len(sys.argv) > 2 else 96
os.makedirs(out, exist_ok=True)
img = os.path.join(out, "a.img"); mnt = os.path.join(out, "mnt")
os.makedirs(mnt, exist_ok=True)
subprocess.run(["truncate", "-s", f"{mb}M", img], check=True)
subprocess.run(["mkntfs", "-F", "-Q", "-L", "Fotos NTFS", img], check=True, capture_output=True)
subprocess.run(["ntfs-3g", img, mnt], check=True)
rnd = random.Random(7)
def setattr_be(path, v):
    os.setxattr(path, "system.ntfs_attrib_be", v.to_bytes(4, "big"), follow_symlinks=False)
try:
    def w(rel, data):
        p = os.path.join(mnt, rel); os.makedirs(os.path.dirname(p), exist_ok=True)
        open(p, "wb").write(data)
    w("pequeno.txt", b"oi mundo\n")
    w("vazio.dat", b"")
    w("Música/ação é 日本語.txt", "texto unicode\n".encode())
    w("Música/com espaço e (parênteses).mp3", rnd.randbytes(300_000))
    w("Fotos/2024/IMG_0001.jpg", rnd.randbytes(2_500_000))
    w("Fotos/2024/IMG_0002.JPG", rnd.randbytes(700_123))
    w("Fotos/a/b/c/d/e/fundo.txt", b"profundo\n")
    w("grande.bin", rnd.randbytes(20_000_000))
    w("residente_1000.txt", b"x" * 700)
    w("limite_nao_residente.bin", b"y" * 5000)
    # pasta com muitos arquivos: obriga $INDEX_ALLOCATION (e mais de um nivel)
    for i in range(1500):
        w(f"muitos/arquivo_com_nome_bem_comprido_para_encher_indice_{i:05d}.txt", f"n={i}\n".encode())
    # esparso
    p = os.path.join(mnt, "esparso.bin")
    with open(p, "wb") as f:
        f.write(b"INICIO"); f.seek(5_000_000); f.write(b"FIM"); 
    # fragmentado: dois arquivos crescendo alternadamente
    fa = open(os.path.join(mnt, "frag_a.bin"), "wb"); fb = open(os.path.join(mnt, "frag_b.bin"), "wb")
    for i in range(1200):
        fa.write(rnd.randbytes(4096)); fa.flush(); fb.write(rnd.randbytes(4096)); fb.flush()
    fa.close(); fb.close()
    # comprimido (atributo de compressao na pasta)
    os.makedirs(os.path.join(mnt, "comprimida"), exist_ok=True)
    setattr_be(os.path.join(mnt, "comprimida"), 0x800)
    text = ("Era uma vez um pendrive NTFS cheio de texto que comprime bem. " * 4000).encode()
    w("comprimida/texto.txt", text)
    mixed = text[:100_000] + rnd.randbytes(70_000) + text[:90_000]
    w("comprimida/misto.bin", mixed)
    w("comprimida/pequeno.txt", b"abc")
    # oculto
    w("oculto.txt", b"escondido")
    setattr_be(os.path.join(mnt, "oculto.txt"), 0x2 | 0x20)
    subprocess.run(["sync"])
finally:
    subprocess.run(["umount", mnt])
    time.sleep(0.5)
# manifesto a partir da arvore montada de novo (so leitura)
subprocess.run(["ntfs-3g", "-o", "ro", img, mnt], check=True)
try:
    with open(os.path.join(out, "manifest.tsv"), "w") as m:
        for root, dirs, files in os.walk(mnt):
            for d in dirs: m.write(f"{os.path.relpath(os.path.join(root, d), mnt)}\td\t0\t0\n")
            for f in files:
                p = os.path.join(root, f); data = open(p, "rb").read()
                m.write(f"{os.path.relpath(p, mnt)}\tf\t{len(data)}\t{zlib.crc32(data)}\n")
finally:
    subprocess.run(["umount", mnt])
print("ok", img)

# ── segunda imagem: disco bem fragmentado, para o arquivo ter milhares de extensoes (vira $ATTRIBUTE_LIST) ──
img = os.path.join(out, "b.img")
subprocess.run(["truncate", "-s", "48M", img], check=True)
subprocess.run(["mkntfs", "-F", "-Q", "-L", "FRAG", img], check=True, capture_output=True)
subprocess.run(["ntfs-3g", img, mnt], check=True)
try:
    rnd = random.Random(11)
    os.makedirs(os.path.join(mnt, "tmp"))
    n = 0
    while True:  # enche o disco com arquivos de 1 cluster
        try:
            open(os.path.join(mnt, "tmp", f"{n}.bin"), "wb").write(rnd.randbytes(4096))
        except OSError:
            break
        n += 1
    for i in range(0, n, 2):
        os.unlink(os.path.join(mnt, "tmp", f"{i}.bin"))
    need = (n // 2) * 4096 - 200_000
    open(os.path.join(mnt, "fragmentado.bin"), "wb").write(rnd.randbytes(need))
    subprocess.run(["sync"])
finally:
    subprocess.run(["umount", mnt]); time.sleep(0.5)
subprocess.run(["ntfs-3g", "-o", "ro", img, mnt], check=True)
try:
    with open(os.path.join(out, "manifest_b.tsv"), "w") as m:
        for root, dirs, files in os.walk(mnt):
            for f in files:
                p = os.path.join(root, f); data = open(p, "rb").read()
                m.write(f"{os.path.relpath(p, mnt)}\tf\t{len(data)}\t{zlib.crc32(data)}\n")
finally:
    subprocess.run(["umount", mnt])
print("ok", img)
