#!/usr/bin/env bash
# Gera as sementes do fuzzer em tools/fuzz/seeds/ (precisa de: dosfstools mtools exfatprogs ntfs-3g genisoimage acpica-tools).
# Uso:  bash tools/fuzz/gen-seeds.sh && cd tools/fuzz && cargo run -- fs 8000   (binario: target/x86_64-unknown-linux-gnu/debug/nxfuzz)   (alvos: fs jpg png mp3 html aml)
set -euo pipefail
cd "$(dirname "$0")"; S=seeds; U=../../userland
rm -rf "$S" && mkdir -p $S/{fs,jpg,png,mp3,html,aml}
C=$(mktemp -d); mkdir -p "$C/sub"; echo "ola mundo" > "$C/a.txt"; head -c 5000 /dev/urandom > "$C/sub/b.bin"; echo x > "$C/sub/nome longo com acento é.txt"
mk() { truncate -s "$2" "$S/fs/$1"; mkfs.vfat -F "$3" -n TESTE "$S/fs/$1" >/dev/null; mcopy -s -i "$S/fs/$1" "$C"/* ::/; }
mk fat12.img 2M 12; mk fat16.img 16M 16; mk fat32.img 40000K 32
truncate -s 8M $S/fs/exfat.img; mkfs.exfat -L TESTE $S/fs/exfat.img >/dev/null
truncate -s 8M $S/fs/ntfs.img; mkntfs -F -q -f -L TESTE $S/fs/ntfs.img >/dev/null; ntfscp -f $S/fs/ntfs.img "$C/a.txt" a.txt >/dev/null 2>&1 || true
genisoimage -quiet -J -R -o $S/fs/iso.img "$C"
truncate -s 18M $S/fs/mbr.img; dd if=$S/fs/fat16.img of=$S/fs/mbr.img bs=512 seek=2048 conv=notrunc status=none
python3 - "$S/fs/mbr.img" <<'PY'
import struct, sys
d = bytearray(open(sys.argv[1], 'rb').read())
d[446:462] = struct.pack('<B3sB3sII', 0x80, b'\0\0\0', 0x06, b'\0\0\0', 2048, 16 * 1024 * 1024 // 512); d[510:512] = b'\x55\xaa'
open(sys.argv[1], 'wb').write(d)
PY
cp $U/jpegcore/tests/data/*.jpg $S/jpg/; cp $U/mp3core/tests/data/*.mp* $S/mp3/
python3 - "$S/png" <<'PY'
import zlib, struct, random, sys
def png(w, h, ct, bd, il=0):
    ch = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ct]; random.seed(w * h + ct)
    raw = b''.join(bytes([y % 5]) + bytes(random.randrange(256) for _ in range((w * ch * bd + 7) // 8)) for y in range(h))
    c = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
    o = b'\x89PNG\r\n\x1a\n' + c(b'IHDR', struct.pack('>IIBBBBB', w, h, bd, ct, 0, 0, il))
    if ct == 3: o += c(b'PLTE', bytes(range(48))) + c(b'tRNS', b'\x00\x80')
    z = zlib.compress(raw); return o + c(b'IDAT', z[:len(z) // 2]) + c(b'IDAT', z[len(z) // 2:]) + c(b'IEND', b'')
for i, a in enumerate([(17, 9, 2, 8), (16, 16, 6, 8), (33, 7, 0, 1), (8, 8, 3, 4), (9, 9, 4, 16), (20, 13, 6, 8, 1), (5, 5, 0, 16)]):
    open(f'{sys.argv[1]}/p{i}.png', 'wb').write(png(*a))
PY
printf '<!DOCTYPE html><html><head><title>T&iacute;tulo</title><style>body{color:#123;background:red} .a{font-size:20px} p > b{color:rgb(1,2,3)}</style></head><body><h1 class="a">Ol&aacute; &#233; &#x1F600;</h1><p>texto <b>negrito <i>it</i></b> <a href="/x?y=1&amp;z=2">link</a></p><ul><li>um<li>dois<ol><li>3</ol></ul><table><tr><td>a<td>b</table><img src="a.png" width=10><form action="/s"><input name=q value="v"></form><pre>  pre</pre><script>var x="<b>";</script><!-- c --><br/><hr></body></html>' > $S/html/a.html
printf 'HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 12\r\nLocation: /a/b?c\r\nContent-Disposition: attachment; filename="x y.txt"\r\n\r\n' > $S/html/head.txt
cp t.asl $S/aml/ && (cd $S/aml && iasl -p t t.asl >/dev/null && rm t.asl)
echo "sementes prontas em $(pwd)/$S"
