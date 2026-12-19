#!/usr/bin/env bash
# C22.8: compila o carregador UEFI do FerOS (boot/uefi-loader) -> build/FERLOAD.EFI
set -euo pipefail
cd "$(dirname "$0")/../.."
TC="${FER_TOOLCHAIN:-stable}"
( cd boot/uefi-loader && RUSTC_BOOTSTRAP=1 RUSTUP_TOOLCHAIN="$TC" cargo build --release --ignore-rust-version \
    --target x86_64-unknown-uefi -Z build-std=core,alloc,compiler_builtins -Z build-std-features=compiler-builtins-mem \
    --target-dir ../../target-uefi )
mkdir -p build
cp target-uefi/x86_64-unknown-uefi/release/ferload.efi build/FERLOAD.EFI
echo "  + carregador UEFI do FerOS: build/FERLOAD.EFI ($(stat -c %s build/FERLOAD.EFI) bytes)"
