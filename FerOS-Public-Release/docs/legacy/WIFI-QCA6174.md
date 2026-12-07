# Wi-Fi do Surface Go 1: Qualcomm Atheros QCA6174 (168C:003E) — plano por etapas

Confirmado no aparelho real (diagnóstico PCI): `01:00.0 168c:003e classe 0280`. Substitui o plano do Marvell (`WIFI-ETAPAS.md`, que não serve a este aparelho).

Arquivos (linux-firmware do Fedora do usuário, em `userland/athcore/firmware/`; todos conferidos por SHA-256):
- `firmware-6.bin`: WLAN.RM.4.4.1-00309, `04d3bad5efa3f9fbe3ba53fd3e25fa9b0585ed227eea8111303b4e08861f979d`.
- `board-2.bin`: 90 placas, `66e83dde1c9af535df1fcd17c72971a96a263357300e921b358d35a353227d60`.
  **Tem a placa do SEU cartão: `bus=pci,vendor=168c,device=003e,subsystem-vendor=168c,subsystem-device=3370`** (subsistema lido no aparelho).
- `board.bin`: calibração genérica de reserva (8124 bytes), `1a8d225818b46986fc4f615594fbe448fa820618590d6902c8f844bb37cda667`.
O `board-2.bin` mais antigo (45 placas) NÃO tinha o seu subsistema; foi substituído.
Medido no aparelho: PCI 01:00.0, revisão 0x32, estado D0, enlace 2,5 GT/s x1, BAR0 em b1400000 (64 bits), memória habilitada, bus-master desligado.

Etapas (só marcadas como feitas depois de testadas; nada foi testado no Surface ainda):
1. FEITA no código, aguardando teste no aparelho — ler a configuração PCI e conferir os arquivos (`athcore`, `wifi-diagnostico.txt`). Sem escrita, sem mapear a BAR0.
2. FEITA no código, NÃO testada no aparelho (opt-in: crie `/downloads/wifi-etapa2.cfg` (ou toque no cartão em Ajustes → Rede e Internet)) — mapear a BAR0, acordar o SoC (única escrita: `PCIE_SOC_WAKE`=1, depois =0) e ler o ID do chip.
   Endereços conferidos no código-fonte do ath10k (hw.h/hw.c, `qca6174_regs`/`qca6174_values`): base local 0x80000, RTC_STATE +0 (ligado=3, máscara 7), SOC_WAKE +4, espera até 30 ms, ID do chip em 0x800+0xF0, indicador do firmware em 0x3A028 (só leitura).
   Resultado em `/downloads/wifi-etapa2-diagnostico.txt`, regravado antes e depois da escrita.
3. A FAZER — interface host-chip: BMI e "copy engines" (anéis), carregar firmware e board.
4. A FAZER — WMI/HTT: varrer redes.
5. A FAZER — associar, WPA2 (a criptografia pode ser do host ou do firmware) e pilha IP.

Os offsets de registradores do ath10k NÃO estão no projeto: serão escritos só depois de confirmados contra o chip, passo a passo.

## Etapa 2 confirmada no Surface Go + etapa 3a
- Etapa 2 no aparelho: BAR0 mapeada, RTC_STATE 0x71 (dormindo) → acordou em ~1 ms, ID do chip 0x00340aff, indicador do firmware 0 (nada carregado). Única escrita: PCIE_SOC_WAKE.
- Etapa 3a (só leitura, mesmo botão): despeja os registradores dos copy engines CE0..CE7 (base 0x34400, passo 0x400 — NÃO 0x57400, que é do QCA988x). Antes de enviar firmware (3b: anéis CE0/CE1 + BMI com DMA) preciso ver esses valores no aparelho.

## Etapa 3a confirmada no aparelho + etapa 3b-1
- 3a no Surface Go: CE0..CE7 todos zerados e CTRL1=0x80 (= valor de reset documentado no ath10k) → endereços certos, chip em estado limpo, FW_INDICATOR=0.
- Descoberta: o Linux faz **cold reset + espera "target initialised" + warm reset** em todo probe do QCA6174 (log de boot do ath10k). O FW_INDICATOR=0 indica que a ROM do chip ainda não foi iniciada por ninguém; sem isso o BMI não responde.
- 3b-1 (mesmo cartão de Ajustes, depois da etapa 2 dar Ok): reset a frio (SOC_GLOBAL_RESET 0x80008 bit 0; espera RTC_STATE&0x2000), espera FW_INDICATOR&2 até 3 s. Sem DMA, sem firmware. O log é salvo antes do reset. NÃO faz o warm reset (mexe em muitos registradores; só depois de ver o resultado).
- Próximo: 3b-2 (anéis CE0/CE1 + BMI GET_TARGET_INFO com DMA/bus-master). Detalhes já conferidos: descritor CE = {addr u32, nbytes u16, flags u16}; CE0 src 16 entradas/256 B, CE1 dest; ordem de escrita SR_BA, SR_SIZE, DMAX(CTRL1 bits 15:0), DR_BA, DR_SIZE; BMI cmd GET_TARGET_INFO=8, resposta {byte_count, version, type}.

