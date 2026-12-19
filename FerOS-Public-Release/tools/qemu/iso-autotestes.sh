#!/usr/bin/env bash
# C27.4: a ISO sobe pela entrada rapida (sem autotestes). Os testes do QEMU que conferem os autotestes usam esta copia,
# igual em tudo, com a primeira entrada do GRUB (autotestes + interface) como padrao.
# Uso: tools/qemu/iso-autotestes.sh [saida.iso]   (requer build/iso, do ultimo `make iso`); imprime o caminho da copia.
set -euo pipefail
cd "$(dirname "$0")/../.."
OUT="${1:-build/feros-autotestes.iso}"
TREE="build/iso-autotestes"
[[ -s build/iso/boot/grub/grub.cfg ]] || { echo "falta build/iso (rode make iso)" >&2; exit 1; }
MK="$(command -v grub-mkrescue || command -v grub2-mkrescue)" || { echo "falta o grub-mkrescue" >&2; exit 1; }
rm -rf "$TREE" "$OUT"
cp -al build/iso "$TREE"
rm "$TREE/boot/grub/grub.cfg"   # ligacao dura: apaga antes de escrever, para nao mudar a arvore original
sed 's/^set default=.*/set default=0/' build/iso/boot/grub/grub.cfg > "$TREE/boot/grub/grub.cfg"
"$MK" -o "$OUT" "$TREE" >/dev/null 2>&1
rm -rf "$TREE"
echo "$OUT"
