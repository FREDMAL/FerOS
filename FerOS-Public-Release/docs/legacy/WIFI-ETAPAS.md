# ATENÇÃO (06/11/2026): o chip Wi-Fi do seu Surface Go NÃO é o Marvell

O diagnóstico no aparelho real listou 25 dispositivos PCI e **nenhum da Marvell**. O adaptador sem fio é `01:00.0 168c:003e` (classe 0280):
**Qualcomm Atheros QCA6174** (no Linux: driver `ath10k_pci`). Logo o firmware `pcie8897_uapsta.bin` (Marvell) e as etapas abaixo
(wificore/88W8897) servem a OUTRO modelo e **não funcionam neste aparelho**. Foi um erro meu ter assumido o 88W8897 sem checar.
Também apareceram: `02:00.0 10ec:522a` (leitor de cartão Realtek RTS522A) e `03:00.0 1179:0113` (SSD NVMe, classe 0108).
Um driver para o QCA6174 é um projeto novo (ath10k: anéis "copy engine", HTT/WMI, firmware `ath10k/QCA6174/hw3.0/firmware-6.bin` + `board-2.bin`).

# Wi-Fi do Surface Go (Marvell 88W8897, PCIe) — plano por etapas

Firmware: `userland/wificore/firmware/pcie8897_uapsta.bin` (723.540 bytes, SHA-256 `cf4f51f41bd7ef4d7fe65fb76b8a2a0897bc70a0742bc4aea13d93b03fffd03a`).
É um blob binário cru de código Thumb (ARM), sem cabeçalho legível; ainda **não é usado** por nenhum código.

Etapas 3 e 4 só existem como código testado no computador (`wificore::fw`, `::ring`, `::sha256`): o firmware ainda não é entregue ao driver nem os anéis ligados ao chip. Nada disso foi testado no Surface Go.

1. FEITA — ler SCRATCH/estado do chip, somente leitura (`wificore`, `wifi-diagnostico.txt`).
2. FEITA (so a permissao; nada liga o bus-master) — kernel: liberar DMA/bus-master para 0x11AB:0x2B38 (hoje `dma:false` na lista permitida) com IOMMU/limites e teste de negação.
3. FEITA (testada no host) — embutir o firmware (módulo GRUB ou VFS) e entregá-lo ao driver com checagem de tamanho/hash.
4. FEITA (testada no host) — buffers DMA contíguos + anéis de descritores (TX/RX/eventos/dados), só estrutura, testada em host.
5. A FAZER — download do firmware (blocos por DMA, registradores de SCRATCH/interrupção) até `FIRMWARE_READY` (0xfedcba00 é de memória: confirmar).
6. A FAZER — comandos do firmware (GET_HW_SPEC, scan) e lista de redes reais.
7. A FAZER — associação aberta, depois WPA2-PSK (PBKDF2, 4-way handshake, CCMP), DHCP pelo net-svc.

Risco: as etapas 2 e 5 escrevem no hardware real; só no Surface Go, com o usuário trazendo o log de cada passo.

Etapa 2: `ALLOWED` do kernel agora tem `dma: true` para 11AB:2B38, o que permite `pci_busmaster`/`dma_alloc` a quem tem CAP_DMA.
**Correção:** a GUI (Fer) TEM CAP_DMA (ela precisa dele para lançar o `net-svc`), então ela já pode ligar o bus-master do Wi-Fi.
Não há IOMMU: com o DMA ligado, o chip enxerga toda a RAM. Por isso o experimento da etapa 5a só roda se o arquivo
`/downloads/wifi-dma.cfg` existir (opt-in), e o bus-master é desligado logo em seguida.

Etapa 5a (feita no código, NÃO testada no aparelho): liga o bus-master por instantes, aloca 1 página de DMA, compara o estado do chip antes/durante
e desliga. Não escreve em registrador do chip nem envia firmware. Resultado em `/downloads/wifi-dma-diagnostico.txt`.
Como rodar: crie um arquivo vazio `/downloads/wifi-dma.cfg` (pelo app Arquivos, “+”), reinicie o Fer e mande o diagnóstico.
