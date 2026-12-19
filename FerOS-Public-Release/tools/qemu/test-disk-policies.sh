#!/usr/bin/env bash
# Politicas de seguranca do disco, no QEMU (sem janela). Requer a ISO (make iso).
# O kernel so formata disco VIRGEM; em qualquer outro caso nao pode alterar nenhum byte do disco.
#   1) disco com assinatura "NEXTFS01" (NextFS v1)  -> NAO formata, raiz em RamFs
#   2) volume v2 com CRC do superbloco invalido     -> NAO altera, raiz em RamFs
#   3) sem disco ATA                                -> raiz em RamFs
# Em todos os casos os autotestes de boot precisam passar e o hash do disco ficar IDENTICO.
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION="0.25.0"
ISO="build/feros-v${VERSION}.iso"
TIMEOUT="${FER_BOOT_TIMEOUT:-90}"
[[ -s "$ISO" ]] || { echo "ISO não encontrada. Execute primeiro: make iso"; exit 1; }
ISO="$(bash tools/qemu/iso-autotestes.sh)"   # C27.4: a ISO normal sobe sem os autotestes
command -v qemu-system-x86_64 >/dev/null 2>&1 || { echo "ERRO: QEMU não encontrado."; exit 1; }
command -v sha256sum >/dev/null 2>&1 || { echo "ERRO: sha256sum não encontrado."; exit 1; }
FAILS=0
fail() { echo "  FALHA: $*"; FAILS=$((FAILS + 1)); }
expect() { if grep -q -- "$2" "$1"; then echo "  ok: $3"; else fail "$3 (padrao ausente: $2)"; fi; }

run_qemu() { # nome disco|"" -> escreve build/pol-NOME.log e espera o fim dos autotestes
  local name="$1" disk="$2" log="build/pol-$1.log" drive=()
  [[ -n "$disk" ]] && drive=(-drive "file=$disk,format=raw,if=ide,index=0")
  rm -f "$log"
  qemu-system-x86_64 -machine pc -cpu qemu64 -m 256M "${drive[@]}" -cdrom "$ISO" -boot d \
    -display none -serial "file:$log" -no-reboot -no-shutdown >/dev/null 2>&1 &
  local pid=$! waited=0
  while ! grep -q "SELFTEST COMPLETE" "$log" 2>/dev/null; do
    sleep 0.5; waited=$((waited + 1))
    if (( waited > TIMEOUT * 2 )); then break; fi
    kill -0 "$pid" 2>/dev/null || break
  done
  kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  tr -d '\r' < "$log" > "$log.txt"; mv "$log.txt" "$log"
}

boot() { # nome disco|"" : boot que deve ficar em RamFs sem formatar nada
  run_qemu "$1" "$2"
  local log="build/pol-$1.log"
  echo "== $1: $(grep -o 'SELFTEST COMPLETE: [0-9]*/[0-9]*' "$log" || echo 'SEM RESULTADO')"
  expect "$log" "TODOS OS TESTES PASSARAM" "autotestes passaram"
  expect "$log" "/ (ramfs)" "raiz em RamFs (volatil)"
  if grep -q "formatando" "$log"; then fail "o kernel tentou formatar o disco"; else echo "  ok: nao formatou"; fi
}

# 1) NextFS v1 (assinatura antiga no setor 1)
D1=build/pol-v1.img; rm -f "$D1"; truncate -s 16M "$D1"
printf 'NEXTFS01' | dd of="$D1" bs=1 seek=512 conv=notrunc status=none
H1=$(sha256sum "$D1" | cut -d' ' -f1)
boot v1 "$D1"
expect build/pol-v1.log "NAO formatado" "avisou que nao formatou"
[[ "$(sha256sum "$D1" | cut -d' ' -f1)" == "$H1" ]] && echo "  ok: hash do disco identico" || fail "disco v1 foi ALTERADO"

# 2) v2 com CRC invalido: formata um disco virgem, corrompe 1 byte coberto pelo CRC do superbloco
D2=build/pol-crc.img; rm -f "$D2"; truncate -s 16M "$D2"
run_qemu prep "$D2"
expect build/pol-prep.log "Formatacao concluida" "preparo: o disco virgem foi formatado (so este)"
printf '\xff' | dd of="$D2" bs=1 seek=$((512 + 100)) conv=notrunc status=none
H2=$(sha256sum "$D2" | cut -d' ' -f1)
boot crc "$D2"
expect build/pol-crc.log "ERRO ao montar volume" "reportou erro de montagem"
[[ "$(sha256sum "$D2" | cut -d' ' -f1)" == "$H2" ]] && echo "  ok: hash do disco identico" || fail "disco com CRC invalido foi ALTERADO"

# 3) sem disco
boot nodisk ""
expect build/pol-nodisk.log "Sem disco (driver Ring 3 ausente ou sem disco ATA)" "detectou ausencia de disco"

echo
if (( FAILS == 0 )); then echo "DISCO: TODAS AS POLITICAS OK"; else echo "DISCO: $FAILS FALHA(S)"; exit 1; fi
