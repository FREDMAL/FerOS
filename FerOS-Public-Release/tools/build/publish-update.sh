#!/usr/bin/env bash
# C18: `make atualizacao` — compila uma versao nova, assina, monta o repositorio e serve pela rede local.
#
# O FerOS instalado (no QEMU ou num aparelho na mesma rede) procura sozinho de tempos em tempos, baixa em segundo plano
# so os pedacos que mudaram, confere cada um (SHA-256) e a assinatura Ed25519 do manifesto com a chave publica que ele
# ja tem, e avisa "Atualizacao pronta para instalar". Nada e instalado sem a pessoa mandar.
#
#   make atualizacao                  # compila, assina, publica e fica servindo (Ctrl+C para parar)
#   FER_SERVIR=0 make atualizacao     # so compila e publica (sirva depois com make serve-update)
#   FER_UPDATE_PASS=...               # senha da chave (senao pergunta no terminal)
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO="${FER_UPDATE_REPO:-build/update/feros/stable}"
KEY="${FER_UPDATE_KEY:-$HOME/.config/feros/update-ed25519.key}"

source tools/build/update-urls.sh
echo "== servidores gravados nesta versao (o aparelho tenta em ordem):"
for u in $FER_UPDATE_URL; do echo "   $u"; done

# chave: se estiver protegida, pergunta a senha UMA vez (e confere antes do build demorado)
if [[ -f "$KEY" ]] && grep -q "BEGIN ENCRYPTED" "$KEY"; then
  if [[ -z "${FER_UPDATE_PASS:-}" ]]; then read -rsp "Senha da chave de assinatura do FerOS: " FER_UPDATE_PASS; echo; fi
  export FER_UPDATE_PASS
  python3 tools/build/feros_update.py abrir
else
  echo "AVISO: a chave de assinatura ($KEY) nao esta protegida por senha: quem copiar esse arquivo publica atualizacoes"
  echo "       que os seus aparelhos aceitam. Proteja com: make proteger-chave"
fi

# numero da versao: data e hora (AAAAMMDD.HHMM), sempre maior que o da ultima publicada
last="$(grep -m1 '^build ' "$REPO/manifest.txt" 2>/dev/null | cut -d' ' -f2 || true)"
id="${FER_BUILD_ID:-$(date +%Y%m%d.%H%M)}"
if [[ -n "$last" && ! "$id" > "$last" ]]; then
  id="$(python3 -c 'import datetime,sys; t=datetime.datetime.strptime(sys.argv[1],"%Y%m%d.%H%M")+datetime.timedelta(minutes=1); print(t.strftime("%Y%m%d.%H%M"))' "$last")"
fi
export FER_BUILD_ID="$id"
echo "== versao $FER_BUILD_ID (ultima publicada: ${last:-nenhuma})"

make iso
python3 tools/build/feros_update.py conferir --manifest build/manifest.txt
FER_UPDATE_REPO="$REPO" bash tools/build/build-update.sh
python3 tools/build/feros_update.py conferir --manifest "$REPO/manifest.txt"

echo
echo "Publicado: FerOS $FER_BUILD_ID em $REPO"
echo "No aparelho: procura sozinho (90 s depois do boot e a cada 6 h) ou Configuracoes -> Sobre o Fer ->"
echo "Atualizacao do sistema -> Procurar atualizacoes. Ele baixa em segundo plano e so instala quando voce mandar."
if [[ "${FER_SERVIR:-1}" != "0" ]]; then
  echo "Servindo na porta ${FER_UPDATE_PORT:-8090} (Ctrl+C para parar)..."
  PORT="${FER_UPDATE_PORT:-8090}" exec bash tools/update/serve.sh
fi
