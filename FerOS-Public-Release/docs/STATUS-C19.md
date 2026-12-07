# FerOS C19 — driver do disco interno do Surface Go (NVMe e eMMC)

Base: C18. Pedido: "O disco interno do Surface (NVMe/eMMC) continua sem driver.
Vamos criar o driver."

## O que o Surface Go tem

| Modelo | Disco interno | Controlador | Como o FerOS chama |
|---|---|---|---|
| Surface Go 128/256 GB (e Go 2/3 com SSD) | SSD NVMe PCIe (Toshiba BG3 `KBG30ZPZ128G` e outros, conforme o lote) | NVMe, classe PCI 01:08:02 | disco 2, `nvme0n1` |
| Surface Go 64 GB | eMMC soldado | Intel SD Host (8086:9D2B no Sunrise Point-LP), classe 08:05:01 | disco 3, `mmcblk0` |

Como o fabricante do SSD muda conforme o lote, o kernel libera os dois pela
**classe PCI**, não pela lista de fabricante/modelo.

## Como ficou

```
Instalador / NextFS ──► kernel (BLK_DEVS: 0 ATA mestre, 1 ATA escravo, 2 NVMe, 3 eMMC/SD)
                              │  um pedido de 512 B por vez (op | dev << 8, lba, setor)
                              ▼
                        disk-svc (Ring 3)
                        ├── ATA PIO (portas 0x1F0..; CAP_IO)          — como antes
                        ├── NVMe   (BAR0 + 5 páginas de DMA)          — novo
                        └── SDHCI  (BAR0, PIO pelo registrador 0x20)  — novo
                              │
                        blkcore (sem hardware: testado no host com simuladores)
```

- **`system/drivers/storage/blkcore`** (novo): a lógica dos controladores, sem
  acesso a hardware (o acesso entra por um trait), testada no host:
  - `nvme.rs`: desliga o controlador se o firmware UEFI o deixou ligado, monta a
    fila de administração, liga (páginas de 4 KiB, entradas de 64/16 B), Identify
    do controlador (modelo, série, cache volátil) e do primeiro namespace ativo,
    cria um par de filas de E/S **sem interrupção** (sondagem), lê e grava
    blocos de 512 B a 4 KiB (com leitura-modificação-gravação nos de 4 KiB),
    FLUSH só se o disco tem cache volátil. Prazos pelo `CAP.TO` do controlador
    (2 a 30 s) e 5 s por comando.
  - `sdhci.rs`: reset, relógio (divisor de 10 bits na versão 3, potência de 2 na
    2), tensão pelo que o controlador anuncia (3,3 / 3,0 / 1,8 V — o eMMC da
    Intel é 1,8 V), identificação a 400 kHz, depois **SD** (CMD8, ACMD41, CSD
    v1/v2, barramento de 4 bits, 25 MHz) ou **eMMC** (CMD1 em modo setor,
    EXT_CSD com o número de setores, SWITCH para 4 bits e High Speed 52 MHz,
    com volta para 20 MHz se a leitura de teste falhar). Leitura e gravação de
    um bloco por PIO (CMD17/CMD24), checando os bits de erro do R1.
  - 11 testes: NVMe (leitura/gravação/flush/fora do disco, volta da fila depois
    de 150 comandos, blocos de 4 KiB, controlador deixado ligado pelo
    firmware, controlador que nunca fica pronto, sem cache volátil com
    `DSTRD` = 2) e SDHCI (cartão SD como o do QEMU, eMMC como o da Intel a
    1,8 V, controlador versão 2, identificação sempre ≤ 400 kHz, sem cartão).
    Os simuladores conferem endereços de DMA, ordem de criação das filas,
    largura do barramento, relógio máximo do cartão etc.
