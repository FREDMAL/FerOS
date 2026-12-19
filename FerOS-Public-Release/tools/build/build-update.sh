#!/usr/bin/env bash
# C17: monta o repositorio de atualizacao a partir da ultima ISO construida (make iso):
#   build/update/feros/stable/manifest.txt   manifesto assinado (o mesmo da midia)
#   build/update/feros/stable/blocks/<sha>  cada bloco de 1 MiB, guardado pelo SHA-256 (versoes repetem blocos de graca)
# Sirva a pasta build/update por HTTP (tools/update/serve.sh). No QEMU (rede "user") o FerOS alcanca o host em
# http://10.0.2.2:8090/feros/stable/ — o servidor padrao do Instalador; outro servidor: /data/atualizacao.cfg com
# "servidor=https://...", ou FER_UPDATE_URL no build.
set -euo pipefail
cd "$(dirname "$0")/../.."
test -s build/manifest.txt || { echo "ERRO: falta build/manifest.txt (rode make iso)"; exit 1; }
OUT="${FER_UPDATE_REPO:-build/update/feros/stable}"
FILES=(--file build/iso/boot/feros-x86_64.elf)
# C22.8: + o GRUB de reserva (grubx64.efi, arquivo de slot desde a C22.8; sem ele o aparelho parava num 404)
for f in build/iso/boot/*.nximg build/iso/boot/efiboot.img build/iso/boot/grubx64.efi; do [[ -s "$f" ]] && FILES+=(--file "$f"); done
python3 tools/build/feros_update.py repo --manifest build/manifest.txt --out "$OUT" "${FILES[@]}"
echo "Repositorio pronto em $OUT (build $(grep '^build ' build/manifest.txt | cut -d' ' -f2))."
