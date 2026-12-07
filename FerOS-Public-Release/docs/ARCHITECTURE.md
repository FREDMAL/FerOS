# Arquitetura FerOS (C14 — estrutura própria)

A partir da C14 a árvore do FerOS deixa de seguir a organização do kernel NT
(`Ke/ Mm/ Ps/ Ob/ Ex/ HAL/ Io/ Fs/ nt/`) e a fachada BeOS/Haiku
(`architecture/`, `kkit`, Team, App Server, Media Kit). Todo o sistema da
árvore legada C3.201 foi migrado para a estrutura própria iniciada na C1 e
desenvolvida até a C13.15. O comportamento em execução é o mesmo da C3.201
(75/75 autotestes, interface gráfica, rede, mídia, apps em processos
próprios); o que mudou é **onde cada coisa mora e como se chama**.

## Camadas

| Camada | Diretório | Conteúdo |
|---|---|---|
| Boot | `boot/` | `boot/x86_64`: imagem Multiboot2 do kernel (boot.S, linker, preflight C13, GRUB). Carregadores AArch64/ARMv7/UEFI reservados. |
| Kernel | `kernel/` | Mecanismos privilegiados (Ring 0): CPU, memória, escalonador, processos, IPC, objetos do kernel, syscalls, VFS, E/S. |
| SDK | `sdk/` | Contratos e bibliotecas compartilhadas por sistema e apps. |
| Sistema | `system/` | Supervisor, runtimes, drivers e serviços em Ring 3. |
| Aplicativos | `apps/` | Shell gráfico e aplicativos em processos próprios. |
| Terceiros | `third_party/` | Decodificadores de vídeo adaptados para `no_std`. |
| Ferramentas | `tools/` | Build, empacotamento, testes QEMU, contratos, fuzzing, vetores. |
| Recursos | `assets/` | Ícones e recursos visuais compartilhados. |
| Documentação | `docs/` | Arquitetura, ADRs, status por etapa e `docs/legacy/` (histórico C3). |

## Kernel (`kernel/src`)

Os módulos das etapas C1..C13 (modelo arquitetural, multi-arquitetura) e os
subsistemas de execução migrados da C3.201 convivem no mesmo crate
`fer-kernel`, organizados por responsabilidade:

