#!/usr/bin/env python3
"""Empacota os segmentos PT_LOAD de um ELF64 x86_64 no formato NXIMG1 ou executavel FERAPP1 (.fer) do Fer.

Uso: pack-image.py ELF SAIDA [--fer] [--heap-pages N] [--stack-pages N]
O formato esta documentado em kernel/src/proc/image.rs; o kernel revalida tudo (este script nao
e uma fronteira de seguranca, so um conversor).
"""
import argparse, struct, sys

IMG_BASE = 0x80_0100_0000
IMG_LIMIT = IMG_BASE + 0x0600_0000  # igual a kernel/src/proc/image.rs (C3.107.2: 96 MiB)
MAX_IMAGE_PAGES = 24576
PERM_R, PERM_W, PERM_X = 1, 2, 4
NX_MAGIC = b"NXIMG1\0\0"
FER_MAGIC = b"FERAPP1\0"

def pack(elf: bytes, heap_pages: int, stack_pages: int, fer: bool = False) -> bytes:
    if elf[:4] != b"\x7fELF" or elf[4] != 2 or elf[5] != 1:
        raise SystemExit("nao e um ELF64 little-endian")
    (e_type, e_machine, _v, e_entry, e_phoff, _shoff, _flags, _ehsize, e_phentsize, e_phnum) = struct.unpack_from("<HHIQQQIHHH", elf, 16)
    if e_machine != 0x3E:
        raise SystemExit("nao e x86_64")
    segs = []
    for i in range(e_phnum):
        (p_type, p_flags, p_offset, p_vaddr, _pa, p_filesz, p_memsz, p_align) = struct.unpack_from("<IIQQQQQQ", elf, e_phoff + i * e_phentsize)
        if p_type != 1 or p_memsz == 0:
            continue
        if p_vaddr % 4096:
            raise SystemExit(f"segmento {i} com vaddr {p_vaddr:#x} nao alinhado em pagina")
        perm = PERM_R | (PERM_W if p_flags & 2 else 0) | (PERM_X if p_flags & 1 else 0)
        if perm & PERM_W and perm & PERM_X:
            raise SystemExit(f"segmento {i} e W+X")
        if p_vaddr < IMG_BASE or p_vaddr + p_memsz > IMG_LIMIT:
            raise SystemExit(f"segmento {i} fora da janela do kernel: {p_vaddr:#x}+{p_memsz:#x}")
        segs.append((p_vaddr, elf[p_offset:p_offset + p_filesz], p_memsz, perm))
    pages = sum((m + 4095) // 4096 for _v, _d, m, _p in segs)
    if pages > MAX_IMAGE_PAGES:
        raise SystemExit(f"imagem com {pages} paginas carregadas passa do teto do kernel ({MAX_IMAGE_PAGES})")
    if not 1 <= len(segs) <= 8:
        raise SystemExit(f"{len(segs)} segmentos (esperado 1..8)")
    header_len = 32 + 24 * len(segs)
    out = bytearray(FER_MAGIC if fer else NX_MAGIC)
    out += struct.pack("<QIIII", e_entry, heap_pages, stack_pages, len(segs), 0)
    table, blobs, off = bytearray(), bytearray(), header_len
    for vaddr, data, memsz, perm in segs:
        table += struct.pack("<QIIII", vaddr, off + len(blobs), len(data), memsz, perm)
        blobs += data
    return bytes(out + table + blobs)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("elf"); ap.add_argument("out")
    ap.add_argument("--heap-pages", type=int, default=8192)
    ap.add_argument("--stack-pages", type=int, default=64)
    ap.add_argument("--fer", action="store_true", help="gera executavel Fer com assinatura FERAPP1 (.fer)")
    a = ap.parse_args()
    data = pack(open(a.elf, "rb").read(), a.heap_pages, a.stack_pages, a.fer)
    open(a.out, "wb").write(data)
    print(f"{a.out}: {len(data)} bytes")

if __name__ == "__main__":
    main()
