#!/usr/bin/env python3
"""Executa make c3-build e registra a evidência completa da tentativa.

Não instala dependências e não converte falhas em sucesso. O código de saída
é o mesmo do make; stdout/stderr são preservados em build/c3-build-capture.log
e um resumo JSON é salvo em build/c3-build-capture.json.
"""
from __future__ import annotations

import datetime as dt
import json
import os
import pathlib
import platform
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
BUILD = ROOT / "build"
LOG = BUILD / "c3-build-capture.log"
REPORT = BUILD / "c3-build-capture.json"


def main() -> int:
    make = shutil.which("make")
    if not make:
        print("ERRO: make não encontrado no PATH.", file=sys.stderr)
        return 127

    BUILD.mkdir(parents=True, exist_ok=True)
    started = dt.datetime.now(dt.timezone.utc)
    command = [make, "c3-build"]
    print("Fer C3.21 — tentativa real do pipeline")
    print("Comando:", " ".join(command))
    print("Log:", LOG.relative_to(ROOT))
    print("Relatório:", REPORT.relative_to(ROOT))
    print("Nenhuma dependência será instalada automaticamente.\n")

    proc = subprocess.run(
        command,
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
        check=False,
    )
    output = proc.stdout or ""
    LOG.write_text(output, encoding="utf-8")
    ended = dt.datetime.now(dt.timezone.utc)
    result = {
        "stage": "C3.21",
        "command": ["make", "c3-build"],
        "started_at_utc": started.isoformat(),
        "ended_at_utc": ended.isoformat(),
        "duration_seconds": round((ended - started).total_seconds(), 3),
        "exit_code": proc.returncode,
        "status": "SUCCESS" if proc.returncode == 0 else "BLOCKED_OR_FAILED",
        "host": {
            "system": platform.system(),
            "release": platform.release(),
            "machine": platform.machine(),
            "python": platform.python_version(),
        },
        "tool_paths": {
            name: shutil.which(name)
            for name in ("cargo", "rustc", "rustup", "grub-mkrescue", "grub2-mkrescue", "xorriso")
        },
        "log_file": str(LOG.relative_to(ROOT)),
        "notes": (
            "Pipeline completo concluído; consulte o log para evidências."
            if proc.returncode == 0 else
            "Pipeline interrompido com falha. Consulte o log; o status não representa aprovação."
        ),
    }
    REPORT.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(output, end="" if output.endswith("\n") or not output else "\n")
    print(f"\nCaptura concluída: exit={proc.returncode}")
    print(f"Relatório: {REPORT.relative_to(ROOT)}")
    return proc.returncode


if __name__ == "__main__":
    raise SystemExit(main())