| Módulo | Responsabilidade | Origem |
|---|---|---|
| `arch/` | Traits de arquitetura, contexto, IDT/APIC (C8–C13) e, em `arch/x86_64/`, a CPU completa: `cpu.rs` (portas, MSRs, GDT/TSS, IDT, SYSCALL/SYSRET, PIC/PIT, SSE, PAT, entrada em Ring 3), `trap.S`, `smp_hw.rs` + `ap_boot.S` (APIC, INIT/SIPI, IPIs, tickless), `msi.rs` | C8–C13 + `HAL/arch.rs`, `HAL/trap.S`, `Ke/smp_hw.rs`, `HAL/ap_boot.S`, `HAL/msi.rs` |
| `boot/` | Multiboot2 (C11), ACPI/MADT (C13.6), `mbinfo.rs` (todas as tags, módulos, cmdline, auditorias EFI/mmap), `bootmap.rs` | C11–C13 + `HAL/mbinfo.rs`, `HAL/bootmap.rs` |
| `platform/` | Plataforma PC: console serial (`kprint!`/`kprintln!`), PCI, ACPI (tabelas, energia, reset), RTC, VGA texto/8042, vídeo Intel, animação de boot | `HAL/`, `Ke/serial.rs`, `Ke/rtc.rs`, `Io/devices.rs` |
| `mem/` | Modelo C4/C5/C12/C13 (PMM em bitmap, buddy, zonas, VMA, COW, TLB, framebuffer) e o gerenciador em execução: `frames.rs` (pool), `paging.rs` (tabelas de 4 níveis, W^X, NX, U/S), `kernel_space.rs` (mapa do kernel), `uaccess.rs` | C4–C13 + `Mm/` |
| `sched/` | Modelo C7 (fila pronta, política, preempção) e o escalonador em execução `engine.rs` (prioridades BeOS-like, afinidade, SMP, wait queues), `smp.rs` (trava global, MADT, trampolim) | C7 + `Ke/sched.rs`, `Ke/smp.rs` |
| `proc/` | Modelo C6 (processo/thread/espaço de endereçamento) e a execução: `task.rs` (tabela de tarefas, `UserCtx`, `SyscallFrame`), `image.rs` (NXIMG1), `tree.rs` (árvore de processos e capabilities), `group/` (grupo = líder + threads) | C6 + `Ps/`, `architecture/team` |
| `ipc/` | Wire format em `sdk/fer-ipc`; `messages.rs` (endpoints, filas, autorização por máscara), `shm.rs` (memória compartilhada) | `Ke/ipc.rs`, `Ke/shm.rs` |
| `kobj/` | Objetos do kernel: semáforos, portas, áreas compartilhadas, fontes de tempo | `Ke/kkit/` |
| `sync/` | `SpinLock` + registro de CPUs (C13.5) e `primitives.rs` (ticket lock, semáforo, condvar, wait queue, lock tracker) | C13.5 + `architecture/synchronization` |
| `irq/` | Contratos de controlador, vetores, timer (C9) | C9 |
| `syscall/` | Despacho das syscalls v1 (números e capabilities reexportados de `sdk/fer-abi::syscall`, a fonte única desde a C15) e `user.S` (programas Ring 3 embutidos: autotestes e Root Manager) | `nt/syscall.rs`, `nt/user.S` |
| `fs/` | `vfs/` (tabela de arquivos, caminhos, RamFs, E/S assíncrona), `nextfs3.rs` (NextFS v3, C20: volumes grandes) e `nextfs.rs` (NextFS v2, discos antigos, e o `NextFs` que escolhe a versão) | `Fs/` |
| `io/` | Entrada (teclado/mouse), armazenamento em blocos e cache, disco esparso em memória (C20, raiz do modo live), ATA PIO, fila ATA, conclusão por IRQ, catálogo de drivers Ring 3 | `Io/` |
| `ring0/` | Fronteira Ring 0: visão de memória, escalonador e syscalls; adaptadores de GPU/armazenamento | `Ke/ring0/` |
| `runtime/` | Estado global do kernel em execução (`mod.rs`) e, desde a C15, um arquivo por responsabilidade: `platform` (ACPI, dispositivos, SMP, MSI, vídeo Intel), `disk` (driver de disco Ring 3), `process`, `kobj_calls`, `group` (laço das CPUs), `power`, `syscall_entry`, `exceptions` | `Ke/kernel.rs` |
| `diag/` | Anel de log e níveis (C3), `selftest.rs` (75 autotestes de boot), `benchmark.rs` (baseline H1) | C3 + `Ex/` |
| `init/` | Sequência de inicialização `kernel_main()` e tratamento de pânico | `main.rs` |

### Regras do kernel

- **Um mecanismo em execução por subsistema.** O escalonador em execução é
  `sched::engine`; a tabela de tarefas é `proc::task`; as mensagens são
  `ipc::messages`. Desde a C16 o mecanismo fala o vocabulário dos modelos
  C3–C7: o quantum é um `sched::timer::SchedulerClock`, a IRQ devolve
  `PreemptionRequest`, o `Sched` se mostra como `ThreadInfo`/`ReadyQueue`,
  toda troca de estado de processo é conferida por `proc::lifecycle`, os
  carregadores de imagem mapeiam por `mem::vmm` (W^X do modelo) e as faltas de
  página de Ring 3 são classificadas por `mem::fault`. O relatório `[MODELO]`
  mostra a conferência em execução. `sched::scheduler`, `proc::address_space`,
  `proc::context` e `mem::tlb` seguem só como modelo (veja `STATUS-C16.md`).