## Resultado da 3b-1 no aparelho e 3b-2
- 3b-1 no Surface Go: reset a frio confirmado e liberado (RTC_STATE 0x2000 subiu e desceu), o tablet não travou, mas FW_INDICATOR continuou 0 por 3 s (RTC_STATE final 0x73). Só o cold reset não iniciou a ROM.
- O Linux faz cold → espera → **warm reset** ("QCA6174 requires cold + warm reset to work"). O warm reset inclui: FW_INDICATOR=0 e SOC_RESET_CONTROL (BAR 0x800) |= 0x40 (CPU warm reset), init dos pipes, esperar. 3b-2 faz só a parte que reinicia a CPU (sem anéis/DMA) e espera de novo.
- Limite descoberto: o ramfs de /downloads limita cada arquivo a 2 KiB (RAMFS_FILE_MAX), o que cortou o log. O log da 3b agora vai para `/downloads/wifi-etapa3-diagnostico.txt` (a etapa 2/3a continua em `wifi-etapa2-diagnostico.txt`).

## Resultado da 3b-2 e 3b-3 (reset com tempos do Linux)
- 3b-2 no aparelho: CPU warm reset feito, SOC_RESET_CONTROL (BAR 0x800) lia 0x33000800 antes e depois (o bit 6 não ficou, provavelmente auto-limpa), FW_INDICATOR continuou 0 por 3 s. A ROM ainda não sinalizou "inicializado".
- Diferença concreta com o Linux atual: ele segura o reset a frio por 20 ms e espera mais 20 ms depois de soltar; eu soltava em ~1 ms. 3b-3 usa 20+20 ms e despeja duas janelas de registradores (RTC_SOC 0x800.., SOC_CORE 0x3a020..) para comparação.

## Resultado da 3b-3 e 3b-4 (só observar)
- 3b-3 no aparelho (reset 20+20 ms como o Linux): reset confirmado e solto, mas FW_INDICATOR continuou 0 por 3 s. Antes do reset ele apareceu como 0xdeadbeef (mudou sozinho entre rodadas). Janelas lidas: 0x800: 33000800 1 1 0 deadc0de×4; 0x3a020: 0 0 0 3 0 1 0 0. Endereço do FW_INDICATOR (0x3a028) reconfirmado em patch do ath10k; chip_id 0x00340aff = qca6174 hw3.2 (mesmo ID visto em logs do Linux).
- Não achei na web o significado de 0xdeadbeef nesse registrador. 3b-4: sem nenhum reset, observa FW_INDICATOR/RTC_STATE por 15 s e anota cada mudança com o tempo.

## C3.97 — driver completo e opção de conexão (testado só no computador)
O driver inteiro existe agora (`athcore::driver`), do reset à pilha TCP/IP, e a chave "Wi-Fi" de Ajustes/painel rápido o usa
pelo `net-svc`. Detalhes, limites e como testar: `ETAPA-C3.97-DRIVER-WIFI-QCA6174-COMPLETO.md`.
- Etapa 3 (BMI, copy engines, firmware e placa): FEITA no código e no simulador; **não testada no aparelho**. A dúvida que
  sobra das etapas 3b é a mesma: a ROM precisa sinalizar `FW_IND_INITIALIZED`. A subida nova liga bus-master e desliga ASPM
  antes do reset, faz o warm reset completo e reescreve `PCIE_INTR_ENABLE` durante a espera, como o ath10k.
- Etapa 4 (WMI/HTT, varredura): FEITA no código e no simulador.
- Etapa 5 (associação, WPA2-Pessoal, DHCP pela smoltcp): FEITA no código e no simulador; WEP/WPA3-SAE/Empresarial não.
- Os cartões de diagnóstico C3.x continuam, mas só aparecem com o Wi-Fi desligado.

## C3.97.1 — resultado no aparelho
Confirmado no Surface Go: subida do chip, firmware pelo BMI, HTC/WMI/HTT, varredura (redes reais em 2,4/5 GHz), autenticação
e associação. Falhava a recepção de dados (layout do `RX_IND`), o que derrubava o handshake WPA2 com motivo 15. Corrigido.
