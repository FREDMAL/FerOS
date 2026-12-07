# Fer v0.5.0 — GUI lançada pelo Root Manager, menu de ajustes rápidos e árvore de processos (experimental)

**C3.115 — CSS Box Model inicial:** `margin`, `padding`, bordas, `width` e `height` passam a alimentar o layout dos blocos do navegador. Escopo e limitações em `ETAPA-C3.115-CSS-BOX-MODEL.md` e `CHANGELOG-C3.115.md`.

**C3.107 — o sistema agora se chama Fer:** navegador com rolagem por gestos (arraste, arremesso, barra lateral) e recarga automática; rede em paralelo com `fetch`/`XMLHttpRequest`; vídeo sem limite de resolução nem de tamanho (pendrive lido aos pedaços); app **Vídeos** com grade de capas, favoritos e player. Ver `CHANGELOG-C3.107.md`.

**C3.106 — JavaScript e CSS no navegador:** as páginas rodam seus scripts (motor próprio `jscore`; jQuery, Vue 3, Alpine e Preact funcionam), com eventos, timers e `localStorage`; CSS com seletores de descendente/filho/atributo e `@media`. Sem `fetch`/XHR nem módulos ES por enquanto. Ver `docs/JAVASCRIPT.md` e `CHANGELOG-C3.106.md`.

**C3.104 — páginas inteiras e vídeo WebM/AV1:** o navegador não corta mais páginas grandes (o HTML é enxugado de scripts/SVG enquanto baixa e lido inteiro). O player de vídeo toca WebM/MKV com VP8, VP9 ou AV1 (som Opus/Vorbis) e MP4 com AV1, além do H.264 — todos os quadros iguais aos do ffmpeg. Ver `docs/VIDEO.md` e `CHANGELOG-C3.104.md`.

**C3.97 — driver Wi-Fi QCA6174 completo:** firmware pelo BMI, HTC/WMI/HTT, varredura, conexão a redes abertas e WPA2-Pessoal e DHCP, ligados à chave Wi-Fi de Ajustes (lista de redes + senha com teclado na tela) e do painel rápido. Testado de ponta a ponta num simulador do chip no host; **ainda não testado no Surface Go**. Ver `ETAPA-C3.97-DRIVER-WIFI-QCA6174-COMPLETO.md`.

**C3.80 — cadência adaptativa do toque no Surface Go 1:** com base nas leituras reais do painel ELAN 04F3:261A, o polling I2C passa a 20 ms em repouso e 8 ms durante contato; primeira leitura imediata, contadores e recuperação preservados. Não habilita ACPI/IRQ nem altera drivers de hardware. Ver `ETAPA-C3.80-CADENCIA-ADAPTATIVA-TOQUE-SURFACE-GO.md`.

Kernel x86_64 educacional, `no_std`, boot por GRUB/Multiboot2. Esta versão leva o projeto de “prova mínima de
Ring 3” para um conjunto coerente e **testado em QEMU**: memória protegida por página, processos com espaço de
endereços e descritores próprios, um VFS com múltiplas montagens, um sistema de arquivos em disco com diretórios
reais e 13 syscalls de arquivo acessíveis do Ring 3.

**C3.74:** classificação conservadora de tipos desconhecidos do mapa Multiboot2. A região tipo 20 observada no Surface Go fica explicitamente não mapeável/não alocável; totais de RAM, reservada, ACPI reclaim, NVS e tipos desconhecidos são separados — somente leitura; ver `ETAPA-C3.74-CLASSIFICACAO-TIPOS-DESCONHECIDOS-MEMORIA.md`.

**Bateria (0.24.0):** driver ACPI próprio (`docs/BATERIA.md`), independente dos botões físicos.

**Auditoria (0.24.0):** correções no kernel (DMA, VFS, watchdog, paginação) e no userland (GUI que abortava com músicas/fotos grandes e com certas páginas web) — ver `CORRECOES.md`.

**Novo na v0.18.0:** imagens **PNG e JPEG** nas páginas do navegador (limites em `docs/REDE.md`).