- **Sem fachadas.** Não existem mais `architecture/` nem `subsystems.rs`;
  cada caminho `crate::…` aponta para o módulo canônico.
- **Mídia fora do kernel.** O kernel fornece áreas, relógio, prioridades e
  E/S; ele NÃO decodifica codecs em Ring 0. Os decodificadores vivem em
  `system/runtime/media` e no serviço `system/services/media-svc`.
- **Object Manager.** Não há Object Manager: os objetos com nome do kernel são
  os de `kobj/` e o controle de acesso é feito por capabilities (`CAP_*` em
  `syscall/`, contratos em `sdk/fer-cap`).
- **ABI estável e com fonte única.** Os números de syscall e as capabilities vivem em `sdk/fer-abi/src/syscall.rs`; kernel e `fer-rt` reexportam e um teste confere o `user.S`. Números de syscall, `UserCtx`, `SyscallFrame`, o formato
  NXIMG1 e o protocolo IPC são os mesmos da C3.201: os binários Ring 3 não
  mudaram de contrato.

### Boot x86_64

`boot/x86_64` é a imagem do kernel. `boot.S` monta tabelas provisórias
(identity map de 1 GiB + página UC da xAPIC), liga long mode com NXE/WP e
chama `feros_kernel_entry(magic, info)`. Em Rust:

1. Valida o magic Multiboot2.
2. **Preflight C13** (pule com `fer.bringup=0`): IDT de teste + `INT 0x40`,
   registro SMP, framebuffer (C13.15), ACPI/MADT + Local APIC (quiescente e
   habilitada por software, C13.9–C13.11), PMM/Buddy (C12–C13). A APIC é
   devolvida ao estado do firmware no fim (snapshot TPR/SVR/LVT).
3. `fer_kernel::init::kernel_main()`: memória definitiva com W^X,
   GDT/TSS/IDT/SYSCALL, PIC/PIT, SMP (INIT/SIPI), tickless, driver de disco em
   Ring 3, VFS/NextFS, autotestes, baseline H1 e o grupo gráfico.

### Trabalhador de arquivos e latências (C18)

As syscalls de arquivo (`read`, `write`, `open`, …) não rodam dentro da
syscall: viram pedidos numa fila e um trabalhador do kernel (um só, serializa o
NextFS) os executa no laço do escalonador enquanto o cliente dorme. Desde a C18
`read`/`write` maiores que 16 KB vão em fatias (o resto volta para o fim da
fila), a interface tem prioridade e um pedido cujo dono tem outra thread
rodando é pulado em vez de parar a fila. Esperas acima do limite (fila de
arquivos, trava global, semáforos, portas) viram linhas `[LAT]` num anel de 64
(`diag::lat`), lidas pela interface com `SYS_LAT_READ` e gravadas em
`/downloads/latencias.txt`.

### Instalado × live (C17)

O GRUB da ISO passa `fer.live=1`; o do disco instalado passa `fer.slot=A|B` (e
`fer.trial=1` no boot de teste de uma atualização). `runtime::bootinfo` guarda a
linha de comando e os módulos e os entrega pelas syscalls `SYS_BOOT_INFO` e
`SYS_MODULE_INFO`/`SYS_MODULE_READ`. Fora do modo live a raiz é a partição
FerOS do GPT. Discos inteiros chegam ao Instalador por `SYS_BLK_INFO`/
`SYS_BLK_IO` com `CAP_BLOCK`. Veja `docs/INSTALADOR.md`.

## Sistema (`system/`)

