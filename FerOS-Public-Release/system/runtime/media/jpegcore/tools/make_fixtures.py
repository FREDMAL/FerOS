#!/usr/bin/env python3
"""Gera os JPEG de teste (tests/data/*.jpg) e as referencias decodificadas pelo libjpeg do Pillow (*.sN.rgb: largura e altura u32 LE + RGB).
Uso: python3 tools/make_fixtures.py tests/data"""
import io, math, struct, sys, os
from PIL import Image, ImageDraw, ImageOps

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

def scene(w, h):
    im = Image.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            px[x, y] = (int(255 * x / max(1, w - 1)), int(255 * y / max(1, h - 1)), int(127 + 120 * math.sin(x / 17.0) * math.cos(y / 23.0)))
    d = ImageDraw.Draw(im)
    d.rectangle([w // 8, h // 8, w // 3, h // 3], fill=(240, 30, 30))          # vermelho no canto de cima, esquerda
    d.ellipse([w // 2, h // 2, w - w // 8, h - h // 8], fill=(20, 40, 230))     # azul embaixo, direita
    d.polygon([(w // 10, h - h // 10), (w // 4, h - h // 10), (w // 10, h // 2 + h // 5)], fill=(250, 230, 20))
    return im

def ref(name, data):
    for s in (1, 2, 4, 8):
        im = Image.open(io.BytesIO(data))
        if s > 1:
            im.draft("RGB", (max(1, (im.width + s - 1) // s), max(1, (im.height + s - 1) // s)))
        if im.size != (-(-Image.open(io.BytesIO(data)).width // s), -(-Image.open(io.BytesIO(data)).height // s)):
            continue  # o libjpeg nao reduziu exatamente por s: sem referencia
        im = im.convert("RGB")
        open(f"{out}/{name}.s{s}.rgb", "wb").write(struct.pack("<II", *im.size) + im.tobytes())

def save(name, im, refs=True, **kw):
    b = io.BytesIO(); im.save(b, "JPEG", **kw); data = b.getvalue()
    open(f"{out}/{name}.jpg", "wb").write(data)
    if refs: ref(name, data)
    return data

base = scene(203, 117)
save("b444", base, quality=90, subsampling=0)
save("b420", base, quality=85, subsampling=2)
save("b422", base, quality=85, subsampling=1)
save("gray", base.convert("L"), quality=88)
save("p420", base, quality=85, subsampling=2, progressive=True)
save("p444", base, quality=92, subsampling=0, progressive=True)
save("pgray", base.convert("L"), quality=85, progressive=True)
save("small", scene(5, 3), quality=95, subsampling=0)
big = scene(400, 264)
save("big420", big, quality=85, subsampling=2)
save("bigp420", big, quality=85, subsampling=2, progressive=True)

# EXIF: orientacao 6 (foto de celular em pe) com miniatura embutida
def tiff(orient, thumb):
    # little endian; IFD0 com 1 entrada (orientacao) -> IFD1 com 2 entradas (offset/tamanho da miniatura)
    ifd0 = 8
    ifd1 = ifd0 + 2 + 12 + 4
    thumb_off = ifd1 + 2 + 24 + 4
    b = b"II" + struct.pack("<HI", 42, 8)
    b += struct.pack("<H", 1) + struct.pack("<HHII", 0x0112, 3, 1, orient) + struct.pack("<I", ifd1)
    b += struct.pack("<H", 2) + struct.pack("<HHII", 0x0201, 4, 1, thumb_off) + struct.pack("<HHII", 0x0202, 4, 1, len(thumb)) + struct.pack("<I", 0)
    return b + thumb

tb = io.BytesIO(); scene(160, 120).save(tb, "JPEG", quality=80); thumb = tb.getvalue()
for o in (1, 2, 3, 4, 5, 6, 7, 8):
    ex = b"Exif\x00\x00" + tiff(o, thumb)
    data = save(f"exif{o}", scene(120, 80), refs=False, quality=90, subsampling=0, exif=ex)
    # referencia ja orientada
    im = Image.open(io.BytesIO(data)).convert("RGB")
    im = im.transpose({1: Image.Transpose.FLIP_LEFT_RIGHT}.get(0, Image.Transpose.FLIP_LEFT_RIGHT)) if False else im
    t = {2: Image.Transpose.FLIP_LEFT_RIGHT, 3: Image.Transpose.ROTATE_180, 4: Image.Transpose.FLIP_TOP_BOTTOM, 5: Image.Transpose.TRANSPOSE, 6: Image.Transpose.ROTATE_270, 7: Image.Transpose.TRANSVERSE, 8: Image.Transpose.ROTATE_90}.get(o)
    if t is not None: im = im.transpose(t)
    open(f"{out}/exif{o}.oriented.rgb", "wb").write(struct.pack("<II", *im.size) + im.tobytes())
open(f"{out}/exif_thumb.jpg", "wb").write(thumb)
print("ok")
