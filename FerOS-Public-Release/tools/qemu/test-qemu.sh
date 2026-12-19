#!/usr/bin/env bash
# Teste automatizado de boot no QEMU (sem janela). Requer a ISO (make iso).
#   boot 1: disco virgem  -> formata, roda todos os autotestes
#   boot 2: MESMO disco   -> monta, prova a persistencia do boot anterior
#   boot 3: -cpu max      -> mesmo disco, com SMEP exposto pelo CPU
# Cada boot tambem exige o dialogo Shell <-> Root Manager (Ring 3) e que o segredo nao vaze.
# Cada boot precisa imprimir "TODOS OS TESTES PASSARAM" e nenhum "FALHOU"/"PANIC".
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION="0.25.0"
ISO="build/feros-v${VERSION}.iso"
TIMEOUT="${FER_BOOT_TIMEOUT:-90}"
[[ -s "$ISO" ]] || { echo "ISO não encontrada. Execute primeiro: make iso"; exit 1; }
ISO="$(bash tools/qemu/iso-autotestes.sh)"   # C27.4: a ISO normal sobe sem os autotestes
command -v qemu-system-x86_64 >/dev/null 2>&1 || { echo "ERRO: QEMU não encontrado."; exit 1; }

DISK="build/test-disk.img"
rm -f "$DISK"; truncate -s 16M "$DISK"
FAILS=0

fail() { echo "  FALHA: $*"; FAILS=$((FAILS + 1)); }
expect_not() { # arquivo padrao descricao
  if grep -q -- "$2" "$1"; then fail "$3 (padrao PRESENTE: $2)"; else echo "  ok: $3"; fi
}
expect() { # arquivo padrao descricao
  if grep -q -- "$2" "$1"; then echo "  ok: $3"; else fail "$3 (padrao ausente: $2)"; fi
}

run_boot() { # nome cpu [processadores] [dispositivo extra]
  local name="$1" cpu="$2" smp="${3:-1}" log="build/test-$1.log"
  local extra=()
  [[ -n "${4:-}" ]] && extra=(-device "$4")
  rm -f "$log"
  qemu-system-x86_64 -machine pc -cpu "$cpu" -smp "$smp" -m 256M "${extra[@]}" \
    -drive file="$DISK",format=raw,if=ide,index=0 -cdrom "$ISO" -boot d \
    -display none -serial "file:$log" -no-reboot -no-shutdown >/dev/null 2>&1 &
  local pid=$! waited=0
  while ! grep -q "SELFTEST COMPLETE" "$log" 2>/dev/null; do
    sleep 0.5; waited=$((waited + 1))
    if (( waited > TIMEOUT * 2 )); then break; fi
    kill -0 "$pid" 2>/dev/null || break
  done
  kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  tr -d '\r' < "$log" > "$log.txt"; mv "$log.txt" "$log"
  echo "== $name (cpu=$cpu): $(grep -o 'SELFTEST COMPLETE: [0-9]*/[0-9]*' "$log" || echo 'SEM RESULTADO')"
  expect "$log" "TODOS OS TESTES PASSARAM" "todos os autotestes passaram"
  expect "$log" "Root Manager e Shell (Ring 3) trocam mensagens e terminam com sucesso: OK" "Shell <-> Root Manager em Ring 3 concluiu"
  expect "$log" "\[RootManager\] NAO : /public/../system/shadow_passwords" "Root Manager negou path traversal"
  expect "$log" "\[RootManager\] SIM : /public/readme.txt" "Root Manager liberou /public/readme.txt"
  expect "$log" "Deadlock: 'waiter'" "scheduler detectou deadlock"
  expect "$log" "Limite de 10000 trocas\|grupo de autoteste passou de" "teto de trocas (ou o prazo do grupo, C27.4) encerrou o ping-pong"
  expect "$log" "\[STACK\] pico de uso" "pico de pilha medido"
  expect_not "$log" "SEGREDO-NAO-VAZAR" "conteudo de /system/shadow_passwords nunca apareceu no console"
  if grep -q "FALHOU\|PANIC" "$log"; then fail "log contem FALHOU/PANIC"; grep "FALHOU\|PANIC" "$log" | sed 's/^/    /'; fi
}

run_boot boot1 qemu64
expect build/test-boot1.log "Disco virgem; formatando" "boot 1 formatou o disco virgem"
expect build/test-boot1.log "Boot numero 1" "boot 1 e o primeiro boot"
expect build/test-boot1.log "Processo excedeu" "watchdog matou o loop infinito"

run_boot boot2 qemu64
expect build/test-boot2.log "Volume v[23] montado" "boot 2 montou (nao formatou) o volume"
expect build/test-boot2.log "Boot numero 2" "contador de boots persistiu (2)"
expect build/test-boot2.log "persistiu no disco: OK" "arquivo do boot 1 persistiu"

run_boot boot3 max
expect build/test-boot3.log "Boot numero 3" "contador de boots persistiu (3)"
expect build/test-boot3.log "SMEP=true" "SMEP ativado quando o CPU suporta"
expect build/test-boot3.log "\[SMP\] kernel em 1 processador" "1 processador: o kernel segue como antes"

# C3.129: 4 processadores (como os 4 threads do Surface Go): todos ligam e os autotestes rodam com processos em paralelo
run_boot boot4 max 4 edu
expect build/test-boot4.log "Boot numero 4" "contador de boots persistiu (4)"
expect build/test-boot4.log "\[SMP\] 4 de 4 processador(es) trabalhando" "SMP: os 4 processadores ligaram"
expect build/test-boot4.log "\[SMP\] CPU 3 (APIC id 3) trabalhando" "SMP: o ultimo AP entrou no laco do escalonador"
if grep -q "entrando Ring 3: .*(CPU [123])" build/test-boot4.log; then echo "  ok: SMP: processos rodaram nos APs"; else fail "SMP: nenhum processo rodou fora do BSP"; fi
# C3.130: relogio de 1 ms e interrupcao por mensagem (MSI) de ponta a ponta (dispositivo `edu` do QEMU)
expect build/test-boot4.log "PIT a 1000 Hz" "relogio do kernel a 1000 Hz (1 ms por tick)"
expect build/test-boot4.log "\[MSI\] autoteste (QEMU edu): interrupcao recebida" "MSI: dispositivo -> APIC local -> vetor 0xE0 -> EOI"

echo
if (( FAILS == 0 )); then echo "QEMU: TODOS OS BOOTS OK"; else echo "QEMU: $FAILS FALHA(S)"; exit 1; fi