- **`disk-svc`**: dois "backends" novos que só fazem o acesso ao hardware
  (`mmio_map`, `dma_alloc`, `pci_wake`, `pci_busmaster`, `pci_aspm_off`; leituras
  e escritas voláteis com limite da BAR). Acha o primeiro controlador NVMe e,
  entre os SD Host, o primeiro com **eMMC** (um cartão SD só se não houver
  eMMC). A primeira resposta ao kernel agora é o **mapa dos discos** (bit 0
  ATA mestre, 1 escravo, 2 NVMe, 3 eMMC/SD). Não precisa mais de disco ATA para
  ficar vivo (o Surface não tem nenhum).
- **Kernel**:
  - `platform/pci.rs`: tabela `ALLOWED_CLASSES` (NVMe 01:08:02 com BAR0 até
    1 MiB; SD Host 08:05:xx com BAR0 de 4 KiB; DMA e "acordar" liberados) e
    `allowed_at` (lista por fabricante/modelo, depois classe). Bus-master dos
    discos pela classe desliga o INTx (o driver sonda). O SDHCI do QEMU
    (1B36:0007, BAR de 256 B) entra na lista com `subpage` — a única BAR menor
    que uma página aceita, e só para ele.
  - **Segurança**: sem IOMMU, quem programa um controlador com DMA alcança a RAM
    toda. Por isso os controladores liberados pela classe só são dirigíveis
    por quem tem a capability nova **`CAP_DISKHW`** (bit 12), que só o driver de
    disco recebe no boot e que fica fora de `CAP_MASK` — nenhum `spawn` a
    delega. A interface (que tem `CAP_PCI | CAP_DMA` por causa do Wi-Fi) recebe
    `EACCES` ao tentar mapear, acordar ou ligar o bus-master do NVMe; só pode
    ler a configuração (para listar). Teste: `c19_disk_controllers_by_class_only_for_the_disk_driver`.
  - `runtime/disk.rs`: quatro discos; `RemoteDisk` com o número do disco;
    a raiz instalada é a partição FerOS do primeiro disco que tiver uma, na
    ordem ATA mestre → **NVMe → eMMC** → ATA escravo; prazo de 45 s para a
    partida do driver (ligar um NVMe pode levar segundos), 6 s por pedido
    depois. O modo antigo "disco inteiro como NextFS, formatar se virgem" ficou
    **só** para o ATA mestre do QEMU: um NVMe/eMMC nunca é formatado no boot.
- **Instalador**: lista `nvme0n1` (NVMe), `mmcblk0` (eMMC ou "Cartão SD") como
  discos de verdade (`DiskKind::Emmc`/`Sd` novos); só um segundo controlador
  NVMe que o driver não usa continua "sem driver → modo de teste". A
  atualização A/B acha o sistema instalado em qualquer disco do driver.

## Testes

| Teste | Resultado |
|---|---|
| `cargo test -p blkcore` | 11/11 |
| `cargo test -p fer-kernel --lib` | 406/406 (3 novos: classe PCI, BAR pequena do QEMU, `CAP_DISKHW`) |
| `cargo test -p fer-install` / `fer-core` | 21/21 / 343 (+3 ignorados) |
| `make contracts` | ok (dois contratos ajustados ao campo `subpage` e ao `allowed_at`) |
| QEMU, live com NVMe + SDHCI + IDE | driver sobe em ~40 ms, vê os três (`evidencias/C19/`) |
| `make test-install-nvme` | **TUDO OK**: instala no NVMe, slot A idêntico ao manifesto, sobe pelo UEFI **só com o NVMe**, raiz no disco 2, Instalador em modo instalado, volta automática do slot B |
| Regressões: `make test` (1543 testes), `validate`, `test-qemu`, `test-gui`, `test-install` (IDE), `test-freeze` | todas ok (`evidencias/C19/regressoes.txt`) |
| `make test-install-sd` | **TUDO OK**: instala no cartão SD pelo SDHCI, slot A idêntico ao manifesto, e um segundo boot live lê o FerOS instalado no `mmcblk0` |

## O que NÃO foi testado / limites

