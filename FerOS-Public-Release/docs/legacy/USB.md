# USB (xHCI) — estágios 1 e 2: controlador, hubs, pendrives e sistemas de arquivos

**Estado:** escrito e testado só em simulador no computador. **Não testado no aparelho.** Precisa recompilar kernel e userland.

## O que existe
- **Kernel** (`pci::ALLOWED`): `8086:9D2F` (Intel Sunrise Point-LP USB 3.0, Surface Go; BAR0 64 KiB; DMA e `wake`) e `1B36:000D` (`qemu-xhci`, para testar no QEMU com `-device qemu-xhci`). O DMA continua sem IOMMU (o xHC alcança a RAM toda), liberado só a quem tem `CAP_DMA` (a GUI).
- **`userland/xhcicore`** (lógica pura sobre o trait `Hw`):
  - `driver.rs`: posse do controlador (BIOS handoff), reset, DCBAA/scratchpad, anel de comandos e de eventos, portas (reset só se a porta não está habilitada; USB 3 já vem treinada), Enable Slot/Address Device/Evaluate/Configure Endpoint, descritores, **hubs USB 2 (com TT) e USB 3 (SET_HUB_DEPTH, route string)** em cascata (até 5 níveis), remoção em árvore (filhos antes do hub) e liberação de toda a memória de DMA.
  - `msc.rs`: Bulk-Only Transport + SCSI (INQUIRY, TEST UNIT READY com espera, REQUEST SENSE, READ CAPACITY 10/16, READ/WRITE 10/16 em pedaços de 64 KiB, STALL com Reset Endpoint + CLEAR_FEATURE, proteção contra escrita).
  - `sim.rs` (só testes): xHC simulado que **fiscaliza** o driver (ciclo dos TRBs, fronteira de 64 KiB, estados de endpoint, ordem SET_CONFIGURATION → Configure Endpoint, contextos de 32 e 64 bytes, PED nunca escrito com 1).
- **GUI** (`fer-gui/src/usb.rs`): sobe sozinho ~5 s depois do desktop, consulta portas e hubs a cada ~200 ms, abre cada pendrive, lê o setor 0 (tabela de partições) e escreve tudo em `/downloads/usb.txt`.

## Limites honestos
- Sem interrupções: o driver consulta os anéis (cada comando espera o evento, no máximo 1,5 s; transferências até 8 s). A plugagem de um pendrive pode travar a tela por até ~0,5 s (debounce de 100 ms + reset + descritores).
- Hubs são consultados por GET_STATUS, não pelo endpoint de interrupção.
- Só o primeiro LUN; sem streams; sem isócrono; sem teclado/mouse USB (dispositivos que não são hub nem armazenamento ficam listados e sem configuração).
- O sistema de arquivos do pendrive (FAT32) e o `/usb/<nome>` do app Arquivos são o **estágio 2**.
- O diretório `/downloads` é RAM volátil: o diagnóstico some a cada boot.


## Estágio 2: sistemas de arquivos do pendrive (`userland/fatcore`)
- `part::scan` lê o setor 0 (superfloppy → senão MBR → GPT) e monta cada partição reconhecida (`FAT16`, `FAT32`, `exFAT`).
- **FAT12/FAT16/FAT32: leitura e escrita**, nomes longos VFAT. **exFAT, NTFS e ISO9660 (Joliet/Rock Ridge): só leitura.** NTFS: sem arquivos criptografados (EFS), links/atalhos nem fluxos alternativos; esconde `$MFT` etc. e arquivos ocultos/sistema; avisa se o volume está sujo. ext4, HFS+ e BitLocker não são montados (o log de `/downloads/usb.txt` diz a assinatura encontrada).
- A GUI expõe cada volume em `/usb/<nome>`; `/usb` lista os volumes. O Arquivos tem a entrada **"Unidades"** na barra lateral: ela abre `/usb`, onde cada volume aparece como uma pasta. Grade e barra lateral têm barra de rolagem (muitos pendrives). Não se exclui nem se cria nada na própria lista de unidades ou na raiz de uma unidade.
- Cada pendrive grava o que achou em `/downloads/usb.txt` (linhas `volume:` e `montado em /usb/...`; "nenhum sistema de arquivos reconhecido" se o formato for outro, por exemplo NTFS ou ext4).
- Segurança: escrita direta no pendrive (cache de leitura de 64 KiB, write-through). A marca "volume sujo" fica ligada durante as gravações e é limpa ao fim de cada cópia. **Não retire o pendrive no meio de uma cópia.**
- Como foi validado: testes com imagens em memória, verificador de consistência e a biblioteca independente `pyfatfs` nos dois sentidos. Não houve teste com pendrive real ainda.


## C3.22: recuperação coerente após falha de I/O no USB

