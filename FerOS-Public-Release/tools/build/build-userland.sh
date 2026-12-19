#!/usr/bin/env bash
# FerOS — compila o userland Ring 3 (sistema e aplicativos, alvo x86_64-fer-user) e
# empacota cada programa como modulo NXIMG1 do GRUB (build/*.nximg) e pacote .fer (build/apps).
set -euo pipefail
cd "$(dirname "$0")/../.."

source tools/build/toolchain.sh

# C17: identificacao do build e chave publica das atualizacoes, embutidas na interface (Instalador).
# A chave privada fica fora do repositorio (tools/build/feros_update.py); FER_BUILD_ID pode ser fixado de fora.
mkdir -p build
export FER_BUILD_ID="${FER_BUILD_ID:-$(date +%Y%m%d.%H%M)}"
export FER_UPDATE_PUBKEY="$(python3 tools/build/feros_update.py pubkey)"
# C19: sem a chave publica a ISO nao aceitaria nenhuma atualizacao: para aqui em vez de seguir um build inteiro
if [ "${#FER_UPDATE_PUBKEY}" -ne 64 ]; then
  echo "ERRO: nao consegui a chave publica de atualizacao (tools/build/feros_update.py pubkey)" >&2
  exit 1
fi
# C18: servidores de atualizacao gravados na interface: os enderecos deste computador na rede local e o do QEMU
source tools/build/update-urls.sh
echo "$FER_BUILD_ID" > build/build-id.txt
echo "[userland] build $FER_BUILD_ID; chave de atualizacao ${FER_UPDATE_PUBKEY:0:16}...; servidores: $FER_UPDATE_URL"

echo "[userland] compilando fer-gui (alvo x86_64-fer-user, SSE2)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p fer-gui )
echo "[userland] compilando disk-svc (driver de disco em Ring 3)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p disk-svc )
echo "[userland] compilando net-svc (e1000 + TCP/IP + HTTP em Ring 3)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p net-svc )
echo "[userland] compilando media-svc (FerMedia Engine: video pela GPU Intel e por software)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p media-svc )
echo "[userland] compilando web-app (C3.184: navegador em processo proprio)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p web-app )
echo "[userland] compilando photos-app e vids-app (C3.187: Imagens e biblioteca do Videos em processos proprios)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p photos-app -p vids-app )
echo "[userland] compilando acpi-svc (C21: bateria e botoes fora da interface)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p acpi-svc )
echo "[userland] compilando usb-svc (C22: driver USB fora da interface)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p usb-svc )
echo "[userland] compilando audio-svc (C22: som fora da interface)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p audio-svc )
echo "[userland] compilando input-svc (C22: toque e sensor de rotacao fora da interface)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p input-svc )
echo "[userland] compilando wifi-diag (C3.186: diagnosticos do Wi-Fi fora da interface)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p wifi-diag )
echo "[userland] compilando files-app (C3.185: Arquivos em processo proprio)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p files-app )
echo "[userland] compilando fer-demo (aplicativo grafico .fer de demonstracao)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p fer-demo )
echo "[userland] compilando grid8 (C30: jogo de sinuca GRID8 como app .fer nativo)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p grid8 )
echo "[userland] compilando display-svc (servidor de janelas em processo proprio; legado app-server C3.175)..."
( cargo build --profile userland --ignore-rust-version "${BUILD_STD[@]}" \
    -Z json-target-spec --target "$USER_TARGET" -p display-svc )
mkdir -p build
python3 tools/fer-pack/pack-image.py $USER_OUT/fer-gui build/gui.nximg \
  --heap-pages 131072 --stack-pages 64
# C19: 8 paginas de pilha (o eMMC le o EXT_CSD de 512 B na pilha; antes so o ATA)
python3 tools/fer-pack/pack-image.py $USER_OUT/disk-svc build/disk.nximg \
  --heap-pages 1 --stack-pages 8
python3 tools/fer-pack/pack-image.py $USER_OUT/net-svc build/net.nximg \
  --heap-pages 4096 --stack-pages 64
# C3.126: o FerMedia decodifica por software (referencias de VP9/AV1 4K no heap); superficies ficam na memoria compartilhada
python3 tools/fer-pack/pack-image.py $USER_OUT/media-svc build/media.nximg \
  --heap-pages 65536 --stack-pages 64
# C3.184: navegador (paginas, JavaScript, imagens) em processo proprio; 256 MiB de heap como o FerMedia
python3 tools/fer-pack/pack-image.py $USER_OUT/web-app build/web.nximg \
  --heap-pages 65536 --stack-pages 64