- **Nada disto rodou no Surface Go real** (não há o aparelho aqui). No QEMU, o
  NVMe é o `nvme` do QEMU e o eMMC foi exercitado só pelo simulador do
  `blkcore`: o QEMU não emula eMMC; o caminho SDHCI real foi testado com um
  cartão SD.
- O eMMC da Intel costuma precisar de ajustes que o Linux faz por "quirks"
  (força de sinal pelo `_DSM` do ACPI, valores predefinidos de relógio). O
  driver não usa HS200 nem 8 bits: fica em 4 bits a 52 MHz (ou 20 MHz), o
  modo mais compatível. Se o `mmcblk0` não aparecer no Instalador, o motivo
  sai no log (`[disk-svc] SDHCI ...: sem cartao (...)`).
- Desempenho: um setor de 512 B por pedido ao driver e SDHCI por PIO (sem
  ADMA). Suficiente para instalar e usar; não é o máximo do hardware.
- Só o primeiro namespace do primeiro controlador NVMe; discos de até 2 TiB
  (endereço de setor de 32 bits do protocolo do kernel).
- Sem TRIM, sem estados de energia do NVMe (APST) e sem desligamento ordenado
  do NVMe ao desligar a máquina (o FLUSH já roda depois de cada gravação do
  NextFS).

## Como conferir no Surface Go

1. Inicie pelo pendrive (live). No Instalador, a lista deve mostrar
   `nvme0n1 · <modelo do SSD>` (128/256 GB) ou `mmcblk0 · eMMC <modelo>` (64 GB)
   **sem** o aviso "Sem driver do Fer ainda".
2. Instale nele, reinicie sem o pendrive: o GRUB do disco interno sobe o slot A
   e a raiz é a partição FerOS (`[NEXTFS] particao FerOS (GPT) montada ... do
   disco 2` ou `3` no log serial).
3. Se não aparecer, as linhas `[disk-svc]` do log dizem onde parou (BAR,
   `CSTS.RDY`, comando que deu tempo esgotado, tensão/relógio do SDHCI).

## C19.1 — build no Fedora sem erro e sem avisos

Relato: no Fedora, `make iso` parava com `ModuleNotFoundError: No module named
'cryptography'`, avisava que faltava o GRUB UEFI e mostrava vários warnings.

- **Assinatura sem o `cryptography`**: `tools/build/ed25519_puro.py` é o código de
  referência do Ed25519 do RFC 8032 em Python puro. `feros_update.py` usa o
  `cryptography` se ele existir e, se não existir, usa esse arquivo. A assinatura
  é a mesma (conferida com o vetor de teste do RFC e com 20 chaves aleatórias
  contra o `cryptography`). Só a chave **protegida por senha** (`make
  proteger-chave`) ainda precisa do `python3-cryptography`; sem ele, o script
  diz o comando de instalação de cada distribuição.
- `build-userland.sh` agora para logo se não conseguir a chave pública. Antes ele
  seguia e gerava uma ISO que não aceitaria nenhuma atualização.
- **GRUB UEFI no Fedora**: o programa lá se chama `grub2-mkimage` (antes só
  `grub-mkimage` era procurado) e os módulos vêm do pacote
  `grub2-efi-x64-modules`. O aviso agora diz que **o Surface Go só inicia por
  UEFI** e dá o comando de cada distribuição. Do mesmo jeito, `grub2-file` é usado
  na checagem do Multiboot2.
- **Warnings**: zero no `make iso` e no `make test`. Código morto removido (o
  controle manual de rotação, que não aparecia mais na tela, e campos e funções
  sem uso), funções só de teste marcadas `#[cfg(test)]`, `fetch_update` (obsoleto
  no Rust 1.97) trocado por um laço de `compare_exchange`, `mut` desnecessários.
  O aviso "future-incompat" vinha do `core` da própria toolchain (compilado pelo
  `-Z build-std`) e foi desligado em `.cargo/config.toml`.

No Fedora, para a ISO subir no Surface Go (UEFI):

```
sudo dnf install grub2-efi-x64-modules python3-cryptography
make iso
```