**v0.17.0:** ícones minimalistas no Explorador de arquivos (código + SVGs em `assets/icons/files/`) e formulários GET (busca) no navegador.

**v0.16.0:** motor de páginas **mínimo** (CSS básico, links clicáveis, listas; sem JavaScript, imagens, formulários nem vídeo) — sites modernos continuam aparecendo de forma pobre. Ver `docs/REDE.md`.

**v0.15.0:** HTTPS (TLS 1.2/1.3 com validação de certificado; **testado só contra servidores locais**) e arquivos de até 4 MiB no NextFS. Ver `docs/REDE.md`.

**v0.14.0:** rede de verdade — driver e1000 (DMA) + TCP/IP em Ring 3; navegador carrega `http://` e baixa para `/downloads`.

**v0.13.0:** navegador no estilo do Fer (abas em bolinhas, início www.google.com.br) e `CAP_PCI`/`mmio_map` no kernel (docs/SURFACE-GO.md).

**v0.12.0:** app Navegador (casca escura, sem rede) e crates dos drivers do Surface Go (vídeo/teclado/Wi-Fi), com estado honesto em `docs/SURFACE-GO.md`.

**v0.11.0:** passada de desempenho medida (cache de setores, rotação em blocos, apresentação adaptativa, GRUB 1 s) — `docs/PERFORMANCE.md`.

**Novo na v0.10.0:** app Arquivos (listagem real do disco, abas, caminho) e animação de boot desenhada pelo kernel com progresso real (`docs/BOOTFX.md`, `docs/GUI.md`).

**Na v0.9.0:** app Configurações (lista lateral, Tela com brilho/rotação reais, Privacidade com as capacidades reais; o que não tem driver aparece desligado e diz isso) — ver `docs/GUI.md`.

**Na v0.8.0:** animação de boot (núcleo, cometas, barra e %) ao iniciar a GUI; a barra é um relógio, não o progresso real (`docs/GUI.md`).

**Da v0.7.0 (visual):** janelas dos apps (abrir/minimizar/fechar com animação, voltar, X, arrinha), abas Hoje/apps/apps abertos
(`docs/GUI.md`). Só o Relógio tem conteúdo; Configurações e as outras animações vêm nas próximas entregas.

**Da v0.6.0 (etapa 3):** o driver de disco (ATA PIO) agora é um processo **Ring 3** (`userland/disk-svc`, só `CAP_IO`); o kernel não
tem mais ATA. **Limite honesto**: o NextFS continua no kernel e o cliente do driver é o kernel, não o Root Manager por IPC (`docs/DISK.md`).

**Da v0.5.0 (etapa 2):** o kernel lança só o Root Manager; ele dá `spawn` no Fer e lhe delega `CAP_FB`/`CAP_INPUT`/`CAP_POWER`.
Menu de ajustes rápidos (arraste a barra de cima ou Tab): Wi-Fi, Bluetooth, Rotação, Bloquear, Reiniciar, Desligar, Brilho.
**Honestidade**: Wi-Fi e Bluetooth são só interface (sem driver); brilho e rotação são por software; desligar funciona em
QEMU/Bochs/VirtualBox (em hardware real só para a CPU). Os drivers continuam no kernel (etapas 3–4).

**Da v0.4.0:** `spawn`, `cap_revoke` e `caps` (syscalls 21–23). Um processo com `CAP_SPAWN` cria filhos, delega só
um **subconjunto** das suas capabilities, escolhe com quem o filho pode falar e pode **revogar** em cascata; se o pai morre,
os descendentes morrem. Árvore de até 5 níveis e 8 processos por grupo (`docs/TREE.md`). É a etapa 1 de 4 do caminho
para um microkernel de verdade: **drivers e GUI ainda não passam pela árvore** (etapas 2–4).

