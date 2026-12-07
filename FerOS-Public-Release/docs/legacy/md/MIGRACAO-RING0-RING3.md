# Fer v0.24.0 — organizacao Ring 0 / Ring 3

## O que foi migrado
- `kernel/src/ring0/`: fachada Ring 0 que agrupa os subsistemas privilegiados existentes.
- `kernel/src/ring0/drivers_ring0/`: adaptadores para storage e framebuffer/GPU.
- `kernel/src/drivers_ring3/`: catalogo dos drivers isolados existentes no workspace.
- `kernel/src/main.rs`: declara os novos modulos apenas no build bare-metal, preservando o host-demo.

## Mapa entre a arquitetura desejada e o kernel antigo

| Arquitetura desejada | Implementacao preservada |
|---|---|
| `arch/` (GDT, IDT, TSS, traps) | `kernel/src/arch.rs`, `boot.S`, `trap.S` |
| `kernel/sched.rs` | `kernel/src/sched.rs` + scheduler/orquestracao em `kernel.rs` |
| `kernel/mm.rs` | `kernel/src/mm.rs`, `paging.rs` |
| `kernel/syscall.rs` | `kernel/src/syscall.rs` |
| `kernel/drivers_ring0/storage_core.rs` | adaptador para cache/storage + VFS/NextFS; ATA permanece como servico isolado |
| `kernel/drivers_ring0/gpu_core.rs` | adaptador para framebuffer, PCI/MMIO e politicas existentes |
| `ipc/` | `kernel/src/ipc.rs` |
| `uaccess.rs` | `kernel/src/uaccess.rs` |
| `pci.rs` | `kernel/src/pci.rs` |
| `tree.rs` | `kernel/src/tree.rs` |
| `drivers_ring3/` | crates `drivers/disk_driver`, `video_driver`, `keyboard_driver`, `wifi_driver` |

## Decisao de compatibilidade importante
O kernel antigo usa boot Multiboot2/GRUB e possui ABI, paginação, scheduler, syscall
e protocolos próprios. O kernel de referencia usa `bootloader_api` e outro ABI.
Copiar diretamente os fontes do kernel novo substituiria o caminho de boot e
criaria dois schedulers, dois gerenciadores de memoria e duas tabelas de syscalls
concorrentes. Isso nao seria uma migracao segura nem produziria um kernel funcional.

Por isso esta entrega organiza a arquitetura nova em torno dos subsistemas reais
do kernel antigo, sem fingir que o novo scheduler/MM/ABI foram substituidos.
Os adaptadores nao inicializam hardware em duplicidade. O driver ATA e os demais
drivers continuam sendo servicos Ring 3, protegidos pelas capabilities e syscalls
ja existentes.

## Validacao
Execute:
- `cargo test --workspace`
- `make iso`
- `make test-qemu`

A compilacao bare-metal depende da toolchain/target x86_64 e das ferramentas
GRUB/QEMU instaladas no ambiente.

## Marco seguinte — integracao Ring 0

A camada `kernel/src/ring0/` agora expoe adaptadores concretos para:
- `ring0::sched`: politica round-robin real (`crate::sched`) usada pelo loop `kernel::run_group`;
- `ring0::mm`: allocator de frames, paging, construcao de espacos de usuario e politicas W^X/NX/U/S;
- `ring0::syscall`: ABI SYSCALL/SYSRET existente, `SyscallFrame`, dispatcher e capabilities;
- `ring0::drivers_ring0`: adaptadores para o storage e framebuffer ja inicializados pelo kernel;
- `drivers_ring3`: catalogo dos servicos isolados do workspace.

O bootstrap chama `ring0::init()` depois de configurar GDT/IDT, SYSCALL e PIT.
Essa chamada apenas publica o estado dos subsistemas e liga adaptadores; nao reinicializa
hardware nem cria um segundo allocator/scheduler/roteador.

### Limite tecnico que permanece explicito

O scheduler do kernel antigo faz round-robin entre processos nos limites de entrada/saida
do kernel. IRQ0 contabiliza ticks e aplica watchdog, mas ainda nao preempta um processo
no meio de uma instrucao Ring 3. O scheduler do kernel novo usa stacks de kernel por tarefa
e troca de contexto propria; transplantar isso sem redesenhar `enter_ctx`, `resume_kernel`,
`TSS.RSP0` e a pilha de syscall do kernel antigo causaria corrupcao de contexto. Portanto,
a preempcao por quantum fica como proximo marco de engenharia, nao como recurso falsamente
anunciado nesta compilacao.

A ABI SYSCALL/SYSRET do projeto antigo tambem foi mantida; nao foi trocada por `int 0x80`,
pois isso quebraria os binarios Ring 3 e os stubs `user.S`/`trap.S` existentes.
