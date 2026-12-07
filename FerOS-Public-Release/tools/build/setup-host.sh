#!/usr/bin/env bash
# Preparacao guiada do host Fer C3. Nao instala nada sem modo explicito.
set -euo pipefail

MODE="${1:---help}"
ARCH="$(uname -m)"
OS_ID="unknown"
OS_LIKE=""
if [[ -r /etc/os-release ]]; then
  # shellcheck disable=SC1091
  . /etc/os-release
  OS_ID="${ID:-unknown}"
  OS_LIKE="${ID_LIKE:-}"
fi

SUDO=()
need_root() {
  if [[ "${EUID}" -eq 0 ]]; then return 0; fi
  command -v sudo >/dev/null 2>&1 || {
    echo "ERRO: sudo nao encontrado; execute como root ou instale sudo." >&2
    exit 1
  }
  SUDO=(sudo)
}

run_build_system_install() {
  need_root
  case "$OS_ID" in
    debian|ubuntu|linuxmint|pop)
      "${SUDO[@]}" apt-get update
      "${SUDO[@]}" apt-get install -y build-essential make binutils curl ca-certificates \
        python3 python3-pil python3-cryptography grub-common grub-pc-bin grub-efi-amd64-bin xorriso
      ;;
    fedora)
      "${SUDO[@]}" dnf install -y gcc make binutils curl ca-certificates \
        python3 python3-pillow python3-cryptography grub2-tools-extra grub2-pc-modules grub2-efi-x64-modules xorriso
      ;;
    arch|manjaro|endeavouros)
      "${SUDO[@]}" pacman -Sy --needed --noconfirm base-devel binutils curl ca-certificates \
        python python-pillow python-cryptography grub xorriso
      ;;
    *)
      echo "Distribuicao nao suportada automaticamente: $OS_ID (ID_LIKE=$OS_LIKE)" >&2
      echo "Use --print-commands e adapte os pacotes para sua distribuicao." >&2
      exit 2
      ;;
  esac
}

run_system_install() {
  need_root
  case "$OS_ID" in
    debian|ubuntu|linuxmint|pop)
      "${SUDO[@]}" apt-get update
      "${SUDO[@]}" apt-get install -y build-essential make binutils curl ca-certificates \
        python3 python3-pil python3-cryptography qemu-system-x86 \
        grub-common grub-pc-bin grub-efi-amd64-bin xorriso ovmf mtools
      ;;
    fedora)
      "${SUDO[@]}" dnf install -y gcc make binutils curl ca-certificates \
        python3 python3-pillow python3-cryptography qemu-system-x86-core \
        grub2-tools-extra grub2-pc-modules grub2-efi-x64-modules xorriso edk2-ovmf mtools
      ;;
    arch|manjaro|endeavouros)
      "${SUDO[@]}" pacman -Sy --needed --noconfirm base-devel binutils curl ca-certificates \
        python python-pillow python-cryptography qemu-system-x86 grub xorriso edk2-ovmf mtools
      ;;
    *)
      echo "Distribuicao nao suportada automaticamente: $OS_ID (ID_LIKE=$OS_LIKE)" >&2
      echo "Use --print-commands e adapte os pacotes para sua distribuicao." >&2
      exit 2
      ;;
  esac
}

install_rust() {
  [[ "$ARCH" == "x86_64" ]] || {
    echo "ERRO: instalador automatico do rustup nesta etapa suporta somente x86_64; arquitetura: $ARCH" >&2
    exit 2
  }
  command -v curl >/dev/null 2>&1 || {
    echo "ERRO: curl ausente. Instale curl/ca-certificates e tente novamente." >&2
    exit 1
  }
  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  echo "Baixando rustup-init oficial para x86_64-unknown-linux-gnu..."
  curl --fail --location --proto '=https' --tlsv1.2 \
    https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init \
    --output "$tmp/rustup-init"
  chmod 700 "$tmp/rustup-init"
  "$tmp/rustup-init" --profile minimal --default-toolchain none --no-modify-path -y
  local rustup_bin="${CARGO_HOME:-$HOME/.cargo}/bin/rustup"
  [[ -x "$rustup_bin" ]] || {
    echo "ERRO: rustup-init terminou, mas $rustup_bin nao foi encontrado." >&2
    exit 1
  }
  "$rustup_bin" toolchain install nightly --profile minimal --component rust-src
  "$rustup_bin" target add x86_64-unknown-none --toolchain nightly
  echo
  echo "Rust nightly preparado. Abra um novo terminal ou carregue:"
  echo "  source \"${CARGO_HOME:-$HOME/.cargo}/env\""
}