**Na v0.3.0:** primeira **interface gráfica**. O kernel ganhou framebuffer (Multiboot2/GRUB 1024x768x32), teclado e
mouse PS/2, relógio RTC, SSE para Ring 3, carregador de imagens `NXIMG1` e as syscalls 16–20. Um programa Ring 3
`no_std` (`userland/`) porta a **tela de bloqueio e a tela inicial do shell Fer** (grade de ícones, busca,
animações, cursor). É a **fase 1**: apps, Wi-Fi, áudio, Terminal e janelas **não** foram portados. Veja `docs/GUI.md`, `docs/TREE.md`.

**Na v0.2.9:** IPC por mensagens (`send`/`recv`), escalonador cooperativo com bloqueio, capabilities por processo
e o primeiro trecho da “árvore” do projeto funcionando de ponta a ponta: uma **Shell** em Ring 3, sem acesso a
arquivos, pede leituras a um **Root Manager** em Ring 3 que decide SIM/NÃO (`docs/IPC.md`). Também corrige um defeito
latente de estouro da pilha de boot que corrompia a IDT.

> **Escopo.** Ainda é um sistema de laboratório: single-core, escalonamento cooperativo (sem preempção entre
> processos), sem carregador ELF (os programas são assembly embutido), driver de disco ainda dentro do kernel. Não é
> seguro nem pronto para uso diário. Veja “Limitações” e `VALIDACAO-LOCAL.txt` para o que foi — e o que **não** foi —
> verificado.

## Aviso sobre a v0.2.5

O pacote recebido (`Fer-v0.2.5-…zip`) tinha a pasta interna `Fer-v0.2.3-…` e **não bootava** (triple fault
logo após o GRUB) nem passava em `cargo test` (não compilava). A causa e a correção estão em `CHANGELOG.md`.
O README anterior já dizia que boot/QEMU não tinham sido validados; agora foram.

## Início rápido (Fedora)

```bash
sudo dnf install grub2-tools grub2-tools-extra grub2-pc-modules xorriso qemu-system-x86 gcc
make test        # testes de host (cargo test --workspace)
make userland    # compila o Fer (nightly/stable com build-std) -> build/gui.nximg
make test-gui    # E2E no QEMU: desbloqueia, busca, bloqueia (teclado e mouse)
make iso         # build/fer-v0.24.0.iso
make test-qemu   # 3 boots headless: disco virgem → remount (persistência) → -cpu max
make test-disks  # políticas de disco: NextFS v1, CRC inválido e sem disco (nada pode ser alterado)
make run         # boot interativo (FER_DISPLAY=none|sdl|gtk, FER_CPU=max)
make check       # tudo acima em sequência
```

Rust nightly + `rust-src` + target `x86_64-unknown-none` vêm de `rust-toolchain.toml` e são instalados pelo script.
`make reset-disk` recria o disco de teste (`build/fer-disk.img`, 16 MiB). **Não use discos com dados reais.**

### Toolchain alternativo (não oficial)

Foi com isto que a validação foi feita (o ambiente de geração não alcançava `static.rust-lang.org`):
Rust **stable 1.97.0** com `RUSTC_BOOTSTRAP=1` e o `rust-src` do mesmo commit (tag `1.97.0`) instalado em
`<sysroot>/lib/rustlib/src/rust/library`. Para usar: `FER_TOOLCHAIN=stable make iso`. O caminho com o nightly
oficial é o que o projeto especifica, mas **não foi exercitado** aqui.

Desde a C3.101 o `mp3core` usa a crate `opus1` (codec Opus), que declara `rust-version = 1.98`. O nightly atende; o
stable 1.97 compila igual, e por isso `scripts/build-userland.sh` passa `--ignore-rust-version` (inofensivo no nightly).
Para os testes no host: `cargo test --ignore-rust-version -p mp3core`.

## Saída esperada (serial), resumida

