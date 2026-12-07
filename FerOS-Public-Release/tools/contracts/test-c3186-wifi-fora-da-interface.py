#!/usr/bin/env python3
"""C3.186 — contratos estaticos: o codigo que le e escreve no chip Wi-Fi saiu da interface (processo wifi-diag); a
interface nunca espera o net-svc (fila de saida); o net-svc le a fila enquanto espera o chip; o kernel desliga o INTx do
QCA6174. Nao substituem o aparelho."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
gui, gtoml, ipc = rd("apps/shell/src/main.rs"), rd("apps/shell/Cargo.toml"), rd("apps/shell/src/ipc.rs")
dmain, web = rd("system/drivers/network/wifi-diag/src/main.rs"), rd("apps/browser/src/main.rs")
nmain, nwifi = rd("system/services/net-svc/src/main.rs"), rd("system/services/net-svc/src/wifi.rs")
kern, kmain, pci, grub = rd("kernel/src/runtime/mod.rs"), rd("kernel/src/init/mod.rs"), rd("kernel/src/platform/pci.rs"), rd("boot/x86_64/grub/grub.cfg")
build, iso, ws, mkf = rd("tools/build/build-userland.sh"), rd("tools/build/build-iso.sh"), rd("Cargo.toml"), rd("Makefile")
checks = {
    "interface sem o codigo do chip Wi-Fi (ath.rs/wifi.rs e athcore/wificore fora)": not (R / "apps/shell/src/ath.rs").exists() and not (R / "apps/shell/src/wifi.rs").exists() and "mod ath;" not in gui and "athcore" not in gtoml and "wificore" not in gtoml and "ath::" not in gui,
    "o codigo do chip esta no processo wifi-diag": (R / "system/drivers/network/wifi-diag/src/ath.rs").exists() and "mod ath;" in dmain and "fn run(id: u8)" in dmain and '"system/drivers/network/wifi-diag"' in ws,
    "diagnosticos viram pedido ao wifi-diag, so com o Wi-Fi desligado": "wifi_diag.want(i as u8 + 1);" in gui and "if shell.wifi_info().on() {" in gui and "wifi_diag.want(WIFI_DIAG_PROBE);" in gui,
    "wifi-diag: so arquivos, IPC, PCI e DMA; encerrado se passar de 2 min": "const WIFIDIAG_CAPS: u32 = 1 | 2 | 128 | 256;" in gui and "WIFIDIAG_TIMEOUT_MS: u64 = 120_000" in gui and "0xA190" in ipc,
    "interface nunca espera o net-svc (fila de saida; fila cheia nao desliga a rede)": "outbox: alloc::collections::VecDeque<(u16, Vec<u8>)>" in gui and "if r == -11 {" in gui and "tries > 50" not in gui,
    "navegador separado tambem nao desliga a rede por fila cheia": "outbox: VecDeque<(u16, Vec<u8>)>" in web and "if r == -11 { return; }" in web,
    "net-svc le a fila enquanto espera o chip": "crate::stash_incoming(); sys::sleep_ms(ms as u64);" in nwifi and "let n = next_msg(&mut buf);" in nmain,
    "kernel: INTx desligado no QCA6174 ao ligar o bus-master": "c3186_qca6174_busmaster_also_disables_intx_and_keeps_status_bits" in pci and "(v, d) == (0x168C, 0x003E)" in pci,
    "kernel: programa 21 do modulo wifidiag": "pub const PROG_WIFIDIAG: u32 = 21;" in kern and '"wifidiag", MAX_MODULE' in kmain and grub.count("module2 /boot/wifidiag.nximg wifidiag") >= 6,
    "build e ISO levam o wifi-diag": "-p wifi-diag" in build and "build/wifidiag.nximg" in build and "build/wifidiag.nximg" in iso,
    "Makefile roda este contrato": "test-c3186-wifi-fora-da-interface.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
