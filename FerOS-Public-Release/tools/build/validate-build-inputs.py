#!/usr/bin/env python3
"""Valida a coerencia estrutural dos insumos de build e da ISO do Fer.

Nao executa Cargo, linker, GRUB, xorriso ou QEMU. Serve como gate rapido
antes da compilacao real e valida manifestos, alvos, scripts e modulos GRUB.
"""
from __future__ import annotations
import argparse
import json
import pathlib
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
checks: list[dict[str, str]] = []

def add(name: str, ok: bool, detail: str) -> None:
    checks.append({"name": name, "status": "OK" if ok else "FALHA", "detail": detail})

def read_toml(path: pathlib.Path):
    try:
        with path.open("rb") as f:
            return tomllib.load(f)
    except (OSError, tomllib.TOMLDecodeError) as exc:
        add(f"TOML {path.relative_to(ROOT)}", False, str(exc))
        return None

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--json", action="store_true", help="imprime resultado em JSON")
    args = ap.parse_args()

    root_manifest = read_toml(ROOT / "Cargo.toml")
    if root_manifest is not None:
        ws = root_manifest.get("workspace", {})
        members = ws.get("members", [])
        missing = [m for m in members if not (ROOT / m / "Cargo.toml").is_file()]
        add("workspace FerOS: membros", not missing,
            "todos os manifests existem" if not missing else "ausentes: " + ", ".join(missing))
        package = ws.get("package", {})
        add("versao do workspace", bool(package.get("version")), str(package.get("version", "nao definida")))
        add("perfil userland", "userland" in root_manifest.get("profile", {}),
            "perfil [profile.userland] para o alvo x86_64-fer-user")
        # C14: kernel, sistema e aplicativos vivem num workspace unico (antes: kernel + userland/)
        for package, path in (("fer-gui", "apps/shell"), ("disk-svc", "system/drivers/storage/disk-svc"),
                              ("net-svc", "system/services/net-svc"), ("fer-demo", "apps/demo"),
                              ("feros-x86_64-boot", "boot/x86_64"), ("fer-kernel", "kernel")):
            manifest = read_toml(ROOT / path / "Cargo.toml")
            declared = manifest.get("package", {}).get("name") if manifest else None
            add(f"pacote {package}", declared == package and path in members, f"{path}: package.name={declared!r}")

    target = ROOT / "system/runtime/fer-rt/x86_64-fer-user.json"
    try:
        spec = json.loads(target.read_text())
        valid = (spec.get("arch") == "x86_64" and str(spec.get("target-pointer-width")) == "64"
                 and spec.get("panic-strategy") == "abort" and "+sse2" in spec.get("features", ""))
        add("target JSON Ring 3", valid, "arquitetura, largura, panic e SSE2 conferidos")
    except (OSError, json.JSONDecodeError) as exc:
        add("target JSON Ring 3", False, str(exc))

    scripts = ["tools/build/toolchain.sh", "tools/build/build-kernel.sh", "tools/build/build-userland.sh", "tools/build/build-iso.sh", "tools/qemu/test-qemu.sh",
               "tools/qemu/test-disk-policies.sh", "tools/build/run-qemu.sh", "tools/qemu/test-gui.py",
               "tools/qemu/test-net.py", "tools/qemu/test-tls.py", "tools/fer-pack/pack-image.py"]
    missing = [s for s in scripts if not (ROOT / s).is_file()]
    add("scripts do pipeline", not missing, "todos presentes" if not missing else "ausentes: " + ", ".join(missing))

    grub_path = ROOT / "boot/x86_64/grub/grub.cfg"
    try:
        grub = grub_path.read_text()
        modules = {"disk": "/boot/disk.nximg", "gui": "/boot/gui.nximg", "net": "/boot/net.nximg"}
        for module, path in modules.items():
            ok = path in grub and f"module2 {path} {module}" in grub
            add(f"GRUB modulo {module}", ok, f"{path} declarado com nome {module}" if ok else "declaracao ausente/inconsistente")
        add("GRUB Multiboot2", "multiboot2 /boot/feros-x86_64.elf" in grub,
            "kernel ELF declarado via multiboot2")
        add("titulo GRUB", "FerOS v0.25.0" in grub and "v0.15.0" not in grub,
            "rotulos acompanham a versao do workspace" if "v0.15.0" not in grub else "rotulo legado v0.15.0 encontrado")
    except OSError as exc:
        add("GRUB config", False, str(exc))

    iso_script = (ROOT / "tools/build/build-iso.sh").read_text()
    user_script = (ROOT / "tools/build/build-userland.sh").read_text()
    add("pipeline ISO exige driver de disco", 'test -s build/disk.nximg' in iso_script,
        "driver disk.nximg e requisito explicito")
    add("pipeline userland empacota 3 modulos", all(x in user_script for x in
        ("build/gui.nximg", "build/disk.nximg", "build/net.nximg")),
        "GUI, disco e rede possuem comandos de empacotamento")

    failures = sum(c["status"] == "FALHA" for c in checks)
    if args.json:
        print(json.dumps({"stage": "C14", "checks": checks, "failures": failures}, ensure_ascii=False, indent=2))
    else:
        print(f"FerOS C14 — validação estrutural dos insumos de build ({ROOT})")
        for c in checks:
            print(f"[{c['status']:5}] {c['name']}: {c['detail']}")
        print(f"\nResultado: {len(checks)-failures}/{len(checks)} verificações OK; {failures} falha(s).")
        print("Este resultado não equivale a compilação, geração de ISO ou boot QEMU.")
    return 1 if failures else 0

if __name__ == "__main__":
    raise SystemExit(main())