```text
Fer Kernel v0.5.0 … Boot Multiboot2: OK
[PAGING] CR3=0x13d000: kernel remapeado em 4 KiB com W^X; NXE=true SMEP=false
[GDT] GDT + TSS carregados …    [IDT] IDT carregada: excecoes 0..31 tratadas …
[TIMER] PIC remapeado (0x20), PIT a 100 Hz; watchdog de 100 tick(s) por processo.
[ATA] Primary master detectado; setores LBA28: 32768
[NEXTFS] Volume v2 montado.                       (1º boot: "Disco virgem; formatando…")
[VFS] Montagens: / (nextfs), /tmp (ramfs)
[TEST] paging: nenhuma pagina do kernel e W+X: OK  …
[NEXTFS] Boot numero 2
[TEST] nextfs: arquivo do boot anterior persistiu no disco: OK
[FAULT] Ring 3: vetor 14 (#PF page fault) rip=0x80004005… err=0x5 cr2=0x100000 [protecao leitura usuario] -> processo encerrado
[WATCHDOG] Processo excedeu 100 ticks de CPU … -> encerrado
[user] files_a ok   [user] files_b ok   [user] dirs ok   [user] badptr ok
[RootManager] SIM : /public/readme.txt        [Shell] resposta: conteudo publico
[RootManager] NAO : /public/../system/shadow_passwords   [Shell] resposta: acesso negado pelo Root Manager
[SCHED] Deadlock: 'waiter' espera mensagem que nunca chegara -> encerrado
[STACK] pico de uso: pilha de boot 83848 de 262144 bytes; pilha de syscall 7768 de 32768 bytes
[FER] SELFTEST COMPLETE: 54/54
[FER] TODOS OS TESTES PASSARAM
```

## Arquitetura

```text
Ring 3: user.S (blob PIC) ── SYSCALL ──▶ arch/trap.S ─▶ kernel.rs::syscall_rust ─▶ syscall.rs::dispatch
                                                                              │ uaccess.rs (valida ponteiros)
                                                                              ▼
                                         vfs/table.rs (Vfs: mounts, VNode, resolve, FdTable do processo)
                                             │                         │
                                  nextfs.rs (/ via Ring 3)      vfs/ramfs.rs (/tmp)
```

| Módulo | Papel |
|---|---|
| `boot.S` | Multiboot2 → long mode com identidade provisória de 1 GiB (só supervisor) |
| `paging.rs` | PML4 de 4 níveis genérico sobre `PhysMem`: map/unmap/translate/split 2 MiB/destroy; testável no host |
| `mm.rs` | pool de 12288 frames (48 MiB); tabelas definitivas do kernel (W^X por página, NULL desmapeado) |
| `arch.rs`, `trap.S` | GDT+TSS, IDT, stubs de exceção, `SYSCALL`, `enter_ctx`/`resume_kernel`, PIC/PIT, pilhas com guarda |
| `uaccess.rs` | validação e cópia de memória de usuário |
| `process.rs` | espaço de endereços por processo, `FdTable` própria, capabilities, contexto salvo (`UserCtx`) |
| `ipc.rs` | mensagens de 72 bytes, filas por endpoint, máscara de destinos, protocolo e política do Root Manager |
| `sched.rs` | escalonador cooperativo round-robin, detecção de deadlock (decisão pura, testada no host) |
| `tree.rs` | regras puras da árvore: delegação por subconjunto, revogação em cascata, profundidade |
| `syscall.rs` | ABI (23 syscalls) e despacho, independente de hardware (`docs/ABI.md`) |
| `vfs/` | `FileSystem`, `Vfs`, `VNode`, `FdTable`, caminhos, `RamFs` |
| `nextfs.rs`, `storage.rs` | NextFS v2 (inodes, diretórios, CRC32) e o protocolo do driver de disco (o ATA PIO roda em Ring 3: `userland/disk-svc`) |
| `mbinfo.rs`, `image.rs` | tags Multiboot2 (framebuffer, módulos) e parser/validador de imagens `NXIMG1` |
| `input.rs`, `rtc.rs` | decodificadores PS/2 (teclado set 1, mouse), fila de eventos; relógio CMOS → Unix |
| `userland/` | workspace separado (`nxrt` runtime, `fer-core` lógica+desenho, `fer-gui` binário) |
| `selftest.rs` | autotestes de boot (paginação, VFS/NextFS real, programas Ring 3) |

