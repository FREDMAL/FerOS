# FerOS C3.135.2 — reorganização NT-like do kernel

Esta versão organiza o kernel em diretórios de subsistemas, sem alegar implementação de subsistemas ainda ausentes.

```text
kernel/src/
├── nt/       # ABI/syscalls
├── Ke/      # kernel core, scheduler/SMP/IPC, ring0
├── Mm/      # memória, frames, paging, uaccess
├── Ps/      # processos, imagens e árvore de processos
├── Io/      # dispositivos, armazenamento, drivers Ring3
├── Ob/      # scaffold do Object Manager (ainda não completo)
├── Ex/      # diagnósticos, benchmark, selftests
├── Fs/      # VFS e NextFS
├── HAL/     # boot, ACPI, arquitetura e assembly
└── main.rs  # entry point e ligação dos módulos
```

Os nomes dos módulos Rust no crate root foram preservados usando atributos `#[path]`. Cópias dos caminhos antigos foram mantidas para scripts e ferramentas históricas.

**Não é uma implementação nova de todos os componentes NT.** É uma reorganização de código existente, com documentação dos limites atuais.
