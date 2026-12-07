#!/usr/bin/env bash
# FerOS — prepara o toolchain para builds bare-metal (incluído pelos outros scripts).
#
# O kernel (x86_64-unknown-none) e o userland (alvo próprio x86_64-fer-user) são
# compilados com `-Z build-std`, que exige rust-src. Com toolchain stable usamos
# RUSTC_BOOTSTRAP=1 (o mesmo caminho "FER_TOOLCHAIN=stable" da árvore C3).
# Variáveis: FER_TOOLCHAIN (padrão: o do rust-toolchain.toml).

if [[ -n "${FER_TOOLCHAIN:-}" ]]; then
  export RUSTUP_TOOLCHAIN="$FER_TOOLCHAIN"
fi
if ! RUSTC_VV="$(rustc -vV 2>&1)"; then
  echo "ERRO: rustc indisponivel para este diretorio (o rustup instala o toolchain/componentes do rust-toolchain.toml):"
  echo "$RUSTC_VV" | tail -5
  echo "Dica: FER_TOOLCHAIN=<toolchain instalado> usa outro toolchain sem consultar o rust-toolchain.toml."
  exit 1
fi
CHANNEL="$(printf '%s\n' "$RUSTC_VV" | sed -n 's/^release: //p')"
if [[ "$CHANNEL" != *nightly* ]]; then
  export RUSTC_BOOTSTRAP=1
fi
SYSROOT="$(rustc --print sysroot)"
if [[ ! -f "$SYSROOT/lib/rustlib/src/rust/library/Cargo.lock" ]]; then
  echo "[toolchain] rust-src ausente em $SYSROOT; tentando: rustup component add rust-src"
  rustup component add rust-src || { echo "ERRO: instale o rust-src (rustup component add rust-src)"; exit 1; }
fi

BUILD_STD=(-Z build-std=core,alloc,compiler_builtins -Z build-std-features=compiler-builtins-mem)
USER_TARGET="system/runtime/fer-rt/x86_64-fer-user.json"
USER_OUT="target/x86_64-fer-user/userland"
KERNEL_TARGET="x86_64-unknown-none"
KERNEL_ELF="target/${KERNEL_TARGET}/release/feros-x86_64-boot"
