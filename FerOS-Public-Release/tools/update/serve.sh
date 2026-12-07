#!/usr/bin/env bash
# C17: serve o repositorio de atualizacao (build/update) por HTTP na porta 8090 (o QEMU o enxerga em 10.0.2.2:8090).
cd "$(dirname "$0")/../.."
exec python3 -m http.server "${PORT:-8090}" --directory build/update
