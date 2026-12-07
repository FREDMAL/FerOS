# FerOS C14 — Estrutura própria completa (migração da árvore C3.201)

## Entregue
- Todo o kernel legado (Ke/Mm/Ps/Ob/Ex/HAL/Io/Fs/nt + fachada `architecture/`)
  migrado para módulos próprios de `kernel/src` (`platform`, `mem`, `sched`,
  `proc`, `ipc`, `kobj`, `sync`, `syscall`, `fs`, `io`, `ring0`, `runtime`,
  `diag`, `init`), em edição 2024, convivendo com os módulos C1..C13.15.
- `boot/x86_64` virou a imagem do kernel completo: boot.S unificado (C13 +
  C3), linker com `.usertext` e grupos W^X, preflight C13 seguido de
  `fer_kernel::init::kernel_main`.
- 36 crates do userland em `system/`, `sdk/`, `apps/` e `third_party/`;
  drivers e modelos de host da raiz legada em `system/drivers/*`; Root Manager
  em `system/services/security-svc`; demo de host em `tools/host-demo`.
- Workspace Cargo único (kernel + sistema + apps), perfil `userland`, alvo
  `system/runtime/fer-rt/x86_64-fer-user.json`.
- Scripts de build/ISO/QEMU em `tools/build` e `tools/qemu`, empacotador em
  `tools/fer-pack`, 120 contratos em `tools/contracts`, fuzzing, vetores e
  testes golden; documentação legada em `docs/legacy`.
- GRUB com todas as entradas da C3.201 + entrada sem preflight (`fer.bringup=0`).

## Verificação feita (QEMU 8.2, TCG, `-machine pc -smp 4 -m 512M`, disco IDE e e1000)
- `cargo test --release` (membros padrão do workspace): 1449 testes passam;
  14 falham — os mesmos 14 que já falhavam na árvore legada (12 em `fer-core`,
  1 em `fer-core/tests/snapshots.rs`, 1 em `netcore`). Kernel: 381/381
  (345 testes legados + 35 das etapas C3..C13 + 1 da C14).
- `tools/build/build-kernel.sh`, `build-userland.sh` e `build-iso.sh` geram
  `build/feros-v0.25.0.iso` com os 9 módulos Ring 3.
- Boot da ISO: preflight C13 completo (IDT, INT 0x40, framebuffer, MADT,
  Local APIC quiescente/habilitada e devolvida ao firmware, PMM/Buddy), 4 CPUs
  em SMP, `SELFTEST COMPLETE: 75/75`, `TODOS OS TESTES PASSARAM`, rede por DHCP
  no `net-svc` e a interface gráfica: tela de bloqueio e, depois de deslizar
  para cima com o mouse, a tela inicial com os aplicativos
  (`docs/evidencias/C14/qemu-home.png`, log em `qemu-serial-boot.txt`).
- `make contracts`: contratos C3 com os caminhos novos; falham apenas os que já
  falhavam na C3.201 (`c3153`, `c3175`, `c3181`). `make validate`: 18/18.

## Limites
- Os tipos de modelo C3–C7 ainda não substituem o mecanismo em execução
  (`sched::engine`, `proc::task`, `mem::frames`); ver `docs/MIGRATION.md`.
- Sem KVM a IRQ14 do ATA não chega a tempo no QEMU e o disco cai para RamFs
  (comportamento idêntico ao da C3.201).
- Hardware real (Surface Go) não foi testado nesta etapa.