print_build_commands() {
  echo "Fer C3.20 — comandos de build/ISO (nenhum comando sera executado)"
  echo "Distribuicao: $OS_ID (ID_LIKE=$OS_LIKE), arquitetura: $ARCH"
  case "$OS_ID" in
    debian|ubuntu|linuxmint|pop)
      echo "  sudo apt-get update"
      echo "  sudo apt-get install -y build-essential make binutils curl ca-certificates python3 python3-pil grub-common grub-pc-bin xorriso"
      ;;
    fedora)
      echo "  sudo dnf install -y gcc make binutils curl ca-certificates python3 python3-pillow grub2-tools-extra grub2-pc-modules xorriso"
      ;;
    arch|manjaro|endeavouros)
      echo "  sudo pacman -Sy --needed base-devel binutils curl ca-certificates python python-pillow grub xorriso"
      ;;
    *)
      echo "Distribuicao sem receita automatica; consulte os nomes de pacotes do seu gerenciador."
      ;;
  esac
  echo "  bash tools/build/setup-host.sh --prepare-build  # instala rustup/nightly e valida o host"
  echo "  make c3-preflight-build && make c3-build"
}

print_commands() {
  echo "Fer C3.20 — comandos de preparacao (nenhum comando sera executado)"
  echo "Distribuicao: $OS_ID (ID_LIKE=$OS_LIKE), arquitetura: $ARCH"
  case "$OS_ID" in
    debian|ubuntu|linuxmint|pop)
      echo "Dependencias do sistema:"
      echo "  sudo apt-get update"
      echo "  sudo apt-get install -y build-essential make binutils curl ca-certificates python3 python3-pil python3-cryptography qemu-system-x86 grub-common grub-pc-bin grub-efi-amd64-bin xorriso ovmf"
      ;;
    fedora)
      echo "Dependencias do sistema:"
      echo "  sudo dnf install -y gcc make binutils curl ca-certificates python3 python3-pillow python3-cryptography qemu-system-x86-core grub2-tools-extra grub2-pc-modules grub2-efi-x64-modules xorriso edk2-ovmf"
      ;;
    arch|manjaro|endeavouros)
      echo "Dependencias do sistema:"
      echo "  sudo pacman -Sy --needed base-devel binutils curl ca-certificates python python-pillow python-cryptography qemu-system-x86 grub xorriso"
      ;;
    *)
      echo "Distribuicao sem receita automatica; consulte os nomes de pacotes do seu gerenciador."
      ;;
  esac
  echo "Toolchain Rust oficial do projeto:"
  echo "  rustup toolchain install nightly --profile minimal --component rust-src"
  echo "  rustup target add x86_64-unknown-none --toolchain nightly"
  echo "Depois:"
  echo "  source \"${CARGO_HOME:-$HOME/.cargo}/env\""
  echo "  make c3-preflight"
}

case "$MODE" in
  --help|-h)
    echo "Uso: $0 [--print-commands|--print-build-commands|--install-build-deps|--install-system-deps|--install-rust|--prepare-build|--all]"
    echo "  --print-commands       mostra comandos completos sem executar alteracoes"
    echo "  --print-build-commands mostra somente comandos para build/ISO"
    echo "  --install-build-deps   instala somente dependencias para compilar/gerar ISO (usa sudo)"
    echo "  --install-system-deps  instala dependencias completas, incluindo QEMU (usa sudo)"
    echo "  --install-rust         instala rustup e nightly + rust-src + target x86_64-unknown-none"
    echo "  --prepare-build        instala deps de build + Rust e executa o preflight build"
    echo "  --all                  instala dependencias completas e toolchain Rust"
    ;;
  --print-commands)
    print_commands
    ;;
  --print-build-commands)
    print_build_commands
    ;;
  --install-build-deps)
    run_build_system_install
    ;;
  --install-system-deps)
    run_system_install
    ;;
  --install-rust)
    install_rust
    ;;
  --prepare-build)
    run_build_system_install
    install_rust
    export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
    echo "Executando preflight de build..."
    python3 "$(dirname "$0")/check-c3-environment.py" --profile build
    ;;
  --all)
    run_system_install
    install_rust
    ;;
  *)
    echo "Opcao desconhecida: $MODE" >&2
    echo "Use --help." >&2
    exit 2
    ;;
esac
