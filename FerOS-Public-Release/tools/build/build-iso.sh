#!/usr/bin/env bash
# FerOS — gera a ISO de boot: kernel (boot/x86_64) + módulos Ring 3 (build/*.nximg) + GRUB.
# Use `make iso` (compila kernel e userland antes) ou rode depois de build-kernel.sh e build-userland.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
source tools/build/toolchain.sh

VERSION="0.25.0"
ISO="${ISO_OUT:-build/feros-v${VERSION}.iso}"

echo "======================================"
echo " FerOS v${VERSION} (C14) - build da ISO"
echo "======================================"

GRUB_CMD="$(command -v grub-mkrescue || command -v grub2-mkrescue || true)"
if [[ -z "$GRUB_CMD" ]]; then
  echo "ERRO: grub-mkrescue/grub2-mkrescue não encontrado."
  echo "Fedora: sudo dnf install grub2-tools-extra grub2-pc-modules grub2-efi-x64-modules"
  exit 1
fi
command -v xorriso >/dev/null 2>&1 || { echo "ERRO: xorriso não encontrado. Fedora: sudo dnf install xorriso"; exit 1; }

if [[ "${FER_SKIP_KERNEL_BUILD:-0}" != "1" ]]; then
  bash tools/build/build-kernel.sh
fi
test -s "$KERNEL_ELF" || { echo "ERRO: falta $KERNEL_ELF (rode tools/build/build-kernel.sh)"; exit 1; }

echo "[iso] preparando arquivos..."
rm -rf build/iso
mkdir -p build/iso/boot/grub
cp "$KERNEL_ELF" build/iso/boot/feros-x86_64.elf

test -s build/disk.nximg || { echo "ERRO: falta build/disk.nximg (driver de disco em Ring 3). Rode tools/build/build-userland.sh antes."; exit 1; }
# Modulos Ring 3 (nome GRUB <- arquivo): disk <- build/disk.nximg, gui <- build/gui.nximg,
# net <- build/net.nximg, media <- build/media.nximg, web <- build/web.nximg,
# files <- build/files.nximg, wifidiag <- build/wifidiag.nximg, photos <- build/photos.nximg,
# vids <- build/vids.nximg, acpi <- build/acpi.nximg (C21). So o disk e obrigatorio; sem os demais o app roda dentro da GUI.
NET_IMG="${NET_IMG:-build/net.nximg}"   # tools/qemu/test-tls.py usa uma imagem de TESTE do net-svc (com CA extra)
for m in disk gui net media web files wifidiag photos vids acpi usb audio input display grid8; do
  src="build/$m.nximg"
  [[ "$m" == net ]] && src="$NET_IMG"
  if [[ -s "$src" ]]; then
    cp "$src" "build/iso/boot/$m.nximg"
    echo "  + modulo Ring 3 '$m': $src ($(stat -c %s "$src") bytes)"
  else
    echo "  (sem $src: modulo '$m' ausente; o kernel segue sem ele)"
  fi
done
# C17: a midia de instalacao leva o kernel cru (modulo 'kernel'), o GRUB UEFI que o Instalador grava na particao EFI
# (modulo 'efiboot') e o manifesto assinado com o SHA-256 de tudo (modulo 'manifest').
EFI_MODS="part_gpt part_msdos fat normal configfile multiboot2 all_video efi_gop efi_uga video_bochs video_cirrus gfxterm font loadenv test echo search search_fs_file search_fs_uuid search_label ls cat sleep reboot halt true minicmd"
# C19: no Fedora o programa se chama grub2-mkimage (e os modulos vem do pacote grub2-efi-x64-modules)
GRUB_MKIMAGE="$(command -v grub-mkimage || command -v grub2-mkimage || true)"
EFI_DIR=""
for d in /usr/lib/grub/x86_64-efi /usr/lib/grub2/x86_64-efi /usr/share/grub2/x86_64-efi; do
  [[ -f "$d/normal.mod" ]] && { EFI_DIR="$d"; break; }
