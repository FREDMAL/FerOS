# FerOS x86_64 — imagem de boot do kernel (C14)

Crate `feros-x86_64-boot`: o ELF Multiboot2 que o GRUB carrega.

- `src/boot.S`: cabeçalho Multiboot2 (framebuffer opcional 1024x768x32),
  tabelas provisórias (identity map de 1 GiB + página UC da xAPIC), long mode
  com NXE e WP, pilha de 256 KiB com página de guarda.
- `src/main.rs`: `feros_kernel_entry(magic, info)` valida o magic, roda o
  **preflight C13** (IDT de teste e INT 0x40, registro SMP, framebuffer,
  ACPI/MADT + Local APIC, PMM/Buddy) e chama `fer_kernel::init::kernel_main`.
  `fer.bringup=0` pula o preflight.
- `src/interrupts.S`: stubs de IDT do preflight (prefixo `c13_`).
- `linker.ld`: kernel em 1 MiB, grupos de permissão alinhados a 4 KiB (W^X),
  seção `.usertext` com os programas Ring 3 embutidos.
- `grub/grub.cfg`: entradas com os 9 módulos Ring 3 e as opções de diagnóstico.

## Compilar e rodar
```sh
make kernel     # só o ELF
make iso        # ELF + userland + GRUB -> build/feros-v0.25.0.iso
make run        # QEMU
```
Veja `docs/BUILD.md`.