Mapa de memória: kernel em identidade (virt = físico) nos primeiros 1 GiB, **sem nenhuma página com U/S=1**;
usuário em PML4[1] (`0x80_0000_0000`…). Detalhes e layout em `docs/ABI.md`.

## O que os testes provam

* **Isolamento de memória**: Ring 3 lendo o kernel, escrevendo no próprio código, executando dados (com código
  válido na página), executando o kernel, `hlt`, `in` e divisão por zero → cada um gera a exceção certa, o
  processo morre, o kernel segue e **nenhum frame vaza**.
* **Ponteiros hostis**: kernel, NULL, metade alta, não canônico, fora da janela, overflow de `ptr+len`, buffer que
  cruza para página não mapeada, escrita em página somente-leitura, tamanhos absurdos → `EFAULT`/`EINVAL`, sem efeitos colaterais.
* **Descritores isolados**: dois processos abrem o mesmo arquivo e ambos recebem `fd 3` com offsets independentes; B
  não enxerga o `fd 4` de A; descritores esquecidos abertos por A são fechados pelo kernel ao sair.
* **Persistência**: arquivos e contador de boots sobrevivem a reboots no disco ATA emulado.
* **Árvore de confiança**: a Shell (Ring 3, sem `CAP_FS`) é negada ao tentar abrir arquivos ou enviar a qualquer
  endpoint que não seja o Root Manager; o Root Manager libera só `/public/…` e nega `/system`, `..`, variações de
  prefixo e NUL; o conteúdo de `/system/shadow_passwords` nunca aparece no console.
* **Escalonamento**: `recv` bloqueia e retoma a `syscall` certa; deadlock e ping-pong infinito são detectados e
  encerrados sem travar o kernel; endpoints e frames são devolvidos.
* **Pilhas**: o pico de uso das pilhas é medido no boot e as páginas de guarda estão desmapeadas.
* **Os testes detectam regressões**: quebrando de propósito U/S, W, NX, a máscara de destinos, o gate de
  capabilities, a validação de `recv`, o rewind da `syscall`, o escalonador, a política do Root Manager (inclusive
  no assembly) e as páginas de guarda, a suíte falha (ver `VALIDACAO-LOCAL.txt`). Testes que **não** detectavam foram
  corrigidos por esse processo.

## Limitações conhecidas

* Single-core; sem SMP. Escalonamento **cooperativo**: um processo só cede a CPU ao terminar, morrer (watchdog de
  1 s por fatia) ou bloquear em `recv`; no máximo 8 processos por grupo. `fork/exec/wait` não existem.
* O driver ATA ainda está **dentro do kernel**; o “driver de disco isolado” do desenho (serviço em Ring 3 falando
  só via IPC) não foi feito. Wi-Fi e áudio não existem (só `README.md` nas pastas); teclado/mouse/vídeo são tratados no kernel, não em drivers isolados.
* IPC sem timeout e sem memória compartilhada. Capabilities são bits por tipo (não objetos nomeados); só `spawn`/`cap_revoke` as delegam/retiram, e `CAP_FB` não é revogável. O catálogo de `spawn` só tem programas de teste.
* Sem carregador ELF: programas Ring 3 são imagens `NXIMG1` (geradas de ELF por `scripts/pack-image.py`) ou assembly embutido; o heap do usuário é fixo por imagem (sem `brk/mmap`).
* SMAP não é ligado (a validação de ponteiros é por software); SMEP só quando o CPU anuncia. SSE/SSE2 são habilitados só para
  Ring 3 (o kernel segue soft-float; FXSAVE por processo).
* `read(0)` ainda devolve EOF (a entrada vem por `input_poll`, só com `CAP_INPUT`). Teclado só no layout US; hora do RTC exibida sem fuso. Framebuffer mapeado write-back. Sem diretório corrente por processo (caminhos absolutos).
* NextFS: sem journal/fsck/permissões/timestamps; arquivos em um extent contíguo (fragmentação pode causar
  `ENOSPC` com espaço livre total suficiente); 16 MiB e 256 inodes no máximo; CRC detecta corrupção, não repara.
