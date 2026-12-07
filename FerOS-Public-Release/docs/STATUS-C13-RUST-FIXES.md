# C13 — Correções de compilação Rust

Corrige os cinco erros apresentados pelo primeiro `cargo build` no Fedora:

1. `irq::Vector`: reexportado na raiz de `irq` junto com `VectorError`.
2. `UnimplementedContextSwitch`: o parâmetro `F` agora faz parte do tipo
   concreto por `PhantomData`; incluídos `new()` e `Default`.
3. `validate_user_map`: usa `VmaMap<'_>` (parâmetro de vida útil), sem
   const generic inexistente.
4. `LogRecord::default`: implementação manual para o array `[u8; 96]`,
   compatível com toolchains que não derivam `Default` para arrays grandes.
5. O script de build mantém reconhecimento dos nomes GRUB do Fedora e
   a chamada `cargo build` com continuações de linha shell válidas.

Essas mudanças endereçam exatamente os diagnósticos reportados. A compilação
completa e o boot ainda precisam ser confirmados na máquina Fedora.
