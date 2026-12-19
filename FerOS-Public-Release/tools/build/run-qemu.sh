#!/usr/bin/env bash
# Boot interativo. FER_DISPLAY=none|sdl|gtk (padrao: sdl). FER_ACCEL=auto|kvm|tcg (auto usa KVM se existir). FER_CPU (padrao: max, ou host com KVM). FER_DEBUG=1 mantem a VM parada ao desligar/reiniciar.
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION="0.25.0"
ISO="${ISO:-build/feros-v${VERSION}.iso}"
if [[ ! -s "$ISO" ]]; then
  echo "ISO não encontrada. Execute primeiro: make iso"
  exit 1
fi
if ! command -v qemu-system-x86_64 >/dev/null 2>&1; then
  echo "ERRO: QEMU não encontrado."
  echo "Fedora: sudo dnf install qemu-system-x86-core"
  exit 1
fi

DISK="build/fer-disk.img"
if [[ ! -s "$DISK" ]]; then
  echo "Criando disco IDE de teste (16 MiB): $DISK"
  mkdir -p build
  truncate -s 16M "$DISK"
fi

# Aceleracao: com KVM o sistema roda MUITO mais rapido que a emulacao pura (TCG). FER_ACCEL=tcg forca a emulacao.
ACCEL="${FER_ACCEL:-auto}"
CPU="${FER_CPU:-max}"
ARGS=()
if [[ "$ACCEL" == "auto" ]]; then
  if [[ -r /dev/kvm && -w /dev/kvm ]]; then ACCEL=kvm; else ACCEL=tcg; fi
fi
if [[ "$ACCEL" == "kvm" ]]; then
  ARGS+=(-accel kvm); [[ -z "${FER_CPU:-}" ]] && CPU=host
  echo "[run-qemu] KVM ligado (cpu $CPU)"
else
  ARGS+=(-accel "tcg,thread=multi"); echo "[run-qemu] sem KVM: emulacao pura (lenta). Veja: ls -l /dev/kvm; grupo 'kvm'"
fi
# Desligar/reiniciar de verdade: sem -no-shutdown (a janela fecha ao desligar) e sem -no-reboot (reinicia na mesma janela).
# FER_DEBUG=1 volta com as duas flags (a VM para em vez de fechar/reiniciar: util para ler o log de uma falha).
if [[ "${FER_DEBUG:-0}" == "1" ]]; then ARGS+=(-no-reboot -no-shutdown); fi

# C27.3: o QEMU e diferente do Surface Go em duas coisas que o Monitor e o serial mostram (e esta certo que mostrem):
#   - 1 processador ("Nucleos: 1 de 1"); o Surface tem 2 nucleos/4 threads. FER_SMP=2 liga dois (testado sem KVM).
#   - sem TSC invariante ("[TEMPO] relogio sob demanda indisponivel ... PIT a 1000 Hz"): o QEMU esconde o invtsc por
#     padrao. Com KVM, FER_CPU="host,migratable=no,+invtsc" o expoe e o kernel usa o relogio sob demanda, como no Surface.
exec qemu-system-x86_64 \
  -machine pc \
  -cpu "$CPU" \
  -smp "${FER_SMP:-1}" \
  -m "${FER_MEM:-1G}" \
  "${ARGS[@]}" \
  -drive file="$DISK",format=raw,if=ide,index=0 \
  -cdrom "$ISO" \
  -boot d \
  -nic user,model=e1000 \
  -display "${FER_DISPLAY:-sdl}" \
  -serial stdio
