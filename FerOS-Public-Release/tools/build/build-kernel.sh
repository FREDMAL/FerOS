#!/usr/bin/env bash
# FerOS — compila a imagem do kernel x86_64 (boot/x86_64: preflight C13 + kernel completo).
set -euo pipefail
cd "$(dirname "$0")/../.."
source tools/build/toolchain.sh

echo "[kernel] compilando feros-x86_64-boot para ${KERNEL_TARGET}..."
cargo build --release "${BUILD_STD[@]}" \
  --target "$KERNEL_TARGET" \
  -p feros-x86_64-boot

test -s "$KERNEL_ELF" || { echo "ERRO: ELF do kernel não foi gerado em $KERNEL_ELF"; exit 1; }
GRUB_FILE="$(command -v grub-file || command -v grub2-file || true)"   # C19: grub2-file no Fedora
if [[ -n "$GRUB_FILE" ]]; then
  "$GRUB_FILE" --is-x86-multiboot2 "$KERNEL_ELF" || { echo "ERRO: cabeçalho Multiboot2 inválido"; exit 1; }
fi
echo "[kernel] $KERNEL_ELF ($(stat -c %s "$KERNEL_ELF") bytes)"
