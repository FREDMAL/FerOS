#!/usr/bin/env bash
# C18: enderecos em que o FerOS procura atualizacoes, gravados no build (FER_UPDATE_URL): os IPv4 deste computador nas
# redes locais (sem docker/libvirt/loopback) e, no fim, o do QEMU (10.0.2.2). O aparelho tenta um por um.
# Uso: source tools/build/update-urls.sh  -> exporta FER_UPDATE_URL (se ainda nao estiver definida)
_fer_port="${FER_UPDATE_PORT:-8090}"
if [[ -z "${FER_UPDATE_URL:-}" ]]; then
  _fer_urls=""
  if command -v ip >/dev/null 2>&1; then
    while read -r _ifname _addr; do
      case "$_ifname" in lo|docker*|br-*|virbr*|veth*|tun*|tap*) continue ;; esac
      _fer_urls+="http://${_addr%%/*}:${_fer_port}/feros/stable/ "
    done < <(ip -4 -o addr show scope global 2>/dev/null | awk '{print $2, $4}')
  else
    for _addr in $(hostname -I 2>/dev/null); do [[ "$_addr" == *.* ]] && _fer_urls+="http://${_addr}:${_fer_port}/feros/stable/ "; done
  fi
  export FER_UPDATE_URL="${_fer_urls}http://10.0.2.2:${_fer_port}/feros/stable/"
fi
