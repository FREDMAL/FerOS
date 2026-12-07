#!/usr/bin/env sh
# FerOS C14 — inicia a ISO completa no QEMU (janela gráfica + serial no terminal).
# Equivale a `make run`; gera a ISO com ./make-iso.sh se ela ainda não existir.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$ROOT"

ISO="build/feros-v0.25.0.iso"
if [ ! -f "$ISO" ]; then
    echo "ISO não encontrada. Executando ./make-iso.sh..."
    ./make-iso.sh
fi
echo "Iniciando FerOS C14. Serial no terminal; saia com Ctrl+C (ou feche a janela)."
FER_DISPLAY="${FER_DISPLAY:-gtk}" exec bash tools/build/run-qemu.sh
