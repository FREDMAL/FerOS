# C13 — Correção do linker x86_64 (static / no-PIE)

## Diagnóstico

O linker recebia `-pie` enquanto `boot.S` e `linker.ld` geram um kernel
Multiboot2 de endereço fixo (base em 1 MiB), com relocations absolutas para
símbolos como `boot_magic`, `boot_info` e as tabelas ISR. Isso causava
`R_X86_64_32` / `R_X86_64_64 cannot be used` no link PIE.

## Alterações

- `.cargo/config.toml`: `relocation-model=static` para `x86_64-unknown-none`.
- `boot/x86_64/build.rs`: acrescentado `-no-pie` após os argumentos de link.
- `make-iso.sh`: bloco `cargo build` reescrito com uma única barra invertida
  de continuação por linha (corrige o erro anterior `unexpected argument '\\'`).
- `global_asm!`: sintaxe AT&T declarada por `options(att_syntax)`.
- Conversão do endereço de `isr_default` passa por `*const ()`.

## Validação

Os scripts shell foram verificados com `sh -n`; o conteúdo de configuração e
os argumentos do linker foram verificados estaticamente. A compilação Rust,
a criação da ISO e o boot QEMU ainda precisam ser executados no Fedora.