- `fer-gui/src/usb.rs::with_fs` só trata como falha recuperável de armazenamento um `FsError::Io` que tenha demorado pelo menos 1.500 ms. Erros lógicos de FAT (nome inválido, diretório, falta de espaço, metadados) não devem provocar reset do controlador/dispositivo.
- Ao solicitar `x.reset_device(slot)`, o driver remove imediatamente a montagem `Drive` correspondente e invalida todos os handles abertos daquele slot. Isso evita que `/usb/<nome>` continue apontando para um `Msc`/FAT antigo enquanto a nova enumeração ainda não terminou.
- O evento `Removed` continua sendo processado normalmente no próximo `poll`; a nova montagem só reaparece depois de `Storage` e da leitura/scan bem-sucedidos.
- O diagnóstico agora identifica o **slot real** e o tempo gasto, em vez do índice da lista de drives.
- Esta correção é uma proteção do ciclo de recuperação; não prova que o defeito original de xHCI/BOT/FAT foi eliminado. O teste decisivo é no Surface Go, com o log `/downloads/usb.txt` e a repetição da cópia/leitura.

**Ainda não validado no hardware nesta etapa:** leitura/cópia prolongada de arquivos grandes, reconexão após timeout e reprodução MP3 diretamente do pendrive.


## C3.23: proteção conservadora do Live USB

- Uma unidade que monte volume `ISO9660` (ou rótulo `ISOIMAGE`) é marcada `boot_protected`.
- Falhas lentas de I/O nessa unidade são registradas, mas não acionam `x.reset_device`, não removem a montagem e não invalidam seus handles automaticamente.
- A proteção é conservadora: qualquer mídia com ISO9660 fica protegida, não apenas a mídia de boot confirmada pelo firmware. Isso evita reset acidental do Live USB, mas pode também proteger uma unidade de dados que contenha ISO9660.
- O diagnóstico de cada unidade exibe `LIVE USB PROTEGIDO`.
- A falha de transferência no hub/xHCI ainda precisa de investigação separada; esta etapa evita que a política de recuperação derrube a mídia Live.


## C3.24: diagnóstico da topologia do hub e contenção de GET_STATUS

- O `usb.txt` passa a registrar para cada slot: VID:PID, porta raiz, route string xHCI, profundidade, slot/porta do hub pai e classificação hub/armazenamento. Isso permite distinguir um hub ligado à raiz de um hub em cascata, mesmo quando o VID:PID é igual.
- Falhas de `GET_STATUS` em uma porta de hub recebem backoff de 1.500 ms por par (hub, porta), em vez de repetir o pedido a cada ciclo de 250 ms. Uma resposta bem-sucedida limpa o backoff; a remoção do hub limpa seus registros.
- A abertura MSC registra os endpoints Bulk da interface (endereço, max packet e direção IN/OUT), para comparar a configuração enumerada com as transferências que falham.
- O backoff reduz o tráfego repetitivo e melhora o diagnóstico, mas não corrige por si só uma falha elétrica, de firmware, de sinal ou de protocolo no hub.
- O algoritmo de leitura adaptativa permanece sem alteração nesta etapa: os logs do usuário precisam primeiro confirmar os limites e endpoints da compilação atual.


## C3.25: endurecimento dos anéis xHCI, eventos e recuperação de STALL

### Command Ring
- O aborto agora escreve o CRCR como operação de 64 bits, com dequeue pointer alinhado a TRB válido e cycle state atual, em vez de escrever somente o bit CA em 32 bits.
- Aguarda até 5 segundos pela negação de CRCR.CRR. Se o controlador não parar, marca o xHCI como fatal e bloqueia novos comandos/polling; não tenta continuar com o anel em estado desconhecido.
- Após confirmação de CRR=0, reaponta o CRCR para o próximo TRB livre.

### Transfer Events
- `submit` retorna os endereços físicos de todos os TRBs da TD submetida.
- `wait_xfer` só aceita eventos cujo pointer pertença à TD em espera. Um erro antigo de outro comando/transferência no mesmo slot/DCI deixa de ser aceito como conclusão desta TD.
- Isso evita falsos erros e conclusões cruzadas. O anel continua síncrono e não permite múltiplas TDs concorrentes por endpoint.

### Recuperação de endpoint Halted
- A sequência é agora `Reset Endpoint` -> `CLEAR_FEATURE(ENDPOINT_HALT)` no dispositivo (para endpoints não-EP0) -> `Set TR Dequeue Pointer`.
- `msc.rs` usa essa rotina única, evitando duplicar/alterar a ordem do clear-halt.
- Se o DCI não corresponder a um endpoint descrito, a recuperação falha explicitamente em vez de reapontar silenciosamente.

### DMA / visibilidade
- Adicionadas barreiras de publicação/consumo (`dma_wmb`/`dma_rmb`) em software, incluindo publicação do TRB antes do doorbell e leitura de campos do evento após observar seu control/cycle.
- Essas barreiras ordenam acessos de CPU; não substituem cache maintenance em plataformas DMA não coerentes. O alvo atual Intel x86 usa DMA coerente, mas o backend `Hw` ainda precisa documentar/alargar a garantia de coerência.

### Ainda pendente
- Interrupções de porta/hub completas (o driver continua polling).
- Clearing de TT buffer para dispositivos full/low-speed atrás de um Transaction Translator.
- DMA mapping/cache maintenance genérico para arquiteturas não x86 coerentes.
- Concorrência/múltiplas TDs por endpoint, cancelamento e quiesce completo do Event Ring.
- Validação real no Surface Go; os testes estáticos não simulam o hardware xHCI.
