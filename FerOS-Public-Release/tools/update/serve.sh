#!/usr/bin/env bash
# C17: serve o repositorio de atualizacao (build/update) por HTTP na porta 8090 (o QEMU o enxerga em 10.0.2.2:8090).
# C22.8: servidor proprio (tools/update/serve.py): uma linha por bloco, conexao cortada sem traceback.
cd "$(dirname "$0")/../.."
exec python3 tools/update/serve.py --porta "${PORT:-8090}" --pasta build/update
