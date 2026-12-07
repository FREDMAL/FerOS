#!/usr/bin/env sh
# FerOS C14 — gera a ISO completa: kernel x86_64 (preflight C13 + kernel completo),
# userland Ring 3 (sistema + aplicativos) e GRUB. Equivale a `make iso`.
#   FER_SKIP_USERLAND=1 ./make-iso.sh   reaproveita build/*.nximg já compilados
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$ROOT"

require() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "Erro: comando '$1' não encontrado." >&2
        exit 1
    }
}
require cargo
require rustc
require xorriso
require python3

if [ "${FER_SKIP_USERLAND:-0}" != "1" ]; then
    echo "[1/2] Userland Ring 3 (tools/build/build-userland.sh)..."
    bash tools/build/build-userland.sh
fi
echo "[2/2] Kernel + ISO (tools/build/build-iso.sh)..."
bash tools/build/build-iso.sh