| Diretório | Crates |
|---|---|
| `system/supervisor` | `fer-supervisor` (primeiro processo de sistema; modelo) |
| `system/runtime/fer-rt` | runtime Ring 3 (syscalls, alocador, `_start`, panic, threads, protocolo de apps); alvo `x86_64-fer-user.json` e `link.ld` |
| `system/runtime/corocore` | corrotinas com pilha própria |
| `system/runtime/netcore` | rede, HTTP, HTML/CSS e imagens (lógica pura) |
| `system/runtime/web-engine/jscore` | motor JavaScript do navegador |
| `system/runtime/media/` | `jpegcore`, `mp3core` (áudio, contêineres e vídeo), `fermedia` (FerMedia Engine) |
| `system/runtime/libc-fer` | reservado |
| `system/drivers/drivercore` | duas filas de drivers |
| `system/drivers/storage` | `disk-svc` (Ring 3: ATA PIO; C19: NVMe e eMMC/SD por SDHCI), `blkcore` (C19: lógica dos controladores NVMe e SDHCI, testada no host com simuladores), `disk-model` (modelo de host) |
| `system/drivers/bus` | `xhcicore` (USB), `acpicore`, `amlcore` |
| `system/drivers/display` | `gpucore` (Intel HD 615), `hd615-video` (modelo) |
| `system/drivers/audio` | `hdacore` (Intel HDA); `hdmi-audio` reservado |
| `system/drivers/input` | `touchcore`, `sensorcore`, `hid-keyboard` |
| `system/drivers/network` | `athcore` (QCA6174), `wificore` (88W8897), `wifi-diag`, `mrvl-wifi` (modelo) |
| `system/services/display-svc` | servidor de janelas em processo próprio |
| `system/services/media-svc` | FerMedia Engine em Ring 3 |
| `system/services/net-svc` | e1000 + TCP/IP (smoltcp) + HTTP/TLS |
| `system/services/acpi-svc` | C21: bateria, botões físicos e diagnóstico ACPI (motor AML) fora da interface; supervisionado e recriado se cair |
| `system/services/usb-svc` | C22: driver USB (xHCI, hubs, pendrives, FAT/exFAT/NTFS/ISO9660) fora da interface; dados por área compartilhada (`fer_rt::svc`) |
| `system/services/audio-svc` | C22: som (HD Audio, mixer, sons do sistema) com thread de tempo real; PCM da música por anel compartilhado |
| `system/services/input-svc` | C22: toque (I2C-HID) e sensor de rotação (Intel ISH); eventos prontos para a interface |
| `system/services/storage-svc` | `fatcore` (MBR/GPT, FAT16/32) |
| `system/services/security-svc` | `root-manager` (política de acesso, modelo de host) |

## SDK (`sdk/`)

`fer-abi`, `fer-cap`, `fer-ipc`, `fer-pkg`, `fer-ui` (contratos C1/C2) e as
bibliotecas compartilhadas `fer-install` (C17: GPT, FAT32, NextFS, manifesto
assinado, GRUB A/B, instalação e atualização), `fer-core` (núcleo gráfico e shell), `fer-window`
(servidor de janelas: protocolo, composição, decoração) e `fer-mediagraph`
(grafo de mídia, relógio, buffers).

## Aplicativos (`apps/`)

`shell` (interface gráfica, pacote `fer-gui`), `browser`, `files`, `photos`,
`media-player`, `demo`; `shared/remote.rs` é o código comum dos apps em
processo próprio. `settings` vive dentro do shell (`sdk/fer-core/src/shell/settings.rs`).

## Regra de dependência

Aplicativos dependem do SDK, dos runtimes e de serviços; serviços e drivers
dependem do SDK e dos runtimes; o kernel expõe mecanismos e interfaces
mínimas. Código comum não acessa registradores, MMU ou controladores
diretamente: isso fica em `kernel/src/arch/<arch>/`, `kernel/src/platform/`
ou nos drivers Ring 3 com capabilities.

## Política multi-arquitetura

Código específico fica em `kernel/src/arch/<arch>/` ou em backends de
drivers. Contratos binários usam tipos de largura fixa. Hoje só x86_64 tem
imagem de boot completa; AArch64 e ARMv7 compilam o crate do kernel.
