# Drivers do Surface Go (v0.12.0) — estado real

Alvo: Surface Go (1ª geração): Pentium Gold 4415Y, Intel HD Graphics 615, Wi-Fi/Bluetooth Marvell 88W8897, Type Cover.

```
Fer Kernel (CPU, paginação)
 └── Root Manager
      ├── drivers/video_driver     Intel HD 615   (lógica pronta, testada em modelo; sem acesso a hardware)
      ├── drivers/keyboard_driver  HID/Type Cover (parser + conversão prontos; sem transporte)
      ├── drivers/wifi_driver      Marvell 88W8897 (só identificação; rádio NÃO funciona)
      └── apps/shell (Fer)
```

| Driver | Pronto e testado (host) | Falta |
|---|---|---|
| video | identificar 8086:591E, decodificar BAR0 64 bits, ler modo do firmware (formato XRGB8888, tamanho, stride, superfície), flip com checagem de alinhamento/abertura | modeset, tiling, GGTT, **rodar na GPU real**, entrega ao Fer |
| keyboard | descritor HID, relatórios -> eventos set 1 (soltar antes de pressionar, rollover, E0) | transporte I²C-HID (LPSS + ACPI + IRQ), teclas multimídia, touchpad, **teste com o Type Cover real** |
| wifi | reconhecer 11ab:2b38; operações devolvem `NoFirmware` | firmware da Marvell (proprietário), MMIO, 802.11/WPA, TCP/IP |

## Por que "implementar de verdade" parou aqui
1. O kernel só dá **E/S por porta** ao Ring 3; não há mapeamento de MMIO nem acesso a PCI/ACPI/IRQ, base de qualquer um dos três.
2. Não há o aparelho: nada disto foi confirmado em hardware, e o QEMU não emula a HD 615, o Type Cover nem o 88W8897.
3. O Wi-Fi exige firmware proprietário que não posso incluir.

Os offsets de registradores da GPU vêm da documentação pública da Intel (geração 9) e **não foram conferidos no chip**. O
próximo passo real é no kernel: mapear BARs PCI para o Ring 3 com validação (testável no QEMU com o VGA padrão), e só então
ligar estes crates a serviços lançados pelo Root Manager.

## Atualização v0.13.0: o passo do kernel (PCI + MMIO para o Ring 3)
O kernel agora oferece a base que faltava: `CAP_PCI` e as syscalls `pci_find`, `pci_cfg` (só leitura) e `mmio_map`
(BAR mapeada **sem cache**, usuário RW, sem execução). É uma lista de permissão: só a HD 615 (8086:591E, BAR0), o Marvell 88W8897
(11ab:2b38, BAR0/BAR2) e o VGA padrão do QEMU (1234:1111, **só BAR2**; a BAR0 é o framebuffer do kernel). O tamanho da BAR é
**medido** pelo kernel (procedimento padrão do PCI, com a decodificação de memória desligada só durante a medição) e recusado se
passar do teto; o kernel não liga bus-master/DMA.

**Validado no QEMU** (autoteste Ring 3 no boot): sem `CAP_PCI` tudo é negado; com ela, um processo acha o VGA, lê o ID,
leva `EACCES` na BAR0 e `EINVAL` numa BAR inexistente, mapeia a BAR2 e lê o registrador de ID do bochs (0xB0Cx) pelo MMIO.
Também há testes de host (medição de BAR de 32/64 bits, rollback, nenhum frame de dispositivo liberado ao sair).

**Ainda não validado em hardware real**: o caminho na HD 615 / 88W8897 (nem a lista de BARs e tetos do Wi-Fi). Nenhum dos três
drivers do Surface Go foi ligado a isto ainda; o `nxrt::sys::MmioRegion` é o adaptador que falta usar. Sem DMA, sem interrupções
(IRQ/MSI) e sem ACPI continuam fora (o Type Cover precisa de ACPI+IRQ; o Wi-Fi, de DMA+firmware).

## Atualização v0.19.0: toque (Surface Go 1) — para teste, NÃO validado
Fontes públicas (logs do Linux) mostram, no Surface Go 1: tela = **ELAN 04F3:261A em I²C-HID** (`i2c-ELAN9038`) e Type Cover = **USB 045E:096F**
no xHCI 00:14.0. Não é IPTS/HECI. O Fer agora tem (`userland/touchcore`, usado pelo `fer-gui`):

1. `pci_find` dos controladores I²C 8086:9D60..9D65 → `pci_wake` (D0) → `mmio_map` BAR0 → libera o reset do LPSS (`+0x204`), confere a assinatura DesignWare (`0x44570140`).
2. Varre 0x08–0x77 (leitura de 1 byte), tenta ler o descritor I²C-HID em 0x0001/0x0020/0x0000/0x0100, liga a energia, reseta, lê o descritor de relatório.
3. Polling do relatório de entrada; o primeiro dedo vira ponteiro absoluto (toque = botão esquerdo).

**Suposições sem confirmação**: o painel responde sem a ACPI (sem `_DSM`/GPIO de energia); o firmware deixa o controlador com clock; relógio do I²C 120 MHz se não houver contagens de SCL; eixos do painel = eixos da tela. Em caso de falha, o arquivo
`/downloads/touch-diagnostico.txt` (e Configurações → Dispositivos) mostra IDs PCI, registradores, endereços que responderam e o motivo da recusa; a lista de **todos** os dispositivos PCI vem no fim do arquivo.
**Fora**: Type Cover (precisa de xHCI + HID USB), touchpad, caneta, vários dedos, interrupções.

## Resolução (v0.21.0)
O Fer ainda **não tem driver de vídeo**: o modo da tela é o que o GRUB/UEFI entrega. A v0.21.0 pede 1800×1200 (Surface Go 1) ao GRUB e, se o firmware não oferecer, usa 1024×768 (há também a ISO `-video1024`). Sobre isso, Configurações → Resolução escolhe a resolução **interna** (lista HD…8K, proporção, escalonamento); o que não cabe na memória fica marcado. Não testado no aparelho. O driver Intel (HD 615) virá em etapas: primeiro só leitura dos registradores.

## Wi-Fi (v0.23.0) — estágio 1, somente leitura, NÃO conecta

O Surface Go 1 usa o **Marvell 88W8897** (PCIe 11AB:2B38; no Linux, `mwifiex_pcie`). O `wificore` lê os registradores do chip e escreve `/downloads/wifi-diagnostico.txt`. Para o próximo estágio preciso, desse arquivo, do estado real do chip. Envie o conteúdo dele (ou uma foto de Configurações → Rede e Internet).

O driver de verdade precisa do firmware `pcie8897_uapsta.bin` (da Marvell; não é redistribuível e não vem no Fer). Se quiser que o estágio 2 o use, copie-o para `/downloads/` do Fer. Mesmo assim ele só será enviado ao chip depois que o kernel liberar DMA para o 88W8897.

Se a leitura travar o aparelho ao abrir o Fer, o culpado é o estágio 1 (a BAR0 do chip lida em repouso): volte à v0.22.0 e me avise.

## Papéis de parede (v0.23.0)

Configurações → Papel de parede: 10 predefinidos + 30 fotos. A escolha fica em `/downloads/wallpaper.cfg`.
