#!/usr/bin/env python3
"""C3.97 — contratos estaticos do driver Wi-Fi QCA6174 e da opcao de conexao.

Nao substitui `cargo test -p athcore` (que roda o simulador de ponta a ponta) nem o teste no Surface Go: confere que as
pecas estao ligadas e que as regras de seguranca do projeto continuam valendo.
"""
import pathlib, re, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
U = ROOT 
checks = []
def check(name, ok): checks.append((name, bool(ok)))
def read(p): return (U / p).read_text(encoding="utf-8")

lib = read("system/drivers/network/athcore/src/lib.rs")
for m in ["boot", "fwload", "htc", "wmi_ids", "wmi", "htt", "ieee80211", "crypto", "wpa", "driver"]:
    check(f"athcore compila o modulo {m}", re.search(rf"^pub mod {m};", lib, re.M))
check("simulador e vetores so em teste", "#[cfg(test)]\nmod sim;" in lib and "#[cfg(test)]\nmod golden_wmi;" in lib)

hw = read("system/drivers/network/athcore/src/hw.rs")
check("override do CE5 do QCA6174 (host sem CE5)", "(0, 0, 0),        // CE5" in hw)
check("HTT do alvo pelo CE1 (entrada 15)", "(SVC_HTT_DATA_MSG as u32, PIPEDIR_IN, 1)" in hw)

g = read("system/drivers/network/athcore/src/golden_wmi.rs")
check("vetores WMI gerados com as structs do kernel", g.startswith("// GERADO por tools/golden-tests/wmi/golden.c") and "INIT_ONE_CHUNK" in g)
v = read("system/drivers/network/athcore/src/wpa_vectors.rs")
check("vetores WPA2 do autenticador Python", v.startswith("// GERADO por tools/vectors/wpa-vectors.py") and "PY_MSG3" in v)
check("gerador WMI e autenticador no repositorio", (ROOT / "tools/golden-tests/wmi/golden.c").exists() and (ROOT / "tools/vectors/wpa-vectors.py").exists())

drv = read("system/drivers/network/athcore/src/driver.rs")
check("arena precisa ficar abaixo de 4 GiB", "0x1_0000_0000" in drv)
check("subida com erro desliga o chip", "self.stop();" in drv.split("pub fn start(&mut self)")[1].split("fn start_inner")[0])
# C3.105: sem cifra enquanto nao ha PTK (handshake inicial: a 4/4 sai antes da chave entrar); com PTK (renovacao), cifrado
check("4/4 sai sem cifra e as chaves entram logo depois (ordem do wpa_supplicant)", "let no_enc = !c.ptk_installed;" in drv and "after_tx" not in drv)
check("perda de beacons/kickout pergunta ao AP antes de desconectar (C3.105)", "fn check_ap" in drv and "PROBE_TRIES" in drv and 'self.check_ap("sinal perdido' in drv)
check("reconexao automatica no net-svc (C3.105)", "Reconnect::new" in read("system/services/net-svc/src/wifi.rs") and "ctl.tick(d)" in read("system/services/net-svc/src/main.rs"))
check("3/4 repetida nao reinstala chaves", "if self.done { return alloc::vec![Action::Send(reply)]; }" in read("system/drivers/network/athcore/src/wpa.rs"))
check("RX_IND com o layout real do htt.h (prefixo em 44)", "pub const RX_IND_PREFIX: usize = 44;" in read("system/drivers/network/athcore/src/htt.rs"))
check("peer so e autorizado depois das chaves", "WMI_TLV_PEER_AUTHORIZE" in drv.split("fn authorized")[1])
check("anel RX cheio antes do RX_RING_CFG (como o ath10k)", drv.index("self.refill_rx();\n        let fw_idx") > 0)

ns = read("system/services/net-svc/src/main.rs")
w = read("system/services/net-svc/src/wifi.rs")
enable_arm = ns.split("pw::OP_ENABLE if")[1].split("pw::OP_DISABLE")[0]
check("o chip so sobe por pedido explicito (OP_ENABLE)", "chip.start()" in enable_arm and ns.count("chip.start()") == 1)
check("bus-master desligado se a subida falha", w.count("sys::pci_busmaster(self.bdf, false)") >= 3)
check("desligar o Wi-Fi poe o chip em reset e tira o bus-master", "d.stop();\n        sys::pci_busmaster(self.bdf, false);" in w)
check("SNonce do WPA2 vem do RDRAND", "crate::rng::fill(out)" in w)
check("pilha fala com e1000 ou Wi-Fi", "enum Net { E1000(Nic), Wifi(" in ns)
check("DHCP recomeca quando o enlace muda", "fn link_changed" in ns and ".reset();" in ns)
check("net-svc depende do athcore", 'athcore = { path = "../../drivers/network/athcore" }' in read("system/services/net-svc/Cargo.toml"))

st = read("sdk/fer-core/src/shell/settings.rs")
wf = read("sdk/fer-core/src/shell/wifi.rs")
check("chave Wi-Fi mostra o estado vindo do servico", 'card("Wi-Fi", &wf.label(), Some(wf.on())' in st)
check("diagnosticos C3.x fora da pagina Rede e internet (C3.105: so o Wi-Fi)", "v.extend(page0_diagnostics(st))" not in st and "fn page0_diagnostics" in st)
check("janela de senha com teclado na tela", "fn prompt_geo" in wf and "K::Ok" in wf)
check("WEP/WPA3/Empresarial so explicam, nao conectam", "segurança não suportada" in wf)
qs = read("sdk/fer-core/src/shell/qs.rs")
check("painel rapido liga/desliga pelo servico", "0 => self.wifi_toggle()," in qs)
gui = read("apps/shell/src/main.rs")
check("GUI repassa os pedidos ao net-svc", "shell.take_wifi_request()" in gui and "pw::pass_cmd" in gui)
nc = read("system/runtime/netcore/src/lib.rs")
check("protocolo IPC do Wi-Fi cabe em 64 bytes", "pub const MAX_PASS: usize = 62;" in nc)

ok = sum(1 for _, r in checks if r)
for n, r in checks: print(("OK   " if r else "FALHA") + " " + n)
print(f"RESULT: {ok}/{len(checks)} checks passed")
sys.exit(0 if ok == len(checks) else 1)