* ATA PIO síncrono, só primary master, sem IRQ. VGA texto assume BIOS/SeaBIOS (QEMU `pc`).
* Não testado em hardware real, em KVM, em UEFI, nem com o nightly oficial (ver `VALIDACAO-LOCAL.txt`).

## Estrutura

`boot/` (linker, grub.cfg) · `kernel/src/` (código acima + `devices.rs`) · `scripts/` (build-iso, run-qemu,
test-qemu) · `docs/ABI.md`, `docs/IPC.md`, `docs/GUI.md`, `docs/TREE.md`, `docs/DISK.md` · `userland/` · `services/`, `drivers/`, `apps/` (demonstração host, legado) · `CHANGELOG.md` ·
`README-DRIVERS-NEXTFS.md` · `VALIDACAO-LOCAL.txt` · `docs/GUI.md`.


## Integracao Ring 0 / Ring 3 (v0.24.1)

A arvore `kernel/src/ring0/` fornece fachadas para o scheduler round-robin,
gerenciamento de memoria/paging e ABI de syscalls que ja existiam no kernel.
O bootstrap inicializa os adaptadores sem duplicar hardware ou trocar a ABI
dos programas Ring 3. Consulte `MIGRACAO-RING0-RING3.md`.

**Limite conhecido:** o escalonamento atual alterna processos nos limites do kernel;
IRQ0 contabiliza ticks/watchdog, mas a preempcao temporal no meio da execucao Ring 3
ainda exige stacks de kernel independentes e uma nova rotina de troca de contexto.

## C3.72 — diagnóstico do mapa de memória no Monitor

O app Monitor consulta, por syscalls 44/45 somente-leitura protegidas por `CAP_BOOTMAP`, o snapshot Multiboot2 capturado no boot. O resumo aparece no Monitor e o relatório completo fica em `/downloads/mapa-memoria-boot.txt`. Nenhuma região é mapeada ou alterada; DMA, bus-master, CE, firmware e VT-d continuam desativados nesta etapa.


## C3.75 — auditoria estrutural da tag Multiboot2 mmap

A C3.75 registra metadados da tag mmap recebida do bootloader (`tags`, `entry_size`, `version`, entradas completas, bytes residuais e tipos desconhecidos). Isso não revela por si só a origem UEFI do tipo 20. Tipos desconhecidos continuam sem mapeamento e sem alocação. Consulte `ETAPA-C3.75-AUDITORIA-PROVENIENCIA-MULTIBOOT2-MMAP.md`.


## C3.76 — relatório C3.75 no Monitor

A syscall 46 expõe somente os metadados estruturais da tag mmap ao Monitor (`CAP_BOOTMAP`); o relatório `/downloads/mapa-memoria-boot.txt` passa a incluir `MMAP-C375`, sem depender do console serial. A região tipo 20 continua não mapeável e não alocável. Consulte `ETAPA-C3.76-MONITOR-MMAP-C375.md`.


## C3.77
Captura forense somente-leitura dos campos brutos das entradas Multiboot2 desconhecidas; veja `ETAPA-C3.77-FORENSE-ENTRADA-MMAP-DESCONHECIDA.md`.


## C3.90 — cobertura PCI QCA6174
O cartão de diagnóstico de Root/Context agora executa a auditoria C3.90 de cobertura PCI. Consulte `CHANGELOG-C3.90.md` e o relatório runtime `/downloads/wifi-qca6174-pci-read-coverage-c390.txt`. A etapa é estritamente somente leitura.


## Etapa C3.92 — mapa DMA ativo/DRHD

Consulte `ETAPA-C3.92-MAPA-DMA-ATIVO-DRHD-QCA6174.md`. A auditoria correlaciona endpoints PCI ativos, pontes e scopes DRHD/RMRR em modo somente leitura. Ela não comprova isolamento DMA nem ativa VT-d.


## C3.117.1 — Flexbox Layout Engine inicial

O navegador agora agrupa os blocos filhos por contêiner flex e calcula linhas horizontais/colunas com espaçamento e alinhamento básicos. Limitações e validação estão documentadas em `CHANGELOG-C3.117.1.md`.