done
if [[ -n "$EFI_DIR" && -n "$GRUB_MKIMAGE" ]]; then
  "$GRUB_MKIMAGE" -d "$EFI_DIR" -O x86_64-efi -p /boot/grub -o build/BOOTX64.EFI $EFI_MODS
  # C22.8: no disco instalado o BOOTX64.EFI e o carregador do FerOS (sem GRUB no caminho); o GRUB vai para o slot
  # (\feros\<slot>\grubx64.efi) e o carregador passa a vez a ele se algo falhar. A midia (ISO/pendrive) continua
  # subindo pelo GRUB do grub-mkrescue.
  cp build/BOOTX64.EFI build/iso/boot/grubx64.efi
  echo "  + GRUB UEFI de reserva: build/iso/boot/grubx64.efi ($(stat -c %s build/BOOTX64.EFI) bytes, modulos de $EFI_DIR)"
  if bash tools/build/build-uefi-loader.sh; then
    cp build/FERLOAD.EFI build/iso/boot/efiboot.img
  else
    echo "  AVISO: carregador UEFI do FerOS nao compilou; o disco instalado sobe pelo GRUB"
    cp build/BOOTX64.EFI build/iso/boot/efiboot.img
  fi
else
  echo "  AVISO: sem os modulos UEFI do GRUB (x86_64-efi): a ISO NAO sobe por UEFI (o Surface Go so inicia por UEFI)"
  echo "         e o Instalador recusa instalar. Instale e rode 'make iso' de novo:"
  echo "           Fedora:        sudo dnf install grub2-efi-x64-modules"
  echo "           Debian/Ubuntu: sudo apt install grub-efi-amd64-bin"
  echo "           Arch:          sudo pacman -S grub"
  printf 'sem GRUB UEFI neste build\n' > build/iso/boot/efiboot.img  # o grub.cfg carrega o modulo de qualquer jeito
fi
BUILD_ID="$(cat build/build-id.txt 2>/dev/null || date +%Y%m%d.%H%M)"
MODS=()
for m in disk gui net media web files wifidiag photos vids acpi usb audio input display grid8; do [[ -s "build/iso/boot/$m.nximg" ]] && MODS+=(--module "$m=build/iso/boot/$m.nximg"); done
# C22.8: o GRUB de reserva vai para o slot (nao entra no boot.cfg: o Instalador pula o modulo 'grubefi')
[[ -s build/iso/boot/grubx64.efi ]] && MODS+=(--module "grubefi=build/iso/boot/grubx64.efi")
BOOT_ARG=()
[[ -s build/iso/boot/efiboot.img ]] && BOOT_ARG=(--boot build/iso/boot/efiboot.img)
python3 tools/build/feros_update.py manifest --out build/iso/boot/manifest.txt --build "$BUILD_ID" --version 0.25.0 \
  --kernel build/iso/boot/feros-x86_64.elf "${MODS[@]}" "${BOOT_ARG[@]}"
cp build/iso/boot/manifest.txt build/manifest.txt
cp boot/x86_64/grub/grub.cfg build/iso/boot/grub/grub.cfg
# FER_GFXMODE=1024x768x32 gera uma ISO com o modo de video antigo (sem tentar o nativo do aparelho)
if [ -n "${FER_GFXMODE:-}" ]; then sed -i "s/^set gfxmode=.*/set gfxmode=${FER_GFXMODE}/" build/iso/boot/grub/grub.cfg; fi
# FER_GRUB_CMDLINE="fer.selftest=0" acrescenta opcoes a todas as entradas (testes automatizados)
if [ -n "${FER_GRUB_CMDLINE:-}" ]; then sed -i "s#\(multiboot2 /boot/feros-x86_64.elf\)#\1 ${FER_GRUB_CMDLINE}#" build/iso/boot/grub/grub.cfg; fi

echo "[iso] gerando $ISO..."
"$GRUB_CMD" -o "$ISO" build/iso >/dev/null 2>&1
echo
echo "ISO criada: $ISO"
