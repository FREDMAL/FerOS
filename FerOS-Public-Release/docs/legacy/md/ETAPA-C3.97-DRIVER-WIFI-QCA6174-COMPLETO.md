# Fer 0.24.2 — Etapa C3.97: driver Wi-Fi QCA6174 completo e opção de conexão

Base: C3.96. Esta etapa escreve o driver inteiro do Qualcomm QCA6174 (Surface Go 1), do reset do chip até um quadro IP
chegando na pilha TCP/IP, e liga a opção "Wi-Fi" de Ajustes e do painel rápido a ele.

## Estado honesto

- **Tudo foi testado no computador, NADA foi testado no Surface Go.** As etapas 3b-1 a 3b-4 (C3.38–C3.44) mostraram que a ROM do
  chip ainda não sinalizou `FW_IND_INITIALIZED` no aparelho. A subida nova (`boot.rs`) faz o que o Linux faz e as etapas antigas
  não faziam (bus-master e ASPM antes do reset, warm reset completo, reescrita do `PCIE_INTR_ENABLE` durante a espera), mas
  só o aparelho dirá se basta. Se a ROM não responder, o Wi-Fi mostra "Não ligou" com o motivo e o chip volta ao reset.
- **Sem IOMMU.** Ligar o Wi-Fi liga o bus-master do QCA6174: o chip enxerga toda a RAM. O firmware só recebe endereços da arena
  de DMA do `net-svc`, e o bus-master é desligado ao desligar o Wi-Fi ou se a subida falhar. O rádio só liga quando o usuário
  toca na chave "Wi-Fi" (nada sobe sozinho no boot).
- Redes suportadas: **abertas e WPA2-Pessoal (PSK, par CCMP)**, inclusive WPA2/WPA3 em modo de transição e grupo TKIP
  (rede mista). **Não** suportadas: WEP, WPA1 só-TKIP, WPA3 só-SAE, WPA2-Empresarial (802.1X), redes ocultas.
- Sem regdomain explícito (`WMI_PDEV_SET_REGDOMAIN`): o firmware usa o da EEPROM; potência anunciada de 20 dBm por canal.
- Só 2,4 GHz canais 1–13 e 5 GHz 36–165 (52–144 somente passivos, DFS). HT20 (802.11n, até MCS 15) se o AP tem HT **e** WMM;
  sem HT40/VHT.

## O que foi feito

### `athcore` (lógica pura, testada no host)
| Módulo | O quê | Origem (Linux 6.12) |
|---|---|---|
| `boot.rs`, `fwload.rs`, `htc.rs`, `wmi_ids.rs` | subida do chip (cold + warm reset), carga do firmware/placa/OTP, HTC com créditos e IDs do WMI-TLV; no build e testados (os IDs usados conferidos contra o cabeçalho do kernel) | `pci.c`, `core.c`, `htc.c`, `wmi-tlv.h` |
| `bmi.rs` | transporte BMI pelos CE0/CE1 (troca, leitura/escrita de memória, execução, fluxo LZ, `BMI_DONE`) | `bmi.c`, `ath10k_pci_hif_exchange_bmi_msg` |
| `hw.rs` | override do QCA6174 (CE5 do host desligado, HTT do alvo pelo CE1) — antes divergia do teste do `boot.rs` | `ath10k_pci_override_ce_config` |
| `wmi.rs` | WMI-TLV: INIT (com memória do host), lista de canais, varredura, vdev/peer, PEER_ASSOC, chaves, ECHO; eventos | `wmi-tlv.c`, `wmi.c` |
| `htt.rs` | HTT: VERSION, RX_RING_CFG, TX_FRM (dados e gerenciamento), RX_IND / RX_IN_ORD, TX_COMPL, PEER_MAP; anel de recepção | `htt*.c`, `rx_desc.h` |
| `ieee80211.rs` | beacons/probe responses, segurança da rede, autenticação aberta, associação, deauth, Ethernet ⇄ native wifi | mac80211 |
| `crypto.rs` | SHA-1, HMAC-SHA1, PBKDF2 (senha→PMK), PRF do 802.11i, AES-128, AES Key Unwrap | — |
| `wpa.rs` | suplicante: 4-way handshake e renovação da chave de grupo | wpa_supplicant |
| `driver.rs` | o driver inteiro: subida, varredura, conexão, chaves, dados, desconexão, por sondagem e sem bloquear depois de ligar | `core.c`, `mac.c` |
| `sim.rs` (testes) | simulador de chip + firmware + ponto de acesso que roda os copy engines lendo a arena de verdade | — |

