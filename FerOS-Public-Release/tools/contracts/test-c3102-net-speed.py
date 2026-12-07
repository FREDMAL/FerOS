#!/usr/bin/env python3
"""C3.102: contratos da correção de velocidade do navegador (sem QEMU).

1. A janela TCP não pode voltar a ser 1 segmento: o smoltcp limita a janela anunciada a `max_burst_size` segmentos.
2. Cache de DNS: página, imagens e redirecionamentos do mesmo site não perguntam de novo ao DNS.
3. (C3.104) A página vem INTEIRA: sem o corte de 96 KiB, passando pelo enxugador (`netcore::slim`) que tira script/svg.
"""
import os, re, sys
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
src = open(os.path.join(ROOT, "system/services/net-svc/src/main.rs"), encoding="utf-8").read()
netc = open(os.path.join(ROOT, "system/runtime/netcore/src/lib.rs"), encoding="utf-8").read()
gui = open(os.path.join(ROOT, "apps/shell/src/main.rs"), encoding="utf-8").read()
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg)
    if not ok: fails.append(msg)

check("max_burst_size = Some(1)" not in src, "a janela TCP não é mais limitada a um segmento")
b = {k: int(v) for k, v in re.findall(r"const (E1000_BURST|WIFI_BURST): usize = (\d+);", src)}
check(b.get("WIFI_BURST", 0) >= 20 and b.get("WIFI_BURST", 999) * 1460 <= 128 * 2048, "rajada do Wi-Fi cabe nos 128 buffers do HTT")
check(b.get("E1000_BURST", 0) >= 10 and b.get("E1000_BURST", 999) < 32, "rajada da e1000 cabe nos 32 descritores")
check(re.search(r"const TCP_RX: usize = (\d+) \* 1024", src) is not None and "SocketBuffer::new(vec![0u8; TCP_RX])" in src, "buffer de recepção TCP de 64 KiB")
check("dns_cache" in src and "DNS_TTL_MS" in src and "self.dns_cache.clear()" in src, "cache de DNS (limpo quando o enlace muda)")
check("MAX_PAGE_BODY" not in src + netc + gui and "netcore::slim::Slim::new" in src and "MAX_PAGE_READ: usize = netcore::MAX_BODY" in gui,
      "página sem corte de 96 KiB, enxugada em fluxo pelo net-svc")
print("FALHAS:" if fails else "C3.102 rede: tudo ok", *fails, sep="\n  ")
sys.exit(1 if fails else 0)
