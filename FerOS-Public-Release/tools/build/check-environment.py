#!/usr/bin/env python3
"""Preflight reproduzivel do ambiente de build e testes do Fer.

Nao compila o kernel, nao gera ISO e nao inicia QEMU. Apenas verifica
ferramentas, toolchain, dependencias Python e arquivos esperados.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import os
import pathlib
import shutil
import subprocess
import sys
from dataclasses import asdict, dataclass

ROOT = pathlib.Path(__file__).resolve().parents[2]
TOOLCHAIN = os.environ.get("FER_TOOLCHAIN", "nightly")


@dataclass
class Check:
    name: str
    status: str
    detail: str
    required: bool = True


checks: list[Check] = []


def add(name: str, ok: bool, detail: str, required: bool = True) -> None:
    checks.append(Check(name, "OK" if ok else ("FALTA" if required else "AVISO"), detail, required))


def command_version(command: list[str], timeout: int = 8) -> tuple[bool, str]:
    try:
        p = subprocess.run(command, cwd=ROOT, text=True, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, timeout=timeout, check=False)
        output = (p.stdout or "").strip().splitlines()
        first = output[0] if output else f"exit={p.returncode}"
        return p.returncode == 0, first[:240]
    except (OSError, subprocess.TimeoutExpired) as exc:
        return False, str(exc)


def find_any(names: tuple[str, ...]) -> str | None:
    for name in names:
        found = shutil.which(name)
        if found:
            return found
    return None


def check_executable(label: str, names: tuple[str, ...], version_args: tuple[str, ...] = ("--version",),
                     required: bool = True) -> str | None:
    path = find_any(names)
    if not path:
        add(label, False, "nao encontrado no PATH" + (f" (aceita: {', '.join(names)})"), required)
        return None
    ok, detail = command_version([path, *version_args])
    add(label, ok, f"{path} — {detail}", required)
    return path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="imprime o relatorio em JSON")
    parser.add_argument("--profile", choices=("build", "full"), default="full",
                        help="build: Rust + GRUB + xorriso; full: inclui QEMU e dependencias das suites")
    args = parser.parse_args()

    if not args.json:
        print(f"Fer C3.20 — preflight | raiz: {ROOT}")
        print(f"Toolchain solicitada: {TOOLCHAIN}")
        print("Este comando nao executa build, ISO ou QEMU.\n")

    for label, names in [
        ("Python 3", ("python3",)),
        ("Make", ("make",)),
        ("GNU assembler", ("as",)),
        ("GNU linker", ("ld",)),
        ("Cargo", ("cargo",)),
        ("Rustc", ("rustc",)),
        ("Rustup", ("rustup",)),
    ]:
        check_executable(label, names)
    if args.profile == "full":
        check_executable("QEMU x86_64", ("qemu-system-x86_64",))
    else:
        add("QEMU x86_64", True, "dispensado no perfil build; exigido no perfil full", required=False)

    grub = check_executable("GRUB ISO builder", ("grub-mkrescue", "grub2-mkrescue"))
    check_executable("xorriso", ("xorriso",))
    check_executable("GRUB Multiboot checker", ("grub-file", "grub2-file"), required=False)

    # Confere a toolchain explicitamente selecionada pelo fluxo do projeto.
    rustup = shutil.which("rustup")
    if rustup:
        ok, detail = command_version([rustup, "toolchain", "list"])
        add("Rust toolchain list", ok, detail)
        if ok:
            try:
                listing = subprocess.run([rustup, "toolchain", "list"], cwd=ROOT, text=True,
                                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                         timeout=10, check=False).stdout
            except (OSError, subprocess.TimeoutExpired):
                listing = ""
            installed = any(line.split()[0] == TOOLCHAIN or line.split()[0].startswith(TOOLCHAIN + "-")
                            for line in listing.splitlines() if line.split())
            add(f"Toolchain {TOOLCHAIN}", installed, "instalada" if installed else
                f"nao aparece em `rustup toolchain list` ({TOOLCHAIN})")
            if installed:
                ok, detail = command_version(["rustc", f"+{TOOLCHAIN}", "--version"])
                add(f"rustc +{TOOLCHAIN}", ok, detail)
                ok, detail = command_version(["cargo", f"+{TOOLCHAIN}", "--version"])
                add(f"cargo +{TOOLCHAIN}", ok, detail)
                ok, detail = command_version([rustup, "component", "list", "--installed", "--toolchain", TOOLCHAIN])
                if ok:
                    try:
                        components = subprocess.run(
                            [rustup, "component", "list", "--installed", "--toolchain", TOOLCHAIN],
                            cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            timeout=10, check=False).stdout
                    except (OSError, subprocess.TimeoutExpired):
                        components = ""
                    has_src = any(line.startswith("rust-src") for line in components.splitlines())
                    add(f"rust-src ({TOOLCHAIN})", has_src, "componente instalado" if has_src else
                        "componente rust-src ausente")
                else:
                    add(f"rust-src ({TOOLCHAIN})", False, detail)
                try:
                    targets = subprocess.run(
                        [rustup, "target", "list", "--installed", "--toolchain", TOOLCHAIN],
                        cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                        timeout=10, check=False)
                    has_target = targets.returncode == 0 and "x86_64-unknown-none" in targets.stdout.split()
                    add(f"target x86_64-unknown-none ({TOOLCHAIN})", has_target,
                        "target instalado" if has_target else "target do kernel ausente")
                except (OSError, subprocess.TimeoutExpired) as exc:
                    add(f"target x86_64-unknown-none ({TOOLCHAIN})", False, str(exc))
    else:
        add("Toolchain Rust selecionada", False, "rustup ausente; nao foi possivel verificar nightly/rust-src/target")

    # QEMU deve expor a maquina pc e os modelos de CPU usados pela suite automatizada.
    qemu = shutil.which("qemu-system-x86_64")
    if qemu and args.profile == "full":
        try:
            machine = subprocess.run([qemu, "-machine", "help"], cwd=ROOT, text=True,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                     timeout=10, check=False)
            has_pc = machine.returncode == 0 and any(line.strip().split(",", 1)[0] == "pc"
                                                     for line in machine.stdout.splitlines())
            add("QEMU machine pc", has_pc, "maquina pc listada" if has_pc else
                (machine.stdout.strip().splitlines()[0] if machine.stdout.strip() else "pc nao listado"))
            cpu = subprocess.run([qemu, "-cpu", "help"], cwd=ROOT, text=True,
                                 stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                 timeout=10, check=False)
            has_cpu = cpu.returncode == 0 and "qemu64" in cpu.stdout and "max" in cpu.stdout
            add("QEMU CPU models qemu64/max", has_cpu, "modelos qemu64 e max listados" if has_cpu else
                "nao foi possivel confirmar qemu64 e max")
        except (OSError, subprocess.TimeoutExpired) as exc:
            add("QEMU machine/CPU models", False, str(exc))

    # Dependencias especificas dos testes de rede/TLS.
    for module, label in [("PIL", "Pillow (test-net)"), ("cryptography", "cryptography (test-tls)")]:
        available = importlib.util.find_spec(module) is not None
        required = args.profile == "full"
        add(label, available, "modulo Python disponivel" if available else f"modulo `{module}` ausente", required=required)

    # Arquivos de projeto essenciais e scripts invocados pelos alvos make.
    required_files = [
        "Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml",
        "kernel/src/arch/x86_64/trap.S", "tools/build/build-userland.sh", "tools/build/build-iso.sh",
        "tools/qemu/test-qemu.sh", "tools/contracts/test-c3-contracts.py",
        "tools/qemu/test-gui.py", "tools/qemu/test-net.py", "tools/qemu/test-tls.py",
        "tools/fer-pack/pack-image.py", "boot/x86_64/grub/grub.cfg", "boot/x86_64/linker.ld",
    ]
    for rel in required_files:
        present = (ROOT / rel).is_file()
        add(f"Arquivo {rel}", present, "presente" if present else "arquivo ausente")

    # Valida a sintaxe dos scripts bash sem executa-los.
    bash = shutil.which("bash")
    if bash:
        for rel in ["tools/build/build-userland.sh", "tools/build/build-iso.sh", "tools/qemu/test-qemu.sh"]:
            p = subprocess.run([bash, "-n", str(ROOT / rel)], cwd=ROOT,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True, check=False)
            add(f"bash -n {rel}", p.returncode == 0, (p.stdout.strip() or "sintaxe valida")[:240])

    failures = sum(c.status == "FALTA" and c.required for c in checks)
    warnings = sum(c.status == "AVISO" for c in checks)
    if args.json:
        print(json.dumps({
            "stage": "C3.20",
            "profile": args.profile,
            "toolchain": TOOLCHAIN,
            "root": ".",
            "required_failures": failures,
            "warnings": warnings,
            "checks": [asdict(c) for c in checks],
        }, ensure_ascii=False, indent=2))
    else:
        for c in checks:
            mark = "OK" if c.status == "OK" else ("AVISO" if c.status == "AVISO" else "FALTA")
            print(f"[{mark:5}] {c.name}: {c.detail}")
        print("\n" + "=" * 68)
        if failures:
            print(f"PRÉ-VALIDAÇÃO BLOQUEADA: {failures} requisito(s) obrigatório(s) ausente(s); {warnings} aviso(s).")
            target = "make c3-preflight-build" if args.profile == "build" else "make c3-preflight"
            print(f"Instale/corrija os itens marcados FALTA e execute novamente: {target}")
        else:
            print(f"PRÉ-VALIDAÇÃO APROVADA: requisitos obrigatórios presentes; {warnings} aviso(s).")
            print("Isso libera a tentativa de build/testes, mas ainda nao significa que passaram.")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