### Conferência contra fontes independentes
- **WMI**: `tools/wmi-golden/golden.c` monta cada comando com as **structs reais do kernel** e gera `golden_wmi.rs`; os
  codificadores Rust têm de bater byte a byte (isso pegou um erro real: `WMI_TLV_FLAG_MGMT_BUNDLE_TX_COMPL` é o bit 9, não o 6).
- **Descritor RX do HTT**: offsets medidos compilando `rx_desc.h` (300 bytes; quadro no offset 300).
- **WPA2**: `tools/wpa-vectors.py` é um autenticador independente (hashlib/hmac + AES do pacote `cryptography`); as mensagens
  2 e 4 do Rust são idênticas às esperadas por ele. Primitivas com vetores oficiais (FIPS 180/197, RFC 2202/3394, 802.11i anexo H).
- **Fim a fim**: o simulador sobe o firmware pelo BMI (680 KB + OTP), passa por HTC/WMI/HTT, varre, conecta em WPA2 (o "AP"
  valida a mensagem 4), instala PTK/GTK, envia um ARP, recebe 200 quadros (mais que o anel) e trata o deauth do AP.

### `net-svc`
- `wifi.rs`: `Hw` sobre a BAR0 + arena de DMA (4 MiB, abaixo de 4 GiB), RDRAND para o SNonce; liga/desliga o chip
  (ASPM off, bus-master on/off).
- A pilha smoltcp agora fala com `Net::E1000` (QEMU) **ou** `Net::Wifi`; o DHCP recomeça a cada conexão/queda.
- Protocolo IPC novo (`netcore::proto::wifi`): ligar, desligar, procurar, conectar (SSID + senha), desconectar, estado,
  redes e mensagens.

### GUI
- Ajustes → Rede e Internet: chave Wi-Fi real; "Procurar redes"; lista com sinal, segurança e canal; janela de senha com
  **teclado na tela** (e teclado físico); cartão da rede conectada com IP e "toque para desconectar". Os cartões de
  diagnóstico C3.x só aparecem com o Wi-Fi desligado (eles mexem nos mesmos registradores do driver).
- Painel rápido: o bloco Wi-Fi liga/desliga e mostra a rede.
- Nada mostra "Conectado" sem o `net-svc` dizer.

## Validação
```
cd userland
cargo test --release --target x86_64-unknown-linux-gnu -p athcore      # 78 testes (inclui os de ponta a ponta)
cargo test --release --target x86_64-unknown-linux-gnu -p netcore      # protocolo Wi-Fi
cargo test --release --target x86_64-unknown-linux-gnu -p fer-core # interface (2 falhas antigas, ver abaixo)
python3 scripts/test-c397-wifi-driver.py
```
Compilação bare-metal de `net-svc` e `fer-gui` para `x86_64-fer-user.json` conferida neste ambiente.
Duas falhas do `fer-core` já existiam antes desta etapa e não têm relação com o Wi-Fi
(`music::background_music_survives_minimize...` e `win::window_management_api...`); os testes do `fer-core` nem
compilavam (`vec!` sem import e `layout` com 3 argumentos) e foram consertados para poder testar a interface.

## Como testar no Surface Go
1. `make iso`, boot, Ajustes → Rede e Internet → tocar na chave **Wi-Fi**.
2. A tela fica alguns segundos em "Ligando" (firmware pelo BMI). O log do `net-svc` (serial/console) mostra cada passo
   `[wifi] ...`: reset, ROM, BMI, HTC READY, SERVICE_READY, READY (MAC), HTT.
3. Se ligar, a lista de redes aparece; tocar numa rede WPA2 abre a senha.
4. Se falhar, a mensagem diz em que passo (ex.: "subida do chip: TargetTimeout(0)" = a ROM continua sem responder).
   Traga o log `[wifi]` — é o que define a próxima etapa.

## C3.97.1 — primeiro teste no Surface Go
O chip subiu, o firmware carregou e a varredura achou as redes reais; a conexão WPA2 caiu no handshake (motivo 15) porque o
`RX_IND` do HTT era lido com o layout errado (ppdu de 28 em vez de 36 bytes) e nenhum quadro de dados chegava. Corrigido;
detalhes em `CHANGELOG-C3.97.1.md`. Log da conexão em `/downloads/wifi-conexao.txt`.

## C3.97.2 — segundo teste no Surface Go
Dados chegam (RX_IN_ORD), a 2/4 foi confirmada e o AP mandou a 3/4: a senha está certa. A 4/4 nunca foi confirmada pelo
firmware porque o driver segurava a PTK esperando essa confirmação. Agora as chaves entram logo após a 4/4, como no Linux.
Ver `CHANGELOG-C3.97.2.md`.