# C3.185: Arquivos (listas, copias em blocos de 64 KiB, miniaturas JPEG/PNG de ate 8 MB) em processo proprio; C3.188: 64 MiB
python3 tools/fer-pack/pack-image.py $USER_OUT/files-app build/files.nximg \
  --heap-pages 16384 --stack-pages 64
# C3.187/C3.188: Imagens (fotos de ate 96 MB, decodificadas no tamanho da tela): 256 MiB. Videos (cabecalhos e capas, arquivos
# lidos aos pedacos com lseek, sem teto): 192 MiB. O heap e reservado inteiro quando o processo nasce: nao exagerar.
python3 tools/fer-pack/pack-image.py $USER_OUT/photos-app build/photos.nximg \
  --heap-pages 65536 --stack-pages 64
python3 tools/fer-pack/pack-image.py $USER_OUT/vids-app build/vids.nximg \
  --heap-pages 49152 --stack-pages 64
# C3.186: diagnosticos do Wi-Fi (le PCI/ACPI/VT-d, testes de arena DMA); 16 MiB
# C21: acpi-svc (motor AML: as tabelas do Surface têm ~200 KiB e o interpretador guarda o namespace inteiro)
python3 tools/fer-pack/pack-image.py $USER_OUT/acpi-svc build/acpi.nximg \
  --heap-pages 4096 --stack-pages 64
# C22: usb-svc (C22: driver USB fora da interface)
python3 tools/fer-pack/pack-image.py $USER_OUT/usb-svc build/usb.nximg \
  --heap-pages 8192 --stack-pages 64
# C22: audio-svc (C22: som fora da interface)
python3 tools/fer-pack/pack-image.py $USER_OUT/audio-svc build/audio.nximg \
  --heap-pages 8192 --stack-pages 64
# C22: input-svc (C22: toque e sensor de rotacao fora da interface)
python3 tools/fer-pack/pack-image.py $USER_OUT/input-svc build/input.nximg \
  --heap-pages 2048 --stack-pages 64
# C22.8: display-svc (compositor) como modulo de boot: a interface o inicia e ele fica dono da tela
python3 tools/fer-pack/pack-image.py $USER_OUT/display-svc build/display.nximg \
  --heap-pages 2048 --stack-pages 16
python3 tools/fer-pack/pack-image.py $USER_OUT/wifi-diag build/wifidiag.nximg \
  --heap-pages 4096 --stack-pages 64
# C30: GRID8 (sinuca): quadro de ate 2048x2048, fundo e mesa pre-desenhados no tamanho da tela, sons sintetizados: 96 MiB
python3 tools/fer-pack/pack-image.py $USER_OUT/grid8 build/grid8.nximg \
  --heap-pages 24576 --stack-pages 64

# C3.157: gera pacotes .fer instalaveis com a assinatura publica FERAPP1.
mkdir -p build/apps
python3 tools/fer-pack/pack-image.py $USER_OUT/fer-gui build/apps/fer-gui.fer --fer --heap-pages 131072 --stack-pages 64
python3 tools/fer-pack/pack-image.py $USER_OUT/disk-svc build/apps/disk-svc.fer --fer --heap-pages 1 --stack-pages 4
python3 tools/fer-pack/pack-image.py $USER_OUT/net-svc build/apps/net-svc.fer --fer --heap-pages 4096 --stack-pages 64
python3 tools/fer-pack/pack-image.py $USER_OUT/media-svc build/apps/media-svc.fer --fer --heap-pages 65536 --stack-pages 64
python3 tools/fer-pack/pack-image.py $USER_OUT/fer-demo build/apps/fer-demo.fer --fer --heap-pages 512 --stack-pages 16
python3 tools/fer-pack/pack-image.py $USER_OUT/web-app build/apps/web-app.fer --fer --heap-pages 65536 --stack-pages 64
python3 tools/fer-pack/pack-image.py $USER_OUT/files-app build/apps/files-app.fer --fer --heap-pages 16384 --stack-pages 64
python3 tools/fer-pack/pack-image.py $USER_OUT/grid8 build/apps/grid8.fer --fer --heap-pages 24576 --stack-pages 64
cat > build/apps/grid8.fer.manifest <<'MANIFEST'
name=GRID8
icon=GRID8
version=1.0-C30
MANIFEST
cat > build/apps/fer-demo.fer.manifest <<'MANIFEST'
name=FerOS App Demo
icon=Demo
version=0.25.0-C14
MANIFEST
# C3.175: App Server (abra-o antes dos aplicativos: com ele no ar, o fer-demo abre a janela nele)
python3 tools/fer-pack/pack-image.py $USER_OUT/display-svc build/apps/display-svc.fer --fer --heap-pages 2048 --stack-pages 16
cat > build/apps/display-svc.fer.manifest <<'MANIFEST'
name=Display Service
icon=Janelas
version=0.25.0-C14
MANIFEST
